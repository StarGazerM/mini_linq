//! Refined input relations: rule LD-Refine
//! (`doc/formal/proposals/value-types.md` §6), the generalization of
//! LD-RelationSet.
//!
//! A refined declaration states a schema `Σ`: integer ranges on columns,
//! keys, degree bounds and a row bound. Its marker type implements
//! [`Refinement`]. The loader canonicalizes the rows (LD-RelationSet), then
//! checks every refinement once, and returns [`Refined`]. A violation is a
//! typed load error ([`Violation`], carried by [`crate::Error::refinement`]);
//! the loader never clamps, truncates, drops rows or panics.
//!
//! The only constructors of a [`Refined`] value are the refined loader entry
//! points and [`Refined::establish`], so rustc enforces that refined inputs
//! went through LD-Refine ("parse, don't validate"), as [`crate::PrefixOrdered`]
//! does for prefix order. The value view mirrors `cq_syntax::refine`'s
//! `RelationSigma`: ranges are closed intervals in the column's
//! [`IntegerView`], column sets are 0-based declaration positions, and
//! `key(K)` means the same bound as `degree(K) <= 1`.

use std::cmp::Ordering;
use std::marker::PhantomData;

/// The integer representation that a range refinement bounds: the value of
/// an integer type, the coefficient of a `Decimal`, the epoch-day count of a
/// `Date`. It is order-preserving, so `lo..=hi` in this view is the range of
/// the column's semantic order. Types without one (strings, codes, floats)
/// cannot carry a range: the projection does not type-check.
pub trait IntegerView {
    fn integer(&self) -> i128;
}

macro_rules! integer_view {
    ($($ty:ty),* $(,)?) => {$(
        impl IntegerView for $ty {
            #[inline]
            fn integer(&self) -> i128 {
                i128::from(*self)
            }
        }
    )*};
}

integer_view!(i8, i16, i32, i64, u8, u16, u32, u64);

/// `lo <= value(row) <= hi` for column `column` of every row.
pub struct ColumnRange<Row> {
    pub column: usize,
    pub lo: i128,
    pub hi: i128,
    /// The column's [`IntegerView`], e.g. `|row| IntegerView::integer(&row.3)`.
    pub value: fn(&Row) -> i128,
}

/// A set of columns `K` and the order of rows by their `K`-projection,
/// e.g. `|l, r| (&l.0, &l.2).cmp(&(&r.0, &r.2))`. Equal under `compare`
/// means equal on every column of `K`.
pub struct Projection<'a, Row> {
    pub columns: &'a [usize],
    pub compare: fn(&Row, &Row) -> Ordering,
}

/// The refinement `Σ` of one relation declaration. A declaration's `Σ` is a
/// constant (`Sigma<'static, Row>`, [`Refinement::SIGMA`]).
pub struct Sigma<'a, Row> {
    /// Declaration column names, for error reports.
    pub columns: &'a [&'a str],
    pub ranges: &'a [ColumnRange<Row>],
    /// `key(K)`: at most one row per `K`-value.
    pub keys: &'a [Projection<'a, Row>],
    /// `degree(K) <= d`: at most `d` rows per `K`-value.
    pub degrees: &'a [(Projection<'a, Row>, u128)],
    /// `rows <= n`.
    pub rows: Option<u128>,
}

/// A refined declaration's marker type; generated code names it in
/// `Refined<Vec<Row>, Σ>`.
pub trait Refinement {
    type Row: 'static;
    const SIGMA: Sigma<'static, Self::Row>;
}

/// The first refinement a relation violates. `row` is a position in the
/// canonical (sorted, deduplicated) row set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Violation {
    /// `value` of column `column` at `row` lies outside `lo..=hi`.
    Range { row: usize, column: usize, value: i128, lo: i128, hi: i128 },
    /// More than one row shares the key value of `row`.
    Key { row: usize, columns: Vec<usize> },
    /// More than `bound` rows share the `columns` value of `row`.
    Degree { row: usize, columns: Vec<usize>, bound: u128 },
    /// The relation has `rows` rows, more than `bound`.
    Rows { rows: usize, bound: u128 },
}

impl<Row> Sigma<'_, Row> {
    /// Check every refinement of `Σ` on `rows`. Keys and degrees count rows
    /// as given, so `rows` should be the canonical set.
    pub fn check(&self, rows: &[Row]) -> Result<(), Violation> {
        if let Some(bound) = self.rows {
            if rows.len() as u128 > bound {
                return Err(Violation::Rows { rows: rows.len(), bound });
            }
        }
        if !self.ranges.is_empty() {
            for (row, values) in rows.iter().enumerate() {
                for range in self.ranges {
                    let value = (range.value)(values);
                    if value < range.lo || value > range.hi {
                        return Err(Violation::Range {
                            row,
                            column: range.column,
                            value,
                            lo: range.lo,
                            hi: range.hi,
                        });
                    }
                }
            }
        }
        for key in self.keys {
            if let Some(row) = first_excess(rows, key, 1) {
                return Err(Violation::Key { row, columns: key.columns.to_vec() });
            }
        }
        for (projection, bound) in self.degrees {
            if let Some(row) = first_excess(rows, projection, *bound) {
                return Err(Violation::Degree {
                    row,
                    columns: projection.columns.to_vec(),
                    bound: *bound,
                });
            }
        }
        Ok(())
    }
}

/// A run of more than `bound` rows that agree on `projection`, if any,
/// reported by its smallest row position; the first such run in projection
/// order. Rows already ordered by the projection (a leading key prefix of a
/// canonical set) are scanned in place; otherwise a position permutation is
/// sorted by the projection, ties by position.
fn first_excess<Row>(rows: &[Row], projection: &Projection<'_, Row>, bound: u128) -> Option<usize> {
    let compare = projection.compare;
    if rows.is_sorted_by(|left, right| compare(left, right) != Ordering::Greater) {
        run_excess(rows.len(), bound, |i| &rows[i], compare)
    } else {
        permuted_excess(rows, compare, bound)
    }
}

/// [`first_excess`] for rows not ordered by the projection.
fn permuted_excess<Row>(
    rows: &[Row],
    compare: fn(&Row, &Row) -> Ordering,
    bound: u128,
) -> Option<usize> {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_unstable_by(|&left, &right| {
        compare(&rows[left], &rows[right]).then(left.cmp(&right))
    });
    run_excess(order.len(), bound, |i| &rows[order[i]], compare).map(|start| order[start])
}

/// The start of the first run of more than `bound` equal items in a sequence
/// ordered by `compare`.
fn run_excess<'a, Row: 'a>(
    len: usize,
    bound: u128,
    at: impl Fn(usize) -> &'a Row,
    compare: fn(&Row, &Row) -> Ordering,
) -> Option<usize> {
    let mut start = 0;
    for i in 0..len {
        if i > 0 && compare(at(i - 1), at(i)) != Ordering::Equal {
            start = i;
        }
        if (i - start) as u128 >= bound {
            return Some(start);
        }
    }
    None
}

impl Violation {
    /// The `(column, value, message)` fields of a load error.
    pub(crate) fn describe(&self, names: &[&str]) -> (String, String, String) {
        let name = |column: usize| names.get(column).copied().unwrap_or("<column>");
        let set = |columns: &[usize]| columns.iter().map(|&c| name(c)).collect::<Vec<_>>().join(", ");
        match self {
            Self::Range { row, column, value, lo, hi } => (
                name(*column).to_owned(),
                value.to_string(),
                format!("value outside the refinement {lo}..={hi} (canonical row {row})"),
            ),
            Self::Key { row, columns } => (
                set(columns),
                format!("<row {row}>"),
                format!("rows share a value of key({})", set(columns)),
            ),
            Self::Degree { row, columns, bound } => (
                set(columns),
                format!("<row {row}>"),
                format!("more rows share a value than degree({}) <= {bound}", set(columns)),
            ),
            Self::Rows { rows, bound } => (
                "<relation>".to_owned(),
                rows.to_string(),
                format!("more rows than rows <= {bound}"),
            ),
        }
    }
}

/// Input `T` that inhabits the refinement `S` (`T ⊨ Σ`). Obtainable only from
/// a refined loader entry point or [`Refined::establish`]; read-only.
pub struct Refined<T, S> {
    value: T,
    refinement: PhantomData<fn() -> S>,
}

impl<T, S> Refined<T, S> {
    pub fn get(&self) -> &T {
        &self.value
    }

    /// Give up the refinement and keep the value.
    pub fn into_inner(self) -> T {
        self.value
    }
}

impl<T, S> std::ops::Deref for Refined<T, S> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: Clone, S> Clone for Refined<T, S> {
    fn clone(&self) -> Self {
        Self { value: self.value.clone(), refinement: PhantomData }
    }
}

impl<T: std::fmt::Debug, S> std::fmt::Debug for Refined<T, S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Refined").field(&self.value).finish()
    }
}

impl<S: Refinement> Refined<Vec<S::Row>, S>
where
    S::Row: Ord,
{
    /// LD-Refine over in-memory rows: canonicalize them (LD-RelationSet),
    /// then check `Σ`.
    pub fn establish(mut rows: Vec<S::Row>) -> Result<Self, Violation> {
        crate::canonicalize(&mut rows);
        Self::from_canonical(rows)
    }

    /// Check `Σ` on rows a loader has already canonicalized.
    pub(crate) fn from_canonical(rows: Vec<S::Row>) -> Result<Self, Violation> {
        S::SIGMA.check(&rows)?;
        Ok(Self { value: rows, refinement: PhantomData })
    }
}
