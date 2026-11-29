//! Bit operations with exact source-language semantics, shared by the CPU
//! engine (the oracle) and generated CUDA code.
//!
//! [`Bits`] is a nominal namespace: a `datalog!` program calls
//! `Bits::ql_bit_shift_right(x, n)` and the same function runs on the host and,
//! through cuda-oxide, on the device. Every function uses only `core`, has no
//! branch, panic or loop, and is defined for every input, independent of the
//! build profile (`overflow-checks` does not change any result).
//!
//! Families:
//! - `ql_*`: CodeQL `int` built-ins. 32-bit two's complement; shift counts are
//!   taken modulo 32 (QL specification, built-ins for `int`).
//!   `bitShiftRight` zero-fills, `bitShiftRightSigned` sign-extends.
//! - `souffle_*_n` / `souffle_*_u`: Soufflé 2.4 functors on a 64-bit build,
//!   `number` = `i64`, `unsigned` = `u64`. Shift counts are taken modulo 64
//!   (`RAM_BIT_SHIFT_MASK`). `bshr` is arithmetic on `number`, logical on
//!   `unsigned`; `bshru` is logical on both. `land`/`lor`/`lxor`/`lnot` are
//!   logical (operands are true when nonzero) and return 0 or 1.
//! - Width-suffixed extras on `u32`/`u64`: population count, leading/trailing
//!   zero count (`width` for zero), bit and byte reversal, rotation (count
//!   modulo width), parity, and bit-field extract/insert.
//!
//! Bit-field semantics, width `W`: the operand is an infinite two's-complement
//! extension of `x` (zeros for `extract`/`insert`, its sign for
//! `extract_signed`). `extract(x, pos, len)` is `floor(x / 2^pos) mod 2^len`;
//! `extract_signed` sign-extends that field from its bit `len - 1` and is 0 for
//! `len == 0`; `insert(base, field, pos, len)` replaces bits `[pos, pos+len)`
//! of `base` within `[0, W)` by the low bits of `field`. No count is masked or
//! wrapped: `pos >= W` reads only extension bits, `len >= W` keeps them all.

/// Nominal namespace of the device bit-operation library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Bits;

macro_rules! souffle {
    ($t:ty, $u:ty, $and:ident, $or:ident, $xor:ident, $not:ident, $shl:ident, $shr:ident, $shru:ident,
     $land:ident, $lor:ident, $lxor:ident, $lnot:ident) => {
        #[inline(always)]
        pub const fn $and(a: $t, b: $t) -> $t { a & b }
        #[inline(always)]
        pub const fn $or(a: $t, b: $t) -> $t { a | b }
        #[inline(always)]
        pub const fn $xor(a: $t, b: $t) -> $t { a ^ b }
        #[inline(always)]
        pub const fn $not(a: $t) -> $t { !a }
        /// Count modulo 64; the cast keeps its low six bits.
        #[inline(always)]
        pub const fn $shl(a: $t, n: $t) -> $t { a.wrapping_shl(n as u32) }
        /// Arithmetic for `number`, logical for `unsigned` (the carrier's `>>`).
        #[inline(always)]
        pub const fn $shr(a: $t, n: $t) -> $t { a.wrapping_shr(n as u32) }
        /// Always logical.
        #[inline(always)]
        pub const fn $shru(a: $t, n: $t) -> $t { (a as $u).wrapping_shr(n as u32) as $t }
        #[inline(always)]
        pub const fn $land(a: $t, b: $t) -> $t { ((a != 0) & (b != 0)) as $t }
        #[inline(always)]
        pub const fn $lor(a: $t, b: $t) -> $t { ((a != 0) | (b != 0)) as $t }
        #[inline(always)]
        pub const fn $lxor(a: $t, b: $t) -> $t { ((a != 0) ^ (b != 0)) as $t }
        #[inline(always)]
        pub const fn $lnot(a: $t) -> $t { (a == 0) as $t }
    };
}

macro_rules! extras {
    ($u:ty, $s:ty, $mask:ident, $popc:ident, $clz:ident, $ctz:ident, $brev:ident, $bswap:ident, $rotl:ident,
     $rotr:ident, $extract:ident, $extract_signed:ident, $insert:ident) => {
        /// The low `len` bits set; every bit from the width on.
        #[inline(always)]
        const fn $mask(len: u32) -> $u { if len < <$u>::BITS { (1 << len) - 1 } else { <$u>::MAX } }
        #[inline(always)]
        pub const fn $popc(x: $u) -> u32 { x.count_ones() }
        /// The width for zero.
        #[inline(always)]
        pub const fn $clz(x: $u) -> u32 { x.leading_zeros() }
        /// The width for zero.
        #[inline(always)]
        pub const fn $ctz(x: $u) -> u32 { x.trailing_zeros() }
        #[inline(always)]
        pub const fn $brev(x: $u) -> $u { x.reverse_bits() }
        #[inline(always)]
        pub const fn $bswap(x: $u) -> $u { x.swap_bytes() }
        /// Count modulo the width.
        #[inline(always)]
        pub const fn $rotl(x: $u, n: u32) -> $u { x.rotate_left(n) }
        /// Count modulo the width.
        #[inline(always)]
        pub const fn $rotr(x: $u, n: u32) -> $u { x.rotate_right(n) }
        /// Bits `[pos, pos+len)` of the zero-extended `x`, at bit 0.
        #[inline(always)]
        pub const fn $extract(x: $u, pos: u32, len: u32) -> $u {
            // A wrapped shift, then cleared when `pos` is past the width:
            // arithmetic, so no operand load or shift sits behind a branch.
            let inside = ((pos < <$u>::BITS) as $u).wrapping_neg();
            x.wrapping_shr(pos) & inside & Self::$mask(len)
        }
        /// The field of the sign-extended `x`, sign-extended from its top bit.
        #[inline(always)]
        pub const fn $extract_signed(x: $s, pos: u32, len: u32) -> $s {
            let field = x >> if pos < <$u>::BITS { pos } else { <$u>::BITS - 1 };
            if len == 0 { 0 } else if len >= <$u>::BITS { field } else {
                let up = <$u>::BITS - len;
                (field << up) >> up
            }
        }
        /// `base` with bits `[pos, pos+len)` replaced by the low bits of `field`.
        #[inline(always)]
        pub const fn $insert(base: $u, field: $u, pos: u32, len: u32) -> $u {
            let inside = ((pos < <$u>::BITS) as $u).wrapping_neg();
            let mask = Self::$mask(len).wrapping_shl(pos) & inside;
            (base & !mask) | (field.wrapping_shl(pos) & mask)
        }
    };
}

impl Bits {
    extras!(u32, i32, mask32, popc32, clz32, ctz32, brev32, bswap32, rotl32, rotr32,
        extract32, extract_signed32, insert32);
    extras!(u64, i64, mask64, popc64, clz64, ctz64, brev64, bswap64, rotl64, rotr64,
        extract64, extract_signed64, insert64);

    /// 1 when the number of set bits is odd.
    #[inline(always)]
    pub const fn parity32(x: u32) -> u32 { x.count_ones() & 1 }
    /// 1 when the number of set bits is odd. Folding the halves first keeps
    /// one POPC; LLVM expands `u64::count_ones() & 1` into a shift/xor tree.
    #[inline(always)]
    pub const fn parity64(x: u64) -> u32 { Self::parity32((x ^ (x >> 32)) as u32) }
}

impl Bits {
    // CodeQL `int`.
    #[inline(always)]
    pub const fn ql_bit_and(a: i32, b: i32) -> i32 { a & b }
    #[inline(always)]
    pub const fn ql_bit_or(a: i32, b: i32) -> i32 { a | b }
    #[inline(always)]
    pub const fn ql_bit_xor(a: i32, b: i32) -> i32 { a ^ b }
    #[inline(always)]
    pub const fn ql_bit_not(a: i32) -> i32 { !a }
    /// Count modulo 32; a negative count uses its low five bits.
    #[inline(always)]
    pub const fn ql_bit_shift_left(a: i32, n: i32) -> i32 { a.wrapping_shl(n as u32) }
    /// Zero-filling (Java `>>>`), count modulo 32.
    #[inline(always)]
    pub const fn ql_bit_shift_right(a: i32, n: i32) -> i32 { (a as u32).wrapping_shr(n as u32) as i32 }
    /// Sign-extending (Java `>>`), count modulo 32.
    #[inline(always)]
    pub const fn ql_bit_shift_right_signed(a: i32, n: i32) -> i32 { a.wrapping_shr(n as u32) }

    // Soufflé `number` and `unsigned` on a 64-bit build.
    souffle!(i64, u64, souffle_band_n, souffle_bor_n, souffle_bxor_n, souffle_bnot_n, souffle_bshl_n,
        souffle_bshr_n, souffle_bshru_n, souffle_land_n, souffle_lor_n, souffle_lxor_n, souffle_lnot_n);
    souffle!(u64, u64, souffle_band_u, souffle_bor_u, souffle_bxor_u, souffle_bnot_u, souffle_bshl_u,
        souffle_bshr_u, souffle_bshru_u, souffle_land_u, souffle_lor_u, souffle_lxor_u, souffle_lnot_u);
}

