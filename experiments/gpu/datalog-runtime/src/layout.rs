//! Scalar schemas and packed field metadata for typed radix layouts.
use crate::{Column, Word};
use cuda_core::DeviceCopy;

/// A most-significant-first packed column. Signed values use sign-bit bias.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PackedField {
    pub bits: u32,
    pub shift: u32,
    pub signed: u32,
}
// SAFETY: all fields are plain integers with no host-side ownership.
unsafe impl DeviceCopy for PackedField {}

mod sealed {
    pub trait Scalar {}
    pub trait Tuple {}
}

/// Native scalar domains accepted by a device layout.
pub trait Scalar: sealed::Scalar + 'static {
    type Logical: 'static;
    /// Preserve the scalar's storage bits in the runtime's signed numeric lane.
    fn encode(value: &Self::Logical) -> i64;
    // DECODE ?: Scalar inverse lacks a caller-level opaque-read/publication requirement.
    fn decode(value: i128) -> Self::Logical;
    const COLUMN: Column;
    /// Ordinary relation codes occupy at most 32 key bits. A QL float
    /// carries its binary64 ordinal directly rather than a dictionary code.
    const MAX_KEY_BITS: u32 = 32;
    const MIN: i128 = if Self::COLUMN.is_signed() {
        -(1i128 << (Self::COLUMN.bits() - 1))
    } else {
        0
    };
    const MAX: i128 = (1i128 << Self::COLUMN.bits()) - 1 + Self::MIN;
}
/// Encode an identity-domain scalar without naming its Rust type in generated code.
pub fn encode_scalar<T: Scalar<Logical = T>>(value: &T) -> i64 {
    T::encode(value)
}

macro_rules! scalars {
    ($($ty:ty => $column:ident),* $(,)?) => {$(
        impl sealed::Scalar for $ty {}
        impl Scalar for $ty {
            type Logical = Self;
            const COLUMN: Column = Column::$column;
            fn encode(value: &Self) -> i64 { *value as i64 }
            // DECODE ?: numeric Scalar inverse has no local logical-consumer evidence.
            fn decode(value: i128) -> Self { value as Self }
        }
    )*};
}
scalars!(u8 => U8, i8 => I8, u16 => U16, i16 => I16,
    u32 => U32, i32 => I32, u64 => U64, i64 => I64);
#[cfg(target_pointer_width = "32")]
scalars!(usize => U32, isize => I32);
#[cfg(target_pointer_width = "64")]
scalars!(usize => U64, isize => I64);
impl sealed::Scalar for bool {}
impl Scalar for bool {
    type Logical = bool;
    fn encode(value: &bool) -> i64 {
        *value as i64
    }
    // DECODE ?: boolean Scalar inverse needs caller evidence rather than type spelling.
    fn decode(value: i128) -> bool {
        value != 0
    }
    const COLUMN: Column = Column::U8;
    const MAX: i128 = 1;
}
impl<T: 'static, C: crate::SymbolCodec<T> + 'static> sealed::Scalar for crate::Symbol<T, C> {}
impl<T: 'static, C: crate::SymbolCodec<T> + 'static> Scalar for crate::Symbol<T, C> {
    type Logical = T;
    fn encode(value: &T) -> i64 {
        C::code(value) as i64
    }
    // DECODE ?: Symbol Scalar delegates dictionary inversion without a caller publication fact.
    fn decode(value: i128) -> T {
        C::decode(value as u32)
    }
    const COLUMN: Column = Column::U32;
}

// These domains retain their authored Rust type and methods in device expressions.
// Encoding is an identity representation: coefficients and epoch days, respectively.
impl<const SCALE: u32> sealed::Scalar for cq_load::Decimal<SCALE> {}
impl<const SCALE: u32> Scalar for cq_load::Decimal<SCALE> {
    type Logical = Self;
    const COLUMN: Column = {
        assert!(SCALE <= 18, "Decimal scale must be at most 18");
        Column::I64
    };
    fn encode(value: &Self) -> i64 {
        value.scaled()
    }
    // DECODE ?: Decimal construction needs caller read evidence despite identity storage.
    fn decode(value: i128) -> Self {
        const {
            assert!(SCALE <= 18, "Decimal scale must be at most 18");
        }
        // SAFETY: Decimal is transparent over i64; every coefficient is valid
        // at the supported scale. Avoid the host constructor's String error path.
        unsafe { core::mem::transmute::<i64, Self>(value as i64) }
    }
}
impl sealed::Scalar for cq_load::Date {}
impl Scalar for cq_load::Date {
    type Logical = Self;
    const COLUMN: Column = Column::I32;
    fn encode(value: &Self) -> i64 {
        value.days_since_epoch() as i64
    }
    // DECODE ?: epoch-day Date construction carries no caller read or publication fact.
    fn decode(value: i128) -> Self {
        Self::from_days(value as i32)
    }
}

impl sealed::Scalar for cq_load::QlFloat {}
impl Scalar for cq_load::QlFloat {
    type Logical = Self;
    const COLUMN: Column = Column::I64;
    const MAX_KEY_BITS: u32 = 64;
    // Row lanes compare as i64. The packer's sign-bit flip then restores
    // the exact unsigned QlFloat::key(), so radix, joins and Eq agree.
    #[inline]
    fn encode(value: &Self) -> i64 { value.lane() }
    #[inline]
    fn decode(value: i128) -> Self { Self::from_lane(value as i64) }
}

/// A tuple of scalar columns in recorded layout order, including `()`.
/// Each tuple supports up to sixteen columns; key and value schemas concatenate.
pub trait ScalarTuple: sealed::Tuple + 'static {
    const COLUMNS: &'static [Column];
    const MAX_KEY_BITS: &'static [u32];
    type Row<'a>;

    /// Pack a borrowed logical row in declaration order (DL-DevicePacking).
    /// The sealed scalars already encode into their declared native domains;
    /// no per-row arity, width, or range check is needed.
    fn pack_row<W: Word>(row: Self::Row<'_>) -> W;
}
impl sealed::Tuple for () {}
impl ScalarTuple for () {
    const COLUMNS: &'static [Column] = &[];
    const MAX_KEY_BITS: &'static [u32] = &[];
    type Row<'a> = ();

    fn pack_row<W: Word>((): ()) -> W {
        W::zero()
    }
}
#[inline(always)]
fn insert_scalar<S: Scalar, W: Word>(word: &mut W, shift: &mut u32, value: &S::Logical) {
    let bits = S::COLUMN.bits();
    *shift -= bits;
    // For signed native values subtracting the minimum flips the sign bit
    // within the field. Wrapping also preserves the full-width u64 domain.
    let ordinal = (S::encode(value) as u64).wrapping_sub(S::MIN as u64);
    word.insert(*shift, bits, ordinal);
}

macro_rules! tuples {
    ($first:ident:$head:ident $(, $rest:ident:$tail:ident)*) => {
        impl<$first: Scalar, $($rest: Scalar),*> sealed::Tuple for ($first, $($rest,)*) {}
        impl<$first: Scalar, $($rest: Scalar),*> ScalarTuple for ($first, $($rest,)*) {
            const COLUMNS: &'static [Column] = &[$first::COLUMN, $($rest::COLUMN),*];
            const MAX_KEY_BITS: &'static [u32] = &[$first::MAX_KEY_BITS, $($rest::MAX_KEY_BITS),*];
            type Row<'a> = (&'a $first::Logical, $(&'a $rest::Logical,)*);

            #[inline]
            fn pack_row<W: Word>(($head, $($tail,)*): Self::Row<'_>) -> W {
                let mut shift = const {
                    let bits = $first::COLUMN.bits() $(+ $rest::COLUMN.bits())*;
                    assert!(bits <= W::BITS, "packing exceeds the selected word width");
                    bits
                };
                let mut word = W::zero();
                insert_scalar::<$first, W>(&mut word, &mut shift, $head);
                $(insert_scalar::<$rest, W>(&mut word, &mut shift, $tail);)*
                word
            }
        }
        tuples!($($rest:$tail),*);
    };
    () => {};
}
tuples!(A:a, B:b, C:c, D:d, E:e, F:f, G:g, H:h, I:i, J:j, K:k, L:l, M:m, N:n, O:o, P:p);


#[cfg(test)]
mod tests {
    use super::*;
    use crate::Packing;
    use std::mem::{align_of, size_of};

    #[test]
    fn scalar_encoding_preserves_identity_storage_bits() {
        assert_eq!(encode_scalar(&u64::MAX), -1);
        // DECODE P: diagnostic unsigned identity assertion exposes the reconstructed maximum.
        assert_eq!(<u64 as Scalar>::decode(-1), u64::MAX);
        assert_eq!(encode_scalar(&i64::MIN), i64::MIN);
        assert_eq!(encode_scalar(&true), 1);
        assert_eq!(encode_scalar(&false), 0);
    }


    #[test]
    fn ql_float_packs_its_unsigned_ordinal_in_a_signed_row_lane() {
        use crate::{QlFloat as F, RadixLayout};
        type Layout = RadixLayout<(F,), (), u64, u64, ()>;
        let packing = Layout::derive_packing().unwrap();
        Layout::check_schema(&packing).unwrap();
        let ordered = [F::NEG_INFINITY, F::from_f64(-0.0), F::default(),
            F::from_f64(f64::from_bits(1)), F::INFINITY, F::NAN];
        for pair in ordered.windows(2) {
            assert!(encode_scalar(&pair[0]) < encode_scalar(&pair[1]));
        }
        for value in ordered {
            assert_eq!(<(F,)>::pack_row::<u64>((&value,)), value.key());
            assert_eq!(packing.pack::<u64>(&[value.lane() as i128]).unwrap(), value.key());
            assert_eq!(<F as Scalar>::decode(packing.unpack(value.key()).unwrap()[0]), value);
        }
    }
    #[test]
    fn typed_edb_rows_match_checked_integer_packing() {
        assert_eq!(<()>::pack_row::<u64>(()), 0);
        type Wide = (bool, i16, u64, i64, u8);
        let packing = Packing::with_columns(Wide::COLUMNS).unwrap();
        for (flag, signed, unsigned, long, byte) in [
            (true, i16::MIN, u64::MAX, i64::MIN, u8::MAX),
            (false, i16::MAX, 0, i64::MAX, 0),
            (true, -1, 0xcdef_fedc_0123_3210, -7, 0x61),
        ] {
            let values = [flag as i128, signed as i128, unsigned as i128, long as i128, byte as i128];
            assert_eq!(
                Wide::pack_row::<[u64; 3]>((&flag, &signed, &unsigned, &long, &byte)),
                packing.pack::<[u64; 3]>(&values).unwrap()
            );
        }
    }

    #[test]
    fn decimal_and_date_layouts_preserve_authored_scalar_domains() {
        use cq_load::{Date, Decimal};

        type Amount = Decimal<2>;
        assert_eq!(size_of::<Amount>(), size_of::<i64>());
        assert_eq!(align_of::<Amount>(), align_of::<i64>());
        assert_eq!(size_of::<Date>(), size_of::<i32>());
        assert_eq!(align_of::<Date>(), align_of::<i32>());
        assert_eq!(
            <(Amount, Date) as ScalarTuple>::COLUMNS,
            &[Column::I64, Column::I32]
        );
        for coefficient in [i64::MIN, -12345, 0, 12345, i64::MAX] {
            // DECODE P: diagnostic Decimal fixture constructs the expected coefficient answer.
            let amount = Amount::from_scaled(coefficient).unwrap();
            assert_eq!(encode_scalar(&amount), coefficient);
            // DECODE P: diagnostic Decimal round trip exposes each reconstructed coefficient.
            let decoded = <Amount as Scalar>::decode(coefficient as i128);
            assert_eq!(decoded, amount);
            assert_eq!(decoded.scaled(), coefficient);
        }
        // DECODE P: diagnostic scale-18 fixture constructs the expected fractional answer.
        let fine = Decimal::<18>::from_scaled(-1).unwrap();
        // DECODE P: diagnostic fine-scale round trip exposes a reconstructed Decimal.
        assert_eq!(
            <Decimal<18> as Scalar>::decode(encode_scalar(&fine) as i128),
            fine
        );
        for days in [i32::MIN, -1, 0, 1, i32::MAX] {
            // DECODE P: diagnostic Date fixture constructs the expected epoch-day answer.
            let date = Date::from_days(days);
            assert_eq!(encode_scalar(&date), days as i64);
            // DECODE P: diagnostic Date round trip exposes each reconstructed date.
            assert_eq!(<Date as Scalar>::decode(days as i128), date);
        }
        // DECODE P: diagnostic Decimal ordering assertion exposes both inverse values.
        assert!(<Amount as Scalar>::decode(-1) < <Amount as Scalar>::decode(0));
        // DECODE P: diagnostic Date ordering assertion exposes both inverse dates.
        assert!(<Date as Scalar>::decode(-1) < <Date as Scalar>::decode(0));
    }

    #[test]
    fn typed_key_schema_and_field_abi() {
        use crate::RadixLayout;
        assert_eq!(size_of::<PackedField>(), 12);
        type Layout = RadixLayout<(i32, u64, u16), (), u128, u64, ()>;
        assert_eq!(Layout::derive_packing().unwrap(),
            Packing::with_columns(&[Column::I32, Column::U64, Column::U16]).unwrap());
        assert_eq!(RadixLayout::<(), (), u64, u64, ()>::derive_packing().unwrap().bits(), 0);
    }

    #[test]
    fn runtime_key_widths_round_trip_and_bound_the_carrier() {
        type Layout = crate::RadixLayout<(u32, u32, u32), (), u128, u64, ()>;
        for widths in [[1, 1, 1], [21, 17, 17], [32, 32, 32]] {
            let fields = widths.map(|bits| (bits, false));
            let packing = Layout::derive_packing_with_fields(&fields).unwrap();
            assert_eq!(packing.bits(), widths.iter().sum::<u32>());
            let row = widths.map(|bits| (1_i128 << bits) - 1);
            let word = packing.pack::<u128>(&row).unwrap();
            // DECODE P: runtime-width round-trip publishes decoded diagnostic fields.
            assert_eq!(packing.unpack(word).unwrap(), row);
            let permuted = packing.permute(&[2, 0, 1]).unwrap();
            assert_eq!(permuted.widths().collect::<Vec<_>>(),
                [widths[2], widths[0], widths[1]]);
        }
        assert!(Layout::derive_packing_with_fields(&[(33, false); 3]).is_err());
        assert!(Layout::derive_packing_with_fields(&[(1, true); 3]).is_err());
        assert!(Layout::derive_packing_with_fields(&[(1, false); 2]).is_err());
        assert!(Layout::derive_packing_with_fields(&[(0, false); 3]).is_err());
        type Small = crate::RadixLayout<(u8,), (), u64, u64, ()>;
        assert!(Small::derive_packing_with_fields(&[(9, false)]).is_err());
        type ShortWord = crate::RadixLayout<(u32, u32, u32), (), u64, u64, ()>;
        assert!(ShortWord::derive_packing_with_fields(&[(32, false); 3]).is_err());
    }

    #[test]
    fn runtime_key_policy_keeps_wide_payloads_and_generic_packing() {
        type Layout = crate::RadixLayout<(i64,), (u64,), u64, u64, crate::Buffer<u64>>;
        let packing = Layout::derive_packing_with_fields(&[(17, true)]).unwrap();
        let word = packing.pack::<u64>(&[-65_536]).unwrap();
        // DECODE P: signed runtime-width test publishes the boundary value.
        assert_eq!(packing.unpack(word).unwrap(), [-65_536]);
        assert!(Layout::check_schema(&Layout::derive_packing().unwrap()).is_err());
        let generic = Packing::with_fields(&[(64, false)]).unwrap();
        assert_eq!(generic.pack::<u64>(&[u64::MAX as i128]).unwrap(), u64::MAX);
        type Unit = crate::RadixLayout<(), (), u64, u64, ()>;
        assert_eq!(Unit::derive_packing_with_fields(&[]).unwrap().bits(), 0);
    }

    fn key_fields<W: crate::Word>(columns: &[Column], rows: &[Vec<i128>]) {
        use crate::radix_run::{device, RadixKeysView, RadixLayoutView, RadixRunView};
        let packing = Packing::with_columns(columns).unwrap();
        let fields = packing.packed_fields().collect::<Vec<_>>();
        let words = rows.iter().map(|row| packing.pack::<W>(row).unwrap()).collect::<Vec<_>>();
        let offsets = (0..=rows.len() as u64).collect::<Vec<_>>();
        let run = RadixRunView {
            keys: words.as_ptr(), offsets: offsets.as_ptr(), directory: std::ptr::null(),
            keys_len: rows.len() as u64, items: rows.len() as u64, radix_bits: 0, unit_offsets: 0,
        };
        let runs = [run];
        let view = RadixLayoutView {
            keys: RadixKeysView {
                runs: runs.as_ptr(), run_count: 1, reserved: 0,
                items: rows.len() as u64, snapshot: 1,
            },
            fields: fields.as_ptr(), field_count: fields.len() as u32, bits: packing.bits(),
            count: std::ptr::null(),
        };
        for (position, row) in rows.iter().enumerate() {
            let (index, cursor) = unsafe { device::locate_key(view.keys, position as u64) };
            assert_eq!(index, 0);
            for (column, &expected) in row.iter().enumerate() {
                assert_eq!(unsafe { device::decode_key(view, 0, position as u64, column as u32) }, expected as i64);
                assert_eq!(unsafe { device::decode_key(view, index, cursor, column as u32) }, expected as i64);
            }
            let prefix = row.iter().map(|&value| value as i64).collect::<Vec<_>>();
            for length in 0..=row.len() {
                let (low, high, valid) = unsafe { device::encode_prefix(view, prefix.as_ptr(), length as u32) };
                assert!(valid);
                let first = rows.partition_point(|candidate| candidate[..length] < row[..length]);
                let last = rows.partition_point(|candidate| candidate[..length] <= row[..length]);
                assert_eq!(unsafe { device::interval(run, low, high) }, (first as u64, last as u64));
            }
        }
        assert_eq!(unsafe { device::locate_key(view.keys, rows.len() as u64) }.0, 1);
    }

    #[test]
    fn radix_key_decode_and_encoded_prefix_preserve_full_domains() {
        key_fields::<u64>(&[Column::I64], &[vec![i64::MIN as i128], vec![i64::MAX as i128]]);
        key_fields::<u128>(&[Column::I8, Column::U64, Column::I32], &[
            vec![-128, u64::MAX as i128, i32::MIN as i128],
            vec![127, 0, i32::MAX as i128],
        ]);
        let rows = vec![
            vec![0, i64::MIN as i128, 0], vec![0, -1, u64::MAX as i128],
            vec![0, i64::MAX as i128, 1], vec![255, i64::MAX as i128, u64::MAX as i128],
        ];
        key_fields::<[u64; 3]>(&[Column::U8, Column::I64, Column::U64], &rows);
        let rows = rows.into_iter().map(|mut row| {
            row.push(u64::MAX as i128 - row[0]); row
        }).collect::<Vec<_>>();
        key_fields::<[u64; 4]>(&[Column::U8, Column::I64, Column::U64, Column::U64], &rows);
    }
}
