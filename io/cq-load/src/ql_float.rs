//! CodeQL binary64. The numeric operations here use only `core` and are shared
//! by host expressions and CUDA kernels. Formatting and loading live in `scalar`.
use core::ops::{Add, Div, Mul, Neg, Rem, Sub};

const SIGN: u64 = 1 << 63;
const INF: u64 = 0x7ff0_0000_0000_0000;
const HIDDEN: u64 = 1 << 52;
const FRACTION: u64 = HIDDEN - 1;

/// A binary64 stored as its unsigned radix ordinal. Every non-NaN bit pattern
/// round trips exactly, including signed zeros. All NaNs compare equal and
/// above positive infinity, and decode as the positive canonical quiet NaN.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct QlFloat(u64);

impl QlFloat {
    pub const NAN: Self = Self(u64::MAX);
    pub const INFINITY: Self = Self(SIGN | INF);
    pub const NEG_INFINITY: Self = Self(!(SIGN | INF));

    #[inline]
    pub const fn from_f64(value: f64) -> Self {
        let bits = value.to_bits();
        if bits & !SIGN > INF { Self::NAN }
        else if bits & SIGN == 0 { Self(bits ^ SIGN) }
        else { Self(!bits) }
    }

    #[inline]
    pub const fn to_f64(self) -> f64 {
        let bits = if self.0 == u64::MAX { 0x7ff8_0000_0000_0000 }
            else if self.0 & SIGN == 0 { !self.0 }
            else { self.0 ^ SIGN };
        f64::from_bits(bits)
    }

    #[inline]
    pub const fn key(self) -> u64 { self.0 }

    /// Decode an ordinal. Reserved ordinals (which would encode noncanonical
    /// NaNs) also map to the one NaN; they never enter a set as distinct keys.
    #[inline]
    pub const fn from_key(key: u64) -> Self {
        if key < Self::NEG_INFINITY.0 || key > Self::INFINITY.0 { Self::NAN }
        else { Self(key) }
    }

    /// Order-preserving signed intermediate used in relational row lanes.
    /// Packing this as an I64 field cancels the sign bias and yields `key()`.
    #[inline]
    pub const fn lane(self) -> i64 { (self.0 ^ SIGN) as i64 }

    #[inline]
    pub const fn from_lane(lane: i64) -> Self { Self::from_key(lane as u64 ^ SIGN) }

    #[inline]
    pub const fn from_long(value: i64) -> Self { Self::from_f64(value as f64) }

    /// Like Java's narrowing cast: truncate toward zero, saturate at the
    /// signed limits, and map NaN to zero (Rust `as` has the same semantics).
    #[inline]
    pub const fn to_long(self) -> i64 { self.to_f64() as i64 }

    /// Exact power of two, including each of the 52 subnormal powers.
    #[inline]
    pub const fn pow2(k: i64) -> Self {
        let bits = if k < -1074 { 0 }
            else if k < -1022 { 1 << (k + 1074) }
            else if k <= 1023 { ((k + 1023) as u64) << 52 }
            else { INF };
        Self(bits | SIGN)
    }

    #[inline]
    pub const fn abs(self) -> Self {
        if self.0 & SIGN == 0 { Self(!self.0 | SIGN) } else { self }
    }

    /// Java Math.min (NaN propagates, unlike minimum under `Ord`).
    #[inline]
    pub const fn minimum(self, rhs: Self) -> Self {
        if self.0 == u64::MAX || rhs.0 == u64::MAX { Self::NAN }
        else if self.0 < rhs.0 { self } else { rhs }
    }

    /// Java Math.max: the canonical NaN is already above every number.
    #[inline]
    pub const fn maximum(self, rhs: Self) -> Self {
        if self.0 > rhs.0 { self } else { rhs }
    }

    #[inline]
    pub const fn next_up(self) -> Self {
        if self.0 >= Self::INFINITY.0 { self }
        else if self.0 == SIGN - 1 { Self(SIGN + 1) } // -0 -> +min subnormal
        else { Self(self.0 + 1) }
    }

    #[inline]
    pub const fn next_down(self) -> Self {
        if self.0 == Self::NEG_INFINITY.0 || self.0 == u64::MAX { self }
        else if self.0 == SIGN { Self(SIGN - 2) } // +0 -> -min subnormal
        else { Self(self.0 - 1) }
    }

    #[inline]
    pub const fn floor(self) -> Self { self.round_integral(false) }

    #[inline]
    pub const fn ceil(self) -> Self { self.round_integral(true) }

    #[inline]
    const fn round_integral(self, up: bool) -> Self {
        let bits = self.to_f64().to_bits();
        let mag = bits & !SIGN;
        let exp = (mag >> 52) as i32 - 1023;
        if exp >= 52 || mag == 0 { return self; } // integral, infinite, NaN or ±0
        let away = up == (bits & SIGN == 0);
        let rounded = if exp < 0 {
            (bits & SIGN) | if away { 1.0f64.to_bits() } else { 0 }
        } else {
            let mask = (1u64 << (52 - exp)) - 1;
            if bits & mask == 0 { return self; }
            (bits & !mask) + if away { mask + 1 } else { 0 }
        };
        Self::from_f64(f64::from_bits(rounded))
    }
}

impl Default for QlFloat {
    fn default() -> Self { Self::from_f64(0.0) }
}

impl Neg for QlFloat {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        if self.0 == u64::MAX { self } else { Self(!self.0) }
    }
}

macro_rules! binary {
    ($trait:ident, $method:ident, $op:tt) => {
        impl $trait for QlFloat {
            type Output = Self;
            #[inline]
            fn $method(self, rhs: Self) -> Self {
                Self::from_f64(self.to_f64() $op rhs.to_f64())
            }
        }
    };
}
binary!(Add, add, +);
binary!(Sub, sub, -);
binary!(Div, div, /);

impl Mul for QlFloat {
    type Output = Self;
    // cuda-oxide consumes the same MIR on host/device; its explicit NVVM RN
    // intrinsics cannot execute on the host. Return the rounded *integer key*
    // over a noinline ABI boundary. Even with contraction enabled elsewhere,
    // an enclosing add/sub cannot become part of this binary64 multiply.
    #[inline(never)]
    fn mul(self, rhs: Self) -> Self {
        Self::from_f64(self.to_f64() * rhs.to_f64())
    }
}

// Normalize a nonzero finite magnitude into (53-bit significand, exponent
// field). Subnormals use the same implicit bit, with a nonpositive exponent.
#[inline]
fn normalized(bits: u64) -> (u64, i32) {
    let exp = (bits >> 52) as i32;
    if exp == 0 {
        let shift = bits.leading_zeros() - 11;
        (bits << shift, 1 - shift as i32)
    } else {
        (HIDDEN | (bits & FRACTION), exp)
    }
}

impl Rem for QlFloat {
    type Output = Self;
    // Java % is truncating fmod, *not* IEEE remainder. Reduce significands
    // exactly rather than forming a rounded/possibly infinite float quotient.
    // This also avoids an external libm fmod call in generated PTX.
    fn rem(self, rhs: Self) -> Self {
        let bits = self.to_f64().to_bits();
        let sign = bits & SIGN;
        let x = bits & !SIGN;
        let y = rhs.to_f64().to_bits() & !SIGN;
        if x >= INF || y > INF || y == 0 { return Self::NAN; }
        if x < y { return self; } // includes finite % infinity
        let (mut n, mut e) = normalized(x);
        let (d, de) = normalized(y);
        loop {
            if n >= d { n -= d; }
            if n == 0 { return Self::from_f64(f64::from_bits(sign)); }
            if e == de { break; }
            // n < d. Skip leading zero quotient bits, but never shift beyond
            // the divisor's exponent or bring n up to twice the divisor.
            let shift = (n.leading_zeros() as i32 - 11).max(1).min(e - de);
            n <<= shift;
            e -= shift;
        }
        let shift = n.leading_zeros() as i32 - 11;
        n <<= shift;
        e -= shift;
        let mag = if e <= 0 { n >> (1 - e) }
            else { ((e as u64) << 52) | (n & FRACTION) };
        Self::from_f64(f64::from_bits(sign | mag))
    }
}
