//! String columns use load-time sorted dictionary codes throughout query execution.
//! TPC-H Q11 German stock values above 0.0001 of the German total, unordered.
//! Per-part and global sums independently consume the same non-aggregate matches;
//! the final CQ joins their results and applies the original threshold exactly.
//! Supply costs and output values are scale-two integer coefficients.
use cq_load::Decimal;

use cq_load::StringCode;

pub const NAME: &str = "retail_h11";

pub const EXPORTS: &[(&str, &str)] = &[
    (
        "partsupp",
        "ps_partkey,ps_suppkey,ps_availqty,ps_supplycost",
    ),
    ("supplier", "s_suppkey,s_nationkey"),
    ("nation", "n_nationkey,n_name"),
];
pub const SQL: &str = r#"WITH matches AS (
    SELECT DISTINCT ps.ps_partkey, ps.ps_suppkey, ps.ps_availqty, ps.ps_supplycost
    FROM partsupp ps JOIN supplier s ON s.s_suppkey = ps.ps_suppkey
    JOIN nation n ON n.n_nationkey = s.s_nationkey WHERE n.n_name = 'GERMANY')
SELECT ps_partkey, CAST(SUM(ps_supplycost * ps_availqty) * 100 AS BIGINT)
FROM matches GROUP BY ps_partkey
HAVING SUM(ps_supplycost * ps_availqty) >
    (SELECT SUM(ps_supplycost * ps_availqty) * 0.0001 FROM matches)"#;

pub type Partsupp = (i64, i64, i64, Decimal);
pub type Supplier = (i64, i32);
pub type Nation = (i32, StringCode);
pub type Answer = (i64, i64);
pub struct Data {
    pub partsupp: Vec<Partsupp>,
    pub supplier: Vec<Supplier>,
    pub nation: Vec<Nation>,
    pub dictionaries: cq_load::Dictionaries,
}

// TPC-H 3.0.1 refinements at contract scope (SF <= 100), loaded by refined
// entry points; derivations in features/workloads/tpch/numeric_contract.txt.
cq_load::interned_relation_loaders! {
    relation Partsupp(
        ps_partkey: i64 where 1..=20_000_000, ps_suppkey: i64 where 1..=1_000_000,
        ps_availqty: i64 where 1..=9_999, ps_supplycost: Decimal where 100..=100_000
    ) where key(ps_partkey, ps_suppkey), degree(ps_partkey) <= 4, rows <= 80_000_000;
    relation Supplier(
        s_suppkey: i64 where 1..=1_000_000, s_nationkey: i32 where 0..=24
    ) where key(s_suppkey), rows <= 1_000_000;
    relation Nation(
        n_nationkey: i32 where 0..=24, n_name: StringCode
    ) where key(n_nationkey), rows <= 25;
}

pub fn load(root: &std::path::Path, config: &str) -> Result<Data, Box<dyn std::error::Error>> {
    assert!(CONFIGS.contains(&config), "unknown H11 configuration");
    let mut dictionaries = cq_load::Dictionaries::default();
    Ok(Data {
        partsupp: <relation_loader!(Partsupp)>::parquet_interned_refined::<relation_refinement!(Partsupp)>(
            root.join("partsupp.parquet"),
            cq_load::ParquetOptions::default(),
            &mut dictionaries,
        )?.into_inner(),
        supplier: <relation_loader!(Supplier)>::parquet_interned_refined::<relation_refinement!(Supplier)>(
            root.join("supplier.parquet"),
            cq_load::ParquetOptions::default(),
            &mut dictionaries,
        )?.into_inner(),
        nation: <relation_loader!(Nation)>::parquet_interned_refined::<relation_refinement!(Nation)>(
            root.join("nation.parquet"),
            cq_load::ParquetOptions::default(),
            &mut dictionaries,
        )?.into_inner(),
        dictionaries,
    })
}

crate::tpch_runtime::standalone_configs! { $;
    pub(super) fn run(data: &Data, config: &str) -> Vec<Answer> {
        assert!(CONFIGS.contains(&config), "unknown H11 configuration");
        let Partsupp = data.partsupp.as_slice();
        let Supplier = data.supplier.as_slice();
        let Nation = data.nation.as_slice();
        let Stock: Vec<(i64, i64, i64, i64)> = query! {
            plan(no_reduce, order(Nation, Supplier, Partsupp));
            struct Matches;
            relation Partsupp(
                ps_partkey: i64 where 1..=20_000_000, ps_suppkey: i64 where 1..=1_000_000,
                ps_availqty: i64 where 1..=9_999, ps_supplycost: Decimal where 100..=100_000
            ) where key(ps_partkey, ps_suppkey), degree(ps_partkey) <= 4, rows <= 80_000_000;
            relation Supplier(
                s_suppkey: i64 where 1..=1_000_000, s_nationkey: i32 where 0..=24
            ) where key(s_suppkey), rows <= 1_000_000;
            relation Nation(
                n_nationkey: i32 where 0..=24,
                n_name: StringCode in (data.dictionaries.domain("n_name"))
            ) where key(n_nationkey), rows <= 25;
            relation answer(part_key: i64, supplier_key: i64, quantity: i64, cost_units: i64);
            answer(*part_key, *supplier_key, *quantity, *cost_units) :-
                Partsupp(part_key, supplier_key, quantity, cost),
                Supplier(supplier_key, nation_key), Nation(nation_key, "GERMANY"),
                let cost_units: i64 = cost.scaled();
        }.collect();
        let Stock = Stock.as_slice();
        let PartValue: Vec<(i64, i64)> = query! {
            plan(no_reduce, order(Stock));
            struct PerPart;
            relation Stock(part_key: i64, supplier_key: i64, quantity: i64, cost_units: i64);
            relation answer(part_key: i64, value: i64);
            answer(part_key, sum(value)) :- Stock(part_key, supplier_key, quantity, cost_units),
                let value: i64 = *quantity * *cost_units;
        }.map(|(part, value)| (*part, value)).collect();
        let TotalValue: Vec<(i64,)> = query! {
            plan(no_reduce, order(Stock));
            struct Total;
            relation Stock(part_key: i64, supplier_key: i64, quantity: i64, cost_units: i64);
            relation answer(value: i64);
            answer(sum(value)) :- Stock(part_key, supplier_key, quantity, cost_units),
                let value: i64 = *quantity * *cost_units;
        }.collect();
        let PartValue = PartValue.as_slice();
        let TotalValue = TotalValue.as_slice();
        query! {
            plan(no_reduce, order(TotalValue, PartValue));
            struct Query;
            relation PartValue(part_key: i64, value: i64);
            relation TotalValue(value: i64);
            relation answer(part_key: i64, value: i64);
            answer(*part_key, *value) :- PartValue(part_key, value), TotalValue(total),
                if i128::from(*value) * 10_000 > i128::from(*total);
        }.collect()
    }
}

pub fn canonical(rows: &[Answer]) -> Vec<Vec<String>> {
    rows.iter().map(canonical_row).collect()
}

pub fn canonical_row((part, value): &Answer) -> Vec<String> {
    vec![part.to_string(), value.to_string()]
}
