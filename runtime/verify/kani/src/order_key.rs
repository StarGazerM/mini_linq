//! IX-OrderKey (ir_structures.tex "One ordered key law"):
//! `cmp(x, y) = cmp(ord(x), ord(y))` for every pair of keys, which also makes
//! `ord` injective. Each harness covers the whole domain of its key type.

use cq_storage::{BorrowedI64TupleCodec, I64Codec, KeyCodec, NoDense, OrderKey};

fn law<K: OrderKey + kani::Arbitrary>() {
    let x: K = kani::any();
    let y: K = kani::any();
    assert_eq!(x.cmp(&y), x.ordinal().cmp(&y.ordinal()));
}

macro_rules! order_key_harness {
    ($($name:ident: $t:ty),* $(,)?) => {$(
        #[kani::proof]
        fn $name() {
            law::<$t>();
        }
    )*};
}

order_key_harness!(
    order_key_i64: i64,
    order_key_i32: i32,
    order_key_i16: i16,
    order_key_i8: i8,
    order_key_isize: isize,
    order_key_u128: u128,
    order_key_u64: u64,
    order_key_u32: u32,
    order_key_u16: u16,
    order_key_u8: u8,
    order_key_usize: usize,
    order_key_char: char,
    order_key_bool: bool,
    order_key_tuple1_i64: (i64,),
);

#[kani::proof]
fn order_key_ref_i64() {
    let x: i64 = kani::any();
    let y: i64 = kani::any();
    assert_eq!((&x).cmp(&&y), (&x).ordinal().cmp(&(&y).ordinal()));
}

/// The dictionary code of io/cq-load (`StringCode`) is a `u32` newtype.
#[kani::proof]
fn order_key_string_code() {
    let x = cq_load::StringCode(kani::any());
    let y = cq_load::StringCode(kani::any());
    assert_eq!(x.cmp(&y), x.ordinal().cmp(&y.ordinal()));
}

/// The enabled `KeyCodec` policies widen the one canonical ordinal; `NoDense`
/// is disabled (never total, never an ordinal).
#[kani::proof]
fn key_codec_policies() {
    let x: i64 = kani::any();
    let y: i64 = kani::any();
    let a = KeyCodec::<i64>::ordinal(I64Codec, &x).unwrap();
    let b = KeyCodec::<i64>::ordinal(I64Codec, &y).unwrap();
    assert_eq!(x.cmp(&y), a.cmp(&b));
    assert!(KeyCodec::<i64>::total(I64Codec));
    let a = KeyCodec::<(&i64,)>::ordinal(BorrowedI64TupleCodec, &(&x,)).unwrap();
    assert_eq!(a, u128::from(x.ordinal()));
    assert!(KeyCodec::<(&i64,)>::total(BorrowedI64TupleCodec));
    assert!(KeyCodec::<i64>::ordinal(NoDense, &x).is_none());
    assert!(!KeyCodec::<i64>::total(NoDense));
}
