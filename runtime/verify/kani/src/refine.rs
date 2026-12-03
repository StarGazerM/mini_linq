//! LD-Refine (doc/formal/proposals/value-types.md §6): the loader half of
//! `satisfies L Σ`. `Sigma::check` is what the refined entry points and
//! `Refined::establish` run on the canonical rows.
//!
//! - Range: for every value and every bound pair, a row is accepted exactly
//!   when `lo <= view(v) <= hi`, and a rejection reports the first violating
//!   row (row-major) with its value and bounds. One harness per range carrier
//!   (`i64`, `u64`, `Decimal`, `Date`) over the whole domain, one per row
//!   count up to 3 with two ranged columns.
//! - The `IntegerView` of `Decimal` and `Date` is order-preserving and
//!   injective on the whole type, so a range in the view is the range of
//!   the semantic order.
//! - `Date::from_days` accepts exactly `Date::MIN..=Date::MAX`, and the
//!   epoch-day encoding round-trips through `Date::from_encoded_days`
//!   (the decode constructor's precondition is met by every encoded Date).
//! - `Decimal::<S, P>::from_scaled` accepts exactly `|c| <= 10^P - 1`, and
//!   the coefficient encoding round-trips through `Decimal::from_encoded_scaled`.
//! - Rows, key and degree: with 0 or 1 rows, the check accepts exactly when
//!   the row count, the key multiplicity and the degree respect their bounds
//!   (bounds 0 through 3 and unbounded), and never takes the permutation path
//!   (`permuted_excess`, stubbed to fail). With 2 or more rows CBMC runs out
//!   of memory (8 GB) even on ordered rows, so runs of equal keys are covered
//!   by `io/cq-load/tests/refined.rs` only; this is the remaining unverified
//!   part of the loader's `satisfies L Σ` half.

use crate::lengths::per_length;
use cq_load::{ColumnRange, Date, Decimal, IntegerView, Projection, Sigma, Violation};

fn sigma<Row>(ranges: &[ColumnRange<Row>]) -> Sigma<'_, Row> {
    Sigma { columns: &["a", "b"], ranges, keys: &[], degrees: &[], rows: None }
}

/// One row, one ranged column, symbolic bounds and value.
fn single<T: IntegerView>(value: T) {
    let (lo, hi): (i128, i128) = (kani::any(), kani::any());
    let view = value.integer();
    let ranges = [ColumnRange::<(T,)> { column: 0, lo, hi, value: |row| row.0.integer() }];
    let check = sigma(&ranges).check(&[(value,)]);
    if lo <= view && view <= hi {
        assert!(check.is_ok());
    } else {
        assert_eq!(check, Err(Violation::Range { row: 0, column: 0, value: view, lo, hi }));
    }
}

#[kani::proof]
fn refine_range_i64() {
    single::<i64>(kani::any());
}

#[kani::proof]
fn refine_range_u64() {
    single::<u64>(kani::any());
}

#[kani::proof]
fn refine_range_decimal() {
    let decimal = Decimal::<2>::from_scaled(kani::any());
    kani::assume(decimal.is_ok());
    single(decimal.unwrap());
}

#[kani::proof]
fn refine_range_date() {
    let date = Date::from_days(kani::any());
    kani::assume(date.is_ok());
    single(date.unwrap());
}

/// `N` rows of two ranged `i64` columns: accepted exactly when every value is
/// in its range; otherwise the first violation in row-major order.
fn rows_law<const N: usize>() {
    let rows: [(i64, i64); N] = kani::any();
    let bounds: [(i128, i128); 2] = kani::any();
    let ranges = [
        ColumnRange::<(i64, i64)> { column: 0, lo: bounds[0].0, hi: bounds[0].1, value: |row| row.0.integer() },
        ColumnRange::<(i64, i64)> { column: 1, lo: bounds[1].0, hi: bounds[1].1, value: |row| row.1.integer() },
    ];
    let check = sigma(&ranges).check(&rows);
    let mut first = None;
    for (index, row) in rows.iter().enumerate() {
        for (column, value) in [(0, row.0), (1, row.1)] {
            let (lo, hi) = bounds[column];
            let value = i128::from(value);
            if first.is_none() && !(lo <= value && value <= hi) {
                first = Some(Violation::Range { row: index, column, value, lo, hi });
            }
        }
    }
    match first {
        None => assert!(check.is_ok()),
        Some(violation) => assert_eq!(check, Err(violation)),
    }
}

per_length!(rows_law {
    refine_ranges_len0 = 0 @ 3,
    refine_ranges_len1 = 1 @ 3,
    refine_ranges_len2 = 2 @ 3,
    refine_ranges_len3 = 3 @ 4,
});

#[kani::proof]
fn refine_view_order_decimal() {
    let (x, y) = (Decimal::<2>::from_scaled(kani::any()), Decimal::<2>::from_scaled(kani::any()));
    kani::assume(x.is_ok() && y.is_ok());
    let (x, y) = (x.unwrap(), y.unwrap());
    assert_eq!(x.cmp(&y), x.integer().cmp(&y.integer()));
}

#[kani::proof]
fn refine_view_order_date() {
    let (x, y) = (Date::from_days(kani::any()), Date::from_days(kani::any()));
    kani::assume(x.is_ok() && y.is_ok());
    let (x, y) = (x.unwrap(), y.unwrap());
    assert_eq!(x.cmp(&y), x.integer().cmp(&y.integer()));
}

#[kani::proof]
fn date_from_days_is_the_type_range() {
    let days: i32 = kani::any();
    let date = Date::from_days(days);
    let (min, max) = (Date::MIN.days_since_epoch(), Date::MAX.days_since_epoch());
    assert_eq!(date.is_ok(), min <= days && days <= max);
    if let Ok(date) = date {
        assert_eq!(date.days_since_epoch(), days);
        // Encode, then decode: the decode constructor's precondition holds
        // and the result is the same, in-range Date.
        let decoded = Date::from_encoded_days(date.days_since_epoch());
        assert_eq!(decoded, date);
        assert!(Date::MIN <= decoded && decoded <= Date::MAX);
    }
}

fn precision<const P: u32>() {
    let coefficient: i64 = kani::any();
    let limit = 10_i128.pow(P) - 1;
    let decimal = Decimal::<0, P>::from_scaled(coefficient);
    assert_eq!(decimal.is_ok(), i128::from(coefficient).abs() <= limit);
    if let Ok(decimal) = decimal {
        assert_eq!(decimal.scaled(), coefficient);
        // Encode, then decode: the decode constructor's precondition holds.
        assert_eq!(Decimal::<0, P>::from_encoded_scaled(decimal.scaled()), decimal);
        assert!(Decimal::<0, P>::MIN <= decimal && decimal <= Decimal::<0, P>::MAX);
    }
}

#[kani::proof]
fn decimal_precision_2() {
    precision::<2>();
}

#[kani::proof]
fn decimal_precision_9() {
    precision::<9>();
}

#[kani::proof]
fn decimal_precision_18() {
    precision::<18>();
}

/// `N` rows ordered by `(u8,)`, keyed and degree-bounded on column 0, with a
/// row bound: accepted exactly when no bound is exceeded.
fn bounds_law<const N: usize>() {
    let rows: [(u8,); N] = kani::any();
    for i in 1..N {
        kani::assume(rows[i - 1].0 <= rows[i].0);
    }
    let degree: u8 = kani::any();
    kani::assume(degree <= 3);
    let row_bound: Option<u8> = kani::any();
    let keyed: bool = kani::any();
    let projection = Projection::<(u8,)> { columns: &[0], compare: |l, r| l.0.cmp(&r.0) };
    let keys = [Projection { ..projection }];
    let degrees = [(Projection { ..projection }, u128::from(degree))];
    let sigma = Sigma {
        columns: &["k"],
        ranges: &[],
        keys: if keyed { &keys } else { &[] },
        degrees: &degrees,
        rows: row_bound.map(u128::from),
    };
    let most = rows
        .iter()
        .map(|row| rows.iter().filter(|other| other.0 == row.0).count())
        .max()
        .unwrap_or(0);
    let expected = row_bound.is_none_or(|bound| N <= usize::from(bound))
        && (!keyed || most <= 1)
        && most <= usize::from(degree);
    assert!(sigma.check(&rows).is_ok() == expected);
}

per_length!(#[kani::stub(cq_load::refine::permuted_excess, crate::stubs::unreachable_excess)] bounds_law {
    refine_bounds_len0 = 0 @ 3,
    refine_bounds_len1 = 1 @ 3,
});
