//! W31B word codec: 64-bit Datalog words (`i64`/`u64`, Souffle's `number`,
//! `unsigned` and `address`) as `u32` codes with an exception dictionary.
//!
//! **Code function.** Let `s` be the signed view of word `w`.
//! The dictionary selects the smallest power-of-two `K >= 2²⁰` that fits its
//! static inputs with two spare slots per side (one dynamic slot plus
//! [`MISSING`] on the positive side). Increasing `K` moves both window edges.
//! * Window: `s ∈ [-(2³¹-K), 2³¹-K)` has code `low32(w)`; decoding is sign
//!   extension, so casts between the signed and unsigned views are the identity
//!   on codes.
//! * Positive band `[2³¹-K, 2³¹)` holds words with `s ≥ 2³¹-K`; negative band
//!   `[2³¹, 2³¹+K)` holds words with `s < -(2³¹-K)`.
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
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const MIN_BAND: u32 = 1 << 20;
// The largest power of two that leaves zero (the empty-slot marker) in
// the window. Code literals in [-2³⁰, 2³⁰) are direct for every dictionary.
const MAX_BAND: u32 = 1 << 30;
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
    /// Power-of-two width of each band, at most 2³⁰.
    fn band_width(&self) -> u32;
    /// The word at `slot` of `side`; [`EMPTY`] for an unclaimed dynamic slot.
    fn word(&self, side: Side, slot: u32) -> u64;
    /// Compare-and-swap an unclaimed slot from [`EMPTY`] to `word`, returning
    /// the previous word.
    fn claim(&self, side: Side, slot: u32, word: u64) -> u64;
    /// Number of static (ranked) words on `side`.
    fn statics(&self, side: Side) -> u32;
    fn count(&self, event: Event);
}

// Reflect the negative half around -1: [-p, p) maps exactly to [0, p).
#[inline(always)]
fn distance(word: u64) -> u64 {
    word ^ ((word as i64 >> 63) as u64)
}

#[inline(always)]
fn window(width: u32, word: u64) -> Option<u32> {
    if distance(word) < u64::from(NEGATIVE - width) {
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
fn base(width: u32, side: Side) -> u32 {
    match side {
        Side::Positive => NEGATIVE - width,
        Side::Negative => NEGATIVE,
    }
}

/// Dynamic slots on `side` after `statics` static words.
#[inline(always)]
fn capacity(width: u32, side: Side, statics: u32) -> u32 {
    match side {
        Side::Positive => width - 1 - statics,
        Side::Negative => width - statics,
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
    let width = slots.band_width();
    if code < NEGATIVE - width || code >= NEGATIVE + width {
        return code as i32 as i64 as u64;
    }
    slow_decode(slots, code)
}

#[inline(never)]
fn slow_decode<S: Slots + ?Sized>(slots: &S, code: u32) -> u64 {
    slots.count(Event::Decode);
    if code < NEGATIVE {
        slots.word(Side::Positive, code - (NEGATIVE - slots.band_width()))
    } else {
        slots.word(Side::Negative, code - NEGATIVE)
    }
}

/// Insertion position in a side's sorted static prefix. Dynamic slots are
/// deliberately not searched: their slot order is not word order.
#[inline(always)]
fn static_position<S: Slots + ?Sized>(slots: &S, side: Side, word: u64, statics: u32) -> u32 {
    let (mut low, mut high) = (0, statics);
    while low < high {
        let middle = low + (high - low) / 2;
        if slots.word(side, middle) < word { low = middle + 1; } else { high = middle; }
    }
    low
}

/// Monotone ceiling surrogate against static endpoints, in either the
/// signed or unsigned code order. A gap and its right neighbour can share
/// a rank: inclusive cuts are necessary; exact predicates stay residual.
#[inline(always)]
pub fn static_rank<S: Slots + ?Sized>(slots: &S, word: u64) -> u32 {
    let width = slots.band_width();
    if let Some(code) = window(width, word) { return code; }
    let side = side_of(word);
    base(width, side) + static_position(slots, side, word, slots.statics(side))
}

/// The code of `word` if it has one, without inserting or counting.
pub fn find<S: Slots + ?Sized>(slots: &S, word: u64, insert: bool) -> Option<u32> {
    let width = slots.band_width();
    if let Some(code) = window(width, word) {
        return Some(code);
    }
    let side = side_of(word);
    let statics = slots.statics(side);
    let low = static_position(slots, side, word, statics);
    if low < statics && slots.word(side, low) == word {
        return Some(base(width, side) + low);
    }
    let capacity = capacity(width, side, statics);
    let mut at = home(word, capacity);
    let mut probes = 0u32;
    while probes < capacity {
        let slot = statics + at;
        let held = slots.word(side, slot);
        if held == word {
            return Some(base(width, side) + slot);
        }
        if held == EMPTY {
            if !insert {
                return None;
            }
            let previous = slots.claim(side, slot, word);
            if previous == EMPTY {
                slots.count(Event::Insert);
                return Some(base(width, side) + slot);
            }
            if previous == word {
                return Some(base(width, side) + slot);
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
    match window(slots.band_width(), word) {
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
    match window(slots.band_width(), word) {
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
        pub fn rank_u(&self, word: u64) -> u32 {
            $crate::static_rank(self, word)
        }
        #[inline(always)]
        pub fn rank_n(&self, word: i64) -> i32 {
            $crate::static_rank(self, word as u64) as i32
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
    pub capacity: usize,
}
impl std::fmt::Display for Overflow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "at least {} static {:?} band words exceed the static capacity {}", self.words, self.side, self.capacity)
    }
}
impl std::error::Error for Overflow {}

/// Distinct exceptions seen while sizing the dictionary. Call [`Self::add`]
/// for every numeric input on each visit; duplicates and direct codes are free
/// of auxiliary storage.
pub struct StaticWords {
    sides: [HashSet<u64>; 2],
    // Only newly displaced words need hashing after the first visit.
    start: u64,
    end: u64,
    max_width: u32,
}

impl StaticWords {
    #[inline]
    pub fn add(&mut self, word: u64) {
        let distance = distance(word);
        if self.start <= distance && distance < self.end {
            let side = &mut self.sides[side_of(word) as usize];
            // Even an unrepresentable input cannot grow these sets without
            // bound: width + 1 witnesses suffice for a definitive Overflow.
            if side.len() <= self.max_width as usize {
                side.insert(word);
            }
        }
    }
}

impl Dictionary {
    /// Rank the distinct exceptions of a replayable input. `visit` must
    /// enumerate the same words on every call; it is called again only when
    /// the previous width was insufficient.
    pub fn new(visit: impl FnMut(&mut StaticWords)) -> Result<Self, Overflow> {
        Self::sized(MIN_BAND, MAX_BAND, visit)
    }

    fn sized(mut width: u32, max_width: u32, mut visit: impl FnMut(&mut StaticWords)) -> Result<Self, Overflow> {
        let mut input = StaticWords {
            sides: Default::default(), start: u64::from(NEGATIVE - width), end: u64::MAX, max_width,
        };
        loop {
            visit(&mut input);
            let previous = width;
            // Counts only grow as the window shrinks: widths too small for
            // these counts can be skipped without an input visit.
            for side in [Side::Positive, Side::Negative] {
                let words = input.sides[side as usize].len();
                loop {
                    let limit = width as usize - 2;
                    if words <= limit { break; }
                    if width == max_width {
                        return Err(Overflow { side, words, capacity: limit });
                    }
                    width *= 2;
                }
            }
            if previous == width { break; }
            input.end = input.start;
            input.start = u64::from(NEGATIVE - width);
        }

        // Both counts fit before allocating or populating either band.
        let statics = input.sides.each_ref().map(|set| set.len() as u32);
        let bands = input.sides.map(|words| {
            let mut band = Vec::with_capacity(width as usize);
            band.extend(words.into_iter().map(AtomicU64::new));
            band.sort_unstable_by_key(|word| word.load(Relaxed));
            band.resize_with(width as usize, || AtomicU64::new(EMPTY));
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
    fn band_width(&self) -> u32 {
        self.bands[0].len() as u32
    }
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

    const LIMIT: i64 = (NEGATIVE - MIN_BAND) as i64;

    fn dictionary(words: &[u64]) -> Dictionary {
        Dictionary::new(|set| words.iter().for_each(|&w| set.add(w))).unwrap()
    }

    fn words() -> Vec<u64> {
        [0, 1, -1, LIMIT - 1, -LIMIT, LIMIT, LIMIT + 5, i64::MAX, -LIMIT - 1, i64::MIN, -LIMIT - 9]
            .map(|w| w as u64)
            .to_vec()
    }

    #[test]
    fn static_rank_conservatively_orders_word_points() {
        for words in [vec![0, -1], vec![LIMIT + 3, LIMIT + 7, -LIMIT - 3, -LIMIT - 7, 0, -1]] {
            let input: Vec<_> = words.iter().map(|&x| x as u64).collect();
            let dict = dictionary(&input);
            for p in [i64::MIN, -LIMIT - 8, -LIMIT - 7, -LIMIT - 4, -LIMIT - 1,
                -LIMIT, -1, 0, LIMIT - 1, LIMIT, LIMIT + 3, LIMIT + 5, LIMIT + 8, i64::MAX] {
                // Intern first: a dynamic code need not be a static order rank.
                let word = dict.dec_n(dict.intern_n(p));
                let rank = dict.rank_u(word as u64);
                for &x in &input {
                    let code = dict.code(x).unwrap();
                    assert!(x > word as u64 || code <= rank);
                    assert!(x < word as u64 || code >= rank);
                    assert!((x as i64) > word || (code as i32) <= dict.rank_n(word));
                    assert!((x as i64) < word || (code as i32) >= dict.rank_n(word));
                }
            }
        }
    }

    #[test]
    fn oversized_static_bands_return_overflow() {
        // Fixed, tiny width; more than a whole band's actual distinct words
        // used to panic while copying slots, before the capacity check.
        let width = 8;
        for (side, first) in [(Side::Positive, u64::from(NEGATIVE)), (Side::Negative, i64::MIN as u64)] {
            let error = Dictionary::sized(width, width, |set| {
                for word in first..=first + u64::from(width) { set.add(word); }
            }).err().expect("overfull static band");
            assert_eq!(error.side, side);
            assert_eq!(error.words, width as usize + 1);
            assert_eq!(error.capacity, 6);
        }
    }

    #[test]
    fn growing_bands_reclassify_both_edges_before_ranking() {
        let center = i64::from(NEGATIVE);
        // Eight positive outliers force 8 -> 16. Eight *newly displaced*
        // positive words then force 16 -> 32. Rank both newly exposed edges.
        let input: Vec<_> = (center - 16..center - 8)
            .chain(center..center + 8)
            .chain([center - 32, center - 33, -center + 31, -center + 32, i64::MIN, 0])
            .map(|w| w as u64).collect();
        let mut visits = 0;
        let d = Dictionary::sized(8, 32, |set| {
            visits += 1;
            for &w in input.iter().rev() { set.add(w); set.add(w); }
        }).unwrap();
        assert_eq!(visits, 3);
        assert_eq!(d.band_width(), 32);
        assert_eq!(d.static_words(), [17, 2]);
        assert_eq!(d.code((center - 32) as u64), Some(NEGATIVE - 32));
        assert_eq!(d.code((-center + 31) as u64), Some(NEGATIVE + 1));
        for &a in &input {
            let code = d.code(a).unwrap();
            assert_eq!(d.lookup_u(a), code);
            assert_eq!(d.intern_u(a), code);
            assert_eq!(d.dec_u(code), a);
            for &b in &input {
                let other = d.code(b).unwrap();
                assert_eq!(code.cmp(&other), a.cmp(&b));
                assert_eq!((code as i32).cmp(&(other as i32)), (a as i64).cmp(&(b as i64)));
            }
        }
        assert_eq!(d.dynamic_words(), [0, 0]);
        for fresh in [center - 31, -center + 30] {
            assert_eq!(d.lookup_n(fresh), MISSING as i32);
            let code = d.intern_n(fresh);
            assert_ne!(code, MISSING as i32);
            assert_eq!(d.lookup_n(fresh), code);
            assert_eq!(d.dec_n(code), fresh);
        }
        assert_eq!(d.dynamic_words(), [1, 1]);
        assert_eq!(d.dec_u(MISSING), EMPTY);
    }

    #[test]
    fn last_dynamic_slot_and_missing_are_reserved() {
        let d = Dictionary::sized(8, 8, |set| {
            for i in 0..6 { set.add(u64::from(NEGATIVE) + i); }
            for i in 0..6 { set.add(i64::MIN as u64 + i); }
        }).unwrap();
        assert_eq!(d.intern_u(1 << 50), MISSING - 1);
        let mut last = [d.intern_u(i64::MIN as u64 + 8), d.intern_u(i64::MIN as u64 + 9)];
        last.sort_unstable();
        assert_eq!(last, [NEGATIVE + 6, NEGATIVE + 7]);
        assert_eq!(d.intern_u(1 << 51), MISSING);
        assert!(d.check().is_err());
    }

    #[test]
    fn window_codes_are_low_bits_and_decode_by_sign_extension() {
        let dictionary = dictionary(&[]);
        assert_eq!(dictionary.band_width(), MIN_BAND);
        for w in [0i64, 1, -1, LIMIT - 1, -LIMIT, 1 << 30, -(1 << 30)] {
            let code = dictionary.code(w as u64).unwrap();
            assert_eq!(code, w as u32);
            assert_eq!(dictionary.dec_n(code as i32), w);
            assert_eq!(dictionary.dec_u(code), w as u64);
        }
        assert_eq!(window(MIN_BAND, LIMIT as u64), None);
        assert_eq!(window(MIN_BAND, (-LIMIT - 1) as u64), None);
        assert_eq!(window(MAX_BAND, EMPTY), Some(0));
        assert_eq!(window(MAX_BAND, (-(1i64 << 30)) as u64), Some(0xc000_0000));
        assert_eq!(window(MAX_BAND, (1 << 30) - 1), Some(0x3fff_ffff));
    }

    #[test]
    fn static_codes_preserve_signed_and_unsigned_order() {
        let all = words();
        let dictionary = dictionary(&all);
        let codes: Vec<u32> = all.iter().map(|&w| dictionary.code(w).unwrap()).collect();
        // Original K=2²⁰: exact codes, including the ranked exceptions.
        assert_eq!(codes, [
            0, 1, u32::MAX, 0x7fef_ffff, 0x8010_0000, 0x7ff0_0000,
            0x7ff0_0001, 0x7ff0_0002, 0x8000_0002, 0x8000_0000, 0x8000_0001,
        ]);
        for (i, &a) in all.iter().enumerate() {
            assert_eq!(dictionary.dec_u(codes[i]), a);
            for (j, &b) in all.iter().enumerate() {
                assert_eq!((a as i64).cmp(&(b as i64)), (codes[i] as i32).cmp(&(codes[j] as i32)), "{a} {b}");
                assert_eq!(a.cmp(&b), codes[i].cmp(&codes[j]), "{a} {b}");
            }
        }
        // The first dynamic slot chosen by the original hash on each side.
        assert_eq!(dictionary.intern_u(1 << 32), 0x7ff7_f4a8);
        assert_eq!(dictionary.intern_n(-(1i64 << 32)) as u32, 0x8008_0b59);
    }

    #[test]
    fn lookups_miss_without_inserting_and_interns_are_canonical() {
        let dictionary = dictionary(&words());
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
        let dictionary = dictionary(&[]);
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
        let source = dictionary(&words());
        let target = dictionary(&words());
        let code = source.intern_u(u64::MAX - 12345);
        target.adopt(Side::Negative, &source.band(Side::Negative)).unwrap();
        target.adopt(Side::Positive, &source.band(Side::Positive)).unwrap();
        assert_eq!(target.dec_u(code), u64::MAX - 12345);
        let mut changed = source.band(Side::Positive);
        changed[0] ^= 1;
        assert!(target.adopt(Side::Positive, &changed).is_err());
    }
}
