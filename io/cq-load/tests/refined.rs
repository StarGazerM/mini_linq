//! LD-Refine: refined entry points establish ranges, keys, degrees and row
//! bounds on the canonical set, and report each violation as a typed error.

use cq_load::{
    Batch, ColumnRange, CsvOptions, Date, Decimal, IntegerView, Loader, Projection, Refined,
    Refinement, Relation, Result, Sigma, Violation,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct FileFixture(PathBuf);

impl FileFixture {
    fn csv(text: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "cq-load-refined-{}-{}.csv",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, text).unwrap();
        Self(path)
    }
}

impl Drop for FileFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

type Row = (i64, i64, Date, Decimal);

/// `Lineitem(order, line, ship, quantity)`.
struct Lineitem;
impl Relation for Lineitem {
    type Row = Row;
    const COLUMNS: &'static [&'static str] = &["order", "line", "ship", "quantity"];
    // DECODE P: the Lineitem fixture reconstructs rows solely for refinement diagnostics.
    fn decode(batch: &Batch<'_>) -> Result<Vec<Row>> {
        let orders = batch.column::<i64>(0)?;
        let lines = batch.column::<i64>(1)?;
        let ships = batch.column::<Date>(2)?;
        let quantities = batch.column::<Decimal>(3)?;
        Ok(orders
            .into_iter()
            .zip(lines)
            .zip(ships)
            .zip(quantities)
            .map(|(((order, line), ship), quantity)| (order, line, ship, quantity))
            .collect())
    }
}

/// `line where 1..=7, ship where 1992-01-02..=1998-12-01,
/// quantity where 100..=5000; key(order, line), degree(order) <= 3, rows <= 6`.
struct Contract;
impl Refinement for Contract {
    type Row = Row;
    const SIGMA: Sigma<'static, Row> = Sigma {
        columns: Lineitem::COLUMNS,
        ranges: &[
            ColumnRange { column: 1, lo: 1, hi: 7, value: |row| IntegerView::integer(&row.1) },
            ColumnRange { column: 2, lo: 8036, hi: 10561, value: |row| IntegerView::integer(&row.2) },
            ColumnRange { column: 3, lo: 100, hi: 5000, value: |row| IntegerView::integer(&row.3) },
        ],
        keys: &[Projection { columns: &[0, 1], compare: |l, r| (&l.0, &l.1).cmp(&(&r.0, &r.1)) }],
        degrees: &[(Projection { columns: &[0], compare: |l, r| l.0.cmp(&r.0) }, 3)],
        rows: Some(6),
    };
}

/// `key(line)`: a key that is not a leading prefix of the row order.
struct LineKey;
impl Refinement for LineKey {
    type Row = Row;
    const SIGMA: Sigma<'static, Row> = Sigma {
        columns: Lineitem::COLUMNS,
        ranges: &[],
        keys: &[Projection { columns: &[1], compare: |l, r| l.1.cmp(&r.1) }],
        degrees: &[],
        rows: None,
    };
}

fn load(text: &str) -> Result<Refined<Vec<Row>, Contract>> {
    let file = FileFixture::csv(text);
    Loader::<Lineitem>::csv_refined::<Contract>(&file.0, CsvOptions::default())
}

fn row(order: i64, line: i64, ship: &str, quantity: &str) -> Row {
    // DECODE P: expected-row oracle values are parsed only for comparison.
    (order, line, ship.parse().unwrap(), quantity.parse().unwrap())
}

#[test]
fn conforming_input_is_canonical_and_refined() {
    let rows = load(
        "2,1,1995-06-01,17.00\n1,2,1992-01-02,50.00\n1,1,1998-12-01,1.00\n1,2,1992-01-02,50.00\n",
    )
    .unwrap();
    assert_eq!(
        *rows,
        [
            row(1, 1, "1998-12-01", "1.00"),
            row(1, 2, "1992-01-02", "50.00"),
            row(2, 1, "1995-06-01", "17.00"),
        ]
    );
    assert_eq!(rows.into_inner().len(), 3);
}

#[test]
fn each_refinement_violation_is_a_typed_load_error() {
    let cases: [(&str, Violation, &str); 6] = [
        (
            "1,8,1995-06-01,1.00\n",
            Violation::Range { row: 0, column: 1, value: 8, lo: 1, hi: 7 },
            "line",
        ),
        (
            "1,1,1992-01-01,1.00\n",
            Violation::Range { row: 0, column: 2, value: 8035, lo: 8036, hi: 10561 },
            "ship",
        ),
        (
            "1,1,1995-06-01,1.00\n1,2,1995-06-01,0.99\n",
            Violation::Range { row: 1, column: 3, value: 99, lo: 100, hi: 5000 },
            "quantity",
        ),
        (
            "1,1,1995-06-01,1.00\n1,1,1995-06-01,2.00\n",
            Violation::Key { row: 0, columns: vec![0, 1] },
            "order, line",
        ),
        (
            "2,1,1995-06-01,1.00\n2,2,1995-06-01,1.00\n2,3,1995-06-01,1.00\n2,4,1995-06-01,1.00\n",
            Violation::Degree { row: 0, columns: vec![0], bound: 3 },
            "order",
        ),
        (
            "1,1,1995-06-01,1.00\n2,1,1995-06-01,1.00\n3,1,1995-06-01,1.00\n\
             4,1,1995-06-01,1.00\n5,1,1995-06-01,1.00\n6,1,1995-06-01,1.00\n7,1,1995-06-01,1.00\n",
            Violation::Rows { rows: 7, bound: 6 },
            "<relation>",
        ),
    ];
    for (text, violation, column) in cases {
        let error = load(text).unwrap_err();
        assert_eq!(error.refinement.as_deref(), Some(&violation), "{text}");
        assert_eq!(error.column, column);
        assert_eq!(error.line, 0);
    }
}

#[test]
fn duplicates_are_removed_before_keys_are_counted() {
    // One row twice is one row of the set: the key holds.
    assert!(load("1,1,1995-06-01,1.00\n1,1,1995-06-01,1.00\n").is_ok());
}

#[test]
fn keys_off_the_row_order_are_checked_through_a_permutation() {
    let unique = vec![row(1, 2, "1995-06-01", "1.00"), row(2, 1, "1995-06-01", "1.00")];
    assert_eq!(Refined::<_, LineKey>::establish(unique.clone()).unwrap().len(), 2);
    let mut shared = unique;
    shared.push(row(3, 2, "1995-06-01", "1.00"));
    // Canonical order: (1,2) (2,1) (3,2). The rows sharing line 2 are 0 and 2.
    assert_eq!(
        Refined::<_, LineKey>::establish(shared).unwrap_err(),
        Violation::Key { row: 0, columns: vec![1] }
    );
}

#[test]
fn degree_zero_admits_only_the_empty_relation() {
    struct Empty;
    impl Refinement for Empty {
        type Row = (i64,);
        const SIGMA: Sigma<'static, (i64,)> = Sigma {
            columns: &["x"],
            ranges: &[],
            keys: &[],
            degrees: &[(Projection { columns: &[0], compare: |l, r| l.0.cmp(&r.0) }, 0)],
            rows: None,
        };
    }
    assert!(Refined::<_, Empty>::establish(Vec::new()).is_ok());
    assert_eq!(
        Refined::<_, Empty>::establish(vec![(5,)]).unwrap_err(),
        Violation::Degree { row: 0, columns: vec![0], bound: 0 }
    );
}

#[test]
fn integer_views_are_the_range_representations() {
    assert_eq!(IntegerView::integer(&u64::MAX), i128::from(u64::MAX));
    assert_eq!(IntegerView::integer(&i64::MIN), i128::from(i64::MIN));
    // DECODE P: the view diagnostic parses literals only for their integer representation.
    assert_eq!(IntegerView::integer(&"1.25".parse::<Decimal>().unwrap()), 125);
    assert_eq!(IntegerView::integer(&Date::MIN), -719_528);
}
