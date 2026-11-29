//! W31B word codec: 64-bit Datalog words (`i64`/`u64`, Souffle's `number`,
//! `unsigned` and `address`) as `u32` codes with an exception dictionary.
//!
//! **Code function.** Let `s` be the signed view of word `w`.
//! * Window: `s ∈ [-(2³¹-K), 2³¹-K)` has code `low32(w)`; decoding is sign
//!   extension, so casts between the signed and unsigned views are the identity
//!   on codes.
//! * Positive band `[2³¹-K, 2³¹)` holds words with `s ≥ 2³¹-K`; negative band
//!   `[2³¹, 2³¹+K)` holds words with `s < -(2³¹-K)` (every unsigned word `≥ 2⁶³`).
//!   A band code indexes its side of one global [`Dictionary`]. Static words
//!   (loaded inputs) occupy each side's first slots in ascending order; dynamic
//!   words are interned into the remaining open-addressing slots, where the
//!   slot *is* the code, so concurrent interning is one compare-and-swap.
//! * [`MISSING`] (the last positive slot) is never assigned: a failed
//!   [`lookup`] returns it, and it equals no stored code.
//!
//! **Laws.** Equality is code equality (one code per word). Signed order is
//! `i32` code order and unsigned order is `u32` code order for every pair
//! except a same-side band pair holding a dynamic code; such comparisons must
//! decode. Arithmetic decodes, computes in `i64`/`u64`, and re-encodes per use:
//! a matched key uses [`lookup`] (absent ⇒ no stored row can equal it), a
//! stored value uses [`intern`], a filter compares decoded words. Exhausting a
//! side's dynamic slots is recorded as [`Event::Exhausted`]; callers must treat
//! a nonzero count as a hard error.
//!
//! The generic functions read the dictionary only through [`Slots`], so the
//! same code runs on the host ([`Dictionary`]) and inside device callables
//! (`gpu_datalog_runtime::word::DeviceWords`). They never panic or index slices.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Band width `K` per side.
pub const BAND: u32 = 1 << 20;
// Reserve MISSING and at least one dynamic slot when ranking static words.
const MAX_STATICS: usize = BAND as usize - 2;
/// First positive band code; the window is `[-POSITIVE, POSITIVE)` as `i64`.
pub const POSITIVE: u32 = (1 << 31) - BAND;
/// First negative band code.
pub const NEGATIVE: u32 = 1 << 31;
/// The never-assigned code returned by a failed [`lookup`].
pub const MISSING: u32 = NEGATIVE - 1;
/// Unclaimed dynamic slot marker (an in-window word, never stored in a band).
pub const EMPTY: u64 = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Positive = 0,
    Negative = 1,
}

/// Slow-path events counted per dictionary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// A band code was decoded.
    Decode = 0,
    /// An out-of-window word was looked up for a match.
    Lookup = 1,
    /// That lookup found no code (the matching lane drops).
    Miss = 2,
    /// An out-of-window word was interned for a store.
    Intern = 3,
    /// That intern created a new dynamic code.
    Insert = 4,
    /// A side had no free dynamic slot (hard error).
    Exhausted = 5,
}
pub const EVENTS: usize = 6;
pub const EVENT_NAMES: [&str; EVENTS] = ["band_decodes", "lookups", "lookup_misses", "interns", "inserts", "exhausted"];

/// Storage behind the codec: one word per slot and side.
pub trait Slots {
    /// The word at `slot` of `side`; [`EMPTY`] for an unclaimed dynamic slot.
    fn word(&self, side: Side, slot: u32) -> u64;
    /// Compare-and-swap an unclaimed slot from [`EMPTY`] to `word`, returning
    /// the previous word.
    fn claim(&self, side: Side, slot: u32, word: u64) -> u64;
    /// Number of static (ranked) words on `side`.
    fn statics(&self, side: Side) -> u32;
    fn count(&self, event: Event);
}

/// The window code of `word`, if it has one.
#[inline(always)]
pub fn window(word: u64) -> Option<u32> {
    let signed = word as i64;
    if signed >= -(POSITIVE as i64) && signed < POSITIVE as i64 {
        Some(word as u32)
    } else {
        None
    }
}

#[inline(always)]
fn side_of(word: u64) -> Side {
    if (word as i64) < 0 {
        Side::Negative
    } else {
        Side::Positive
    }
}

#[inline(always)]
fn base(side: Side) -> u32 {
    match side {
        Side::Positive => POSITIVE,
        Side::Negative => NEGATIVE,
    }
}

/// Dynamic slots on `side` after `statics` static words.
#[inline(always)]
pub fn capacity(side: Side, statics: u32) -> u32 {
    match side {
        Side::Positive => BAND - 1 - statics,
        Side::Negative => BAND - statics,
    }
}

#[inline(always)]
fn home(word: u64, capacity: u32) -> u32 {
    let hash = word.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (((hash >> 32) * capacity as u64) >> 32) as u32
}

/// Decode a code to its word. Total: an unassigned band code decodes to [`EMPTY`].
#[inline(always)]
pub fn decode<S: Slots + ?Sized>(slots: &S, code: u32) -> u64 {
    if code < POSITIVE || code >= NEGATIVE + BAND {
        return code as i32 as i64 as u64;
    }
    slow_decode(slots, code)
}

#[inline(never)]
fn slow_decode<S: Slots + ?Sized>(slots: &S, code: u32) -> u64 {
    slots.count(Event::Decode);
    if code < NEGATIVE {
        slots.word(Side::Positive, code - POSITIVE)
    } else {
        slots.word(Side::Negative, code - NEGATIVE)
    }
}

/// The code of `word` if it has one, without inserting or counting.
pub fn find<S: Slots + ?Sized>(slots: &S, word: u64, insert: bool) -> Option<u32> {
    if let Some(code) = window(word) {
        return Some(code);
    }
    let side = side_of(word);
    let statics = slots.statics(side);
    let (mut low, mut high) = (0u32, statics);
    while low < high {
        let middle = low + (high - low) / 2;
        if slots.word(side, middle) < word {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    if low < statics && slots.word(side, low) == word {
        return Some(base(side) + low);
    }
    let capacity = capacity(side, statics);
    let mut at = home(word, capacity);
    let mut probes = 0u32;
    while probes < capacity {
        let slot = statics + at;
        let held = slots.word(side, slot);
        if held == word {
            return Some(base(side) + slot);
        }
        if held == EMPTY {
            if !insert {
                return None;
            }
            let previous = slots.claim(side, slot, word);
            if previous == EMPTY {
                slots.count(Event::Insert);
                return Some(base(side) + slot);
            }
            if previous == word {
                return Some(base(side) + slot);
            }
        }
        at += 1;
        if at == capacity {
            at = 0;
        }
        probes += 1;
    }
    if insert {
        slots.count(Event::Exhausted);
    }
    None
}

/// Code of a matched value: absent words cannot equal any stored code, so
/// they map to [`MISSING`] and the matching lane drops.
#[inline(always)]
pub fn lookup<S: Slots + ?Sized>(slots: &S, word: u64) -> u32 {
    match window(word) {
        Some(code) => code,
        None => slow_lookup(slots, word),
    }
}

#[inline(never)]
fn slow_lookup<S: Slots + ?Sized>(slots: &S, word: u64) -> u32 {
    slots.count(Event::Lookup);
    match find(slots, word, false) {
        Some(code) => code,
        None => {
            slots.count(Event::Miss);
            MISSING
        }
    }
}

/// Code of a stored value, inserting a dynamic word when absent.
#[inline(always)]
pub fn intern<S: Slots + ?Sized>(slots: &S, word: u64) -> u32 {
    match window(word) {
        Some(code) => code,
        None => slow_intern(slots, word),
    }
}

#[inline(never)]
fn slow_intern<S: Slots + ?Sized>(slots: &S, word: u64) -> u32 {
    slots.count(Event::Intern);
    find(slots, word, true).unwrap_or(MISSING)
}

/// Typed entry points for generated code (`number` = `i64`/`i32` codes,
/// `unsigned`/`address` = `u64`/`u32` codes).
#[doc(hidden)]
#[macro_export]
macro_rules! __typed_words {
    () => {
        #[inline(always)]
        pub fn dec_u(&self, code: u32) -> u64 {
            $crate::decode(self, code)
        }
        #[inline(always)]
        pub fn dec_n(&self, code: i32) -> i64 {
            $crate::decode(self, code as u32) as i64
        }
        #[inline(always)]
        pub fn lookup_u(&self, word: u64) -> u32 {
            $crate::lookup(self, word)
        }
        #[inline(always)]
        pub fn lookup_n(&self, word: i64) -> i32 {
            $crate::lookup(self, word as u64) as i32
        }
        #[inline(always)]
        pub fn intern_u(&self, word: u64) -> u32 {
            $crate::intern(self, word)
        }
        #[inline(always)]
        pub fn intern_n(&self, word: i64) -> i32 {
            $crate::intern(self, word as u64) as i32
        }
    };
}
/// Inherent typed methods (`dec_u`, `dec_n`, `lookup_u`, `lookup_n`,
/// `intern_u`, `intern_n`) for a [`Slots`] handle, so generated code calls
/// them without importing a trait.
pub use __typed_words as typed_words;

/// The host dictionary: both bands, their static counts and event counters.
/// Interning is lock-free, so parallel host engines share one dictionary.
pub struct Dictionary {
    bands: [Box<[AtomicU64]>; 2],
    statics: [u32; 2],
    events: [AtomicU64; EVENTS],
}

#[derive(Debug)]
pub struct Overflow {
    pub side: Side,
    pub words: usize,
}
impl std::fmt::Display for Overflow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} static {:?} band words exceed the static capacity {}", self.words, self.side, MAX_STATICS)
    }
}
impl std::error::Error for Overflow {}

impl Dictionary {
    /// Rank every out-of-window word of `words` as a static word.
    pub fn new(words: impl IntoIterator<Item = u64>) -> Result<Self, Overflow> {
        let mut sides = [Vec::new(), Vec::new()];
        for word in words {
            if window(word).is_none() {
                sides[side_of(word) as usize].push(word);
            }
        }
        let mut statics = [0u32; 2];
        for side in [Side::Positive, Side::Negative] {
            let words = &mut sides[side as usize];
            words.sort_unstable();
            words.dedup();
            if words.len() > MAX_STATICS {
                return Err(Overflow { side, words: words.len() });
            }
            statics[side as usize] = words.len() as u32;
        }
        let bands = sides.map(|words| {
            let mut band = Vec::with_capacity(BAND as usize);
            band.extend(words.into_iter().map(AtomicU64::new));
            band.resize_with(BAND as usize, || AtomicU64::new(EMPTY));
            band.into_boxed_slice()
        });
        Ok(Self { bands, statics, events: std::array::from_fn(|_| AtomicU64::new(0)) })
    }

    typed_words!();

    /// The code of `word` if the dictionary already holds it (loading inputs).
    pub fn code(&self, word: u64) -> Option<u32> {
        find(self, word, false)
    }

    /// Words of one side in slot order, for upload.
    pub fn band(&self, side: Side) -> Vec<u64> {
        self.bands[side as usize].iter().map(|word| word.load(Relaxed)).collect()
    }

    /// Replace one side's words by a device copy of the same dictionary.
    /// Static slots must be unchanged; dynamic slots adopt the copy.
    pub fn adopt(&self, side: Side, words: &[u64]) -> Result<(), &'static str> {
        let band = &self.bands[side as usize];
        if words.len() != band.len() {
            return Err("adopted band length differs");
        }
        let statics = self.statics[side as usize] as usize;
        if band[..statics].iter().zip(words).any(|(held, &word)| held.load(Relaxed) != word) {
            return Err("adopted band changed a static word");
        }
        for (held, &word) in band[statics..].iter().zip(&words[statics..]) {
            held.store(word, Relaxed);
        }
        Ok(())
    }

    /// Add externally counted events (device counters) to this dictionary's.
    pub fn record(&self, events: &[u64]) {
        for (total, &count) in self.events.iter().zip(events) {
            total.fetch_add(count, Relaxed);
        }
    }

    pub fn static_words(&self) -> [u32; 2] {
        self.statics
    }

    /// Dynamic words currently held per side.
    pub fn dynamic_words(&self) -> [usize; 2] {
        [Side::Positive, Side::Negative].map(|side| {
            self.bands[side as usize][self.statics[side as usize] as usize..]
                .iter()
                .filter(|word| word.load(Relaxed) != EMPTY)
                .count()
        })
    }

    pub fn events(&self) -> [u64; EVENTS] {
        std::array::from_fn(|event| self.events[event].load(Relaxed))
    }

    /// Fail if any intern found its side full.
    pub fn check(&self) -> Result<(), &'static str> {
        if self.events[Event::Exhausted as usize].load(Relaxed) != 0 {
            return Err("word dictionary band exhausted: a stored value has no code");
        }
        Ok(())
    }
}

impl Slots for Dictionary {
    #[inline(always)]
    fn word(&self, side: Side, slot: u32) -> u64 {
        self.bands[side as usize][slot as usize].load(Relaxed)
    }
    #[inline(always)]
    fn claim(&self, side: Side, slot: u32, word: u64) -> u64 {
        match self.bands[side as usize][slot as usize].compare_exchange(EMPTY, word, Relaxed, Relaxed) {
            Ok(previous) | Err(previous) => previous,
        }
    }
    #[inline(always)]
    fn statics(&self, side: Side) -> u32 {
        self.statics[side as usize]
    }
    #[inline(always)]
    fn count(&self, event: Event) {
        self.events[event as usize].fetch_add(1, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: i64 = POSITIVE as i64;

    fn words() -> Vec<u64> {
        [0, 1, -1, LIMIT - 1, -LIMIT, LIMIT, LIMIT + 5, i64::MAX, -LIMIT - 1, i64::MIN, -LIMIT - 9]
            .map(|w| w as u64)
            .to_vec()
    }

    #[test]
    fn oversized_static_bands_return_overflow() {
        for (side, first) in [(Side::Positive, LIMIT as u64), (Side::Negative, i64::MIN as u64)] {
            let error = Dictionary::new(first..=first + u64::from(BAND)).err().expect("overfull static band");
            assert_eq!(error.side, side);
            assert_eq!(error.words, BAND as usize + 1);
        }
    }

    #[test]
    fn window_codes_are_low_bits_and_decode_by_sign_extension() {
        let dictionary = Dictionary::new([]).unwrap();
        for w in [0i64, 1, -1, LIMIT - 1, -LIMIT, 1 << 30, -(1 << 30)] {
            let code = dictionary.code(w as u64).unwrap();
            assert_eq!(code, w as u32);
            assert_eq!(dictionary.dec_n(code as i32), w);
            assert_eq!(dictionary.dec_u(code), w as u64);
        }
        assert_eq!(window(LIMIT as u64), None);
        assert_eq!(window((-LIMIT - 1) as u64), None);
    }

    #[test]
    fn static_codes_preserve_signed_and_unsigned_order() {
        let all = words();
        let dictionary = Dictionary::new(all.iter().copied()).unwrap();
        let codes: Vec<u32> = all.iter().map(|&w| dictionary.code(w).unwrap()).collect();
        for (i, &a) in all.iter().enumerate() {
            assert_eq!(dictionary.dec_u(codes[i]), a);
            for (j, &b) in all.iter().enumerate() {
                assert_eq!((a as i64).cmp(&(b as i64)), (codes[i] as i32).cmp(&(codes[j] as i32)), "{a} {b}");
                assert_eq!(a.cmp(&b), codes[i].cmp(&codes[j]), "{a} {b}");
            }
        }
    }

    #[test]
    fn lookups_miss_without_inserting_and_interns_are_canonical() {
        let dictionary = Dictionary::new(words()).unwrap();
        let fresh = [i64::MAX - 1, LIMIT + 77, i64::MIN + 3, -LIMIT - 100];
        for w in fresh {
            assert_eq!(dictionary.lookup_n(w), MISSING as i32);
            let code = dictionary.intern_n(w);
            assert_ne!(code, MISSING as i32);
            assert_eq!(dictionary.intern_n(w), code);
            assert_eq!(dictionary.lookup_n(w), code);
            assert_eq!(dictionary.dec_n(code), w);
        }
        assert_eq!(dictionary.dynamic_words(), [2, 2]);
        let events = dictionary.events();
        assert_eq!(events[Event::Insert as usize], 4);
        assert_eq!(events[Event::Miss as usize], 4);
        assert_eq!(dictionary.dec_u(MISSING), EMPTY);
        dictionary.check().unwrap();
    }

    #[test]
    fn concurrent_interns_agree_on_one_code_per_word() {
        let dictionary = Dictionary::new([]).unwrap();
        let words: Vec<u64> = (0..2000u64).map(|i| (1u64 << 40) + i * 7919).collect();
        let codes: Vec<Vec<u32>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|t| {
                    let (dictionary, words) = (&dictionary, &words);
                    scope.spawn(move || {
                        let mut order: Vec<_> = words.clone();
                        order.rotate_left(t * 250);
                        let mut codes: Vec<(u64, u32)> = order.iter().map(|&w| (w, dictionary.intern_u(w))).collect();
                        codes.sort_unstable();
                        codes.into_iter().map(|(_, c)| c).collect()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(codes.windows(2).all(|pair| pair[0] == pair[1]));
        assert_eq!(dictionary.dynamic_words(), [2000, 0]);
        assert_eq!(dictionary.events()[Event::Insert as usize], 2000);
    }

    #[test]
    fn adopt_keeps_statics_and_takes_dynamic_slots() {
        let source = Dictionary::new(words()).unwrap();
        let target = Dictionary::new(words()).unwrap();
        let code = source.intern_u(u64::MAX - 12345);
        target.adopt(Side::Negative, &source.band(Side::Negative)).unwrap();
        target.adopt(Side::Positive, &source.band(Side::Positive)).unwrap();
        assert_eq!(target.dec_u(code), u64::MAX - 12345);
        let mut changed = source.band(Side::Positive);
        changed[0] ^= 1;
        assert!(target.adopt(Side::Positive, &changed).is_err());
    }
}
