//! TPC-H-derived Q19 with a positive join, relational comparison predicates and exact SUM.
//! Part keys are unique in dbgen; retaining the lineitem primary key preserves
//! SQL multiplicity even when different lineitems have equal revenues.
//! Text columns use load-time sorted dictionary codes; query literals translate
//! through the declared column domains.

use cq_load::{Decimal, StringCode};
use std::{error::Error, path::Path};

pub const NAME: &str = "tpch_q19";
pub const SQL: &str = include_str!("../../../sql/tpch/q19.sql");
pub const EXPORTS: &[(&str, &str)] = &[
    (
        "lineitem",
        "l_partkey,l_orderkey,l_linenumber,l_quantity,l_extendedprice,l_discount,l_shipmode,l_shipinstruct",
    ),
    ("part", "p_partkey,p_brand,p_container,p_size"),
];
pub const CONFIGS: &[&str] = &[
    "default",
    "radix",
    "radix_retained",
    "built_hash",
    "built_radix",
    "par",
    "no-reduce",
    "generic-smallest",
    "transfer",
    "le",
    "le_runs",
];

// TPC-H 3.0.1 refinements at contract scope (SF <= 100), loaded by refined
// entry points; derivations in features/workloads/tpch/numeric_contract.txt.
::cq_load::interned_relation_loaders! {
    relation Lineitem(
        l_partkey: i64 where 1..=20_000_000, l_orderkey: i64 where 1..=600_000_000,
        l_linenumber: i64 where 1..=7, l_quantity: Decimal where 100..=5_000,
        l_extendedprice: Decimal where 90_001..=10_494_950, l_discount: Decimal where 0..=10,
        l_shipmode: StringCode, l_shipinstruct: StringCode
    ) where key(l_orderkey, l_linenumber), degree(l_orderkey) <= 7, rows <= 1_050_000_000;
    relation Part(
        p_partkey: i64 where 1..=20_000_000, p_brand: StringCode, p_container: StringCode,
        p_size: i32 where 1..=50
    ) where key(p_partkey), rows <= 20_000_000;
}

type LineitemRow = (
    i64,
    i64,
    i64,
    Decimal,
    Decimal,
    Decimal,
    StringCode,
    StringCode,
);
pub struct Data {
    lineitem: Vec<LineitemRow>,
    part: Vec<(i64, StringCode, StringCode, i32)>,
    dictionaries: cq_load::Dictionaries,
}

/// Coefficient at scale four; None is the SQL SUM result for empty input.
pub type Answer = Option<i128>;

pub fn load(root: &Path, _config: &str) -> Result<Data, Box<dyn Error>> {
    let mut dictionaries = cq_load::Dictionaries::default();
    Ok(Data {
        lineitem: LineitemLoader::parquet_interned_refined::<relation_refinement!(Lineitem)>(
            root.join("lineitem.parquet"),
            Default::default(),
            &mut dictionaries,
        )?.into_inner(),
        part: PartLoader::parquet_interned_refined::<relation_refinement!(Part)>(
            root.join("part.parquet"),
            Default::default(),
            &mut dictionaries,
        )?.into_inner(),
        dictionaries,
    })
}

macro_rules! query_body {
    () => {
        pub(super) fn execute(data: &Data) -> Vec<Answer> {
            let lineitem = data.lineitem.as_slice();
            let part = data.part.as_slice();
            let q1_low = Decimal::from_scaled(100).unwrap();
            let q1_high = Decimal::from_scaled(1100).unwrap();
            let q2_low = Decimal::from_scaled(1000).unwrap();
            let q2_high = Decimal::from_scaled(2000).unwrap();
            let q3_low = Decimal::from_scaled(2000).unwrap();
            let q3_high = Decimal::from_scaled(3000).unwrap();
            let aggregates = query! {
                positional(part,lineitem); aggregate! {
                by (group); revenue = sum(amount);
                struct Query19;
                relation lineitem(
                    partkey: i64 where 1..=20_000_000, orderkey: i64 where 1..=600_000_000,
                    linenumber: i64 where 1..=7, quantity: Decimal where 100..=5_000,
                    price: Decimal where 90_001..=10_494_950, discount: Decimal where 0..=10,
                    shipmode: StringCode in (data.dictionaries.domain("l_shipmode")),
                    shipinstruct: StringCode in (data.dictionaries.domain("l_shipinstruct"))
                ) where key(orderkey, linenumber), degree(orderkey) <= 7, rows <= 1_050_000_000;
                relation part(
                    partkey: i64 where 1..=20_000_000,
                    brand: StringCode in (data.dictionaries.domain("p_brand")),
                    container: StringCode in (data.dictionaries.domain("p_container")),
                    size: i32 where 1..=50
                ) where key(partkey), rows <= 20_000_000;
                rows(group, orderkey, linenumber, amount) :-
                    lineitem(partkey, orderkey, linenumber, quantity, price, discount, shipmode, shipinstruct),
                    part(partkey, brand, container, size),
                    where shipmode == "AIR" || shipmode == "AIR REG",
                    where shipinstruct == "DELIVER IN PERSON",
                    where (brand == "Brand#12"
                        && (container == "SM CASE" || container == "SM BOX" || container == "SM PACK" || container == "SM PKG")
                        && quantity >= q1_low && quantity <= q1_high && size >= 1 && size <= 5)
                    || (brand == "Brand#23"
                        && (container == "MED BAG" || container == "MED BOX" || container == "MED PKG" || container == "MED PACK")
                        && quantity >= q2_low && quantity <= q2_high && size >= 1 && size <= 10)
                    || (brand == "Brand#34"
                        && (container == "LG CASE" || container == "LG BOX" || container == "LG PACK" || container == "LG PKG")
                        && quantity >= q3_low && quantity <= q3_high && size >= 1 && size <= 15),
                    let group: i32 = 0,
                    let amount: i128 = i128::from(price.scaled()) * (100 - i128::from(discount.scaled()));
            }};
            vec![aggregates
                .iter()
                .flat_map(|(_, values)| values.iter())
                .map(|(amount,)| *amount)
                .next()]
        }
    };
}

crate::tpch_runtime::configuration!(default, $, {}, {
    query_body!();
});
crate::tpch_runtime::configuration!(generic_smallest, $,
    { plan = ::cq_planners::order(written, fine); physical = [::cq_rewrites::canon_prefixes, ::cq_rewrites::smallest_intersections]; }, {
    query_body!();
});
crate::tpch_runtime::configuration!(transfer, $, { plan = ::cq_planners::order(transfer); }, {
    query_body!();
});
crate::tpch_runtime::configuration!(le, $, { plan = ::cq_planners::order(le); }, {
    query_body!();
});
crate::tpch_runtime::configuration!(le_runs, $, {
    plan = ::cq_planners::order(le);
}, [::cq_rewrites::sorted_runs, ::cq_rewrites::retain_lookups], {
    query_body!();
});

pub fn run(data: &Data, config: &str) -> Vec<Answer> {
    match config {
        "default" => default::execute(data),
        "radix" => radix::execute(data),
        "radix_retained" => radix_retained::execute(data),
        "built_hash" => built_hash::execute(data),
        "built_radix" => built_radix::execute(data),
        "par" => par::execute(data),
        "no-reduce" => no_reduce::execute(data),
        "generic-smallest" => generic_smallest::execute(data),
        "transfer" => transfer::execute(data),
        "le" => le::execute(data),
        "le_runs" => le_runs::execute(data),
        _ => panic!("unknown Q19 configuration: {config}"),
    }
}

pub fn canonical_row(value: &Answer) -> Vec<String> {
    vec![value.map_or_else(
        || "\\N".into(),
        |value| {
            let sign = if value < 0 { "-" } else { "" };
            let magnitude = value.unsigned_abs();
            format!("{sign}{}.{:04}", magnitude / 10_000, magnitude % 10_000)
        },
    )]
}

pub fn canonical(rows: &[Answer]) -> Vec<Vec<String>> {
    rows.iter().map(canonical_row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_boundaries_and_equal_valued_lines_preserve_sql_sum() {
        use cq_storage::domain::exact;
        let decimal = |value| Decimal::from_scaled(value).unwrap();
        let mut dictionaries = cq_load::Dictionaries::default();
        dictionaries.insert("p_brand", ["Brand#12", "Brand#23", "Brand#34"]);
        dictionaries.insert("p_container", ["SM CASE", "MED BAG", "LG PKG"]);
        dictionaries.insert("l_shipmode", ["AIR", "AIR REG", "SHIP"]);
        dictionaries.insert("l_shipinstruct", ["DELIVER IN PERSON", "NONE"]);
        let row = |key, number, quantity, mode: &str, instruction: &str| {
            (
                key,
                1,
                number,
                decimal(quantity),
                decimal(10_000),
                decimal(5),
                exact(dictionaries.domain("l_shipmode"), mode),
                exact(dictionaries.domain("l_shipinstruct"), instruction),
            )
        };
        let data = Data {
            part: vec![
                (
                    1,
                    exact(dictionaries.domain("p_brand"), "Brand#12"),
                    exact(dictionaries.domain("p_container"), "SM CASE"),
                    5,
                ),
                (
                    2,
                    exact(dictionaries.domain("p_brand"), "Brand#23"),
                    exact(dictionaries.domain("p_container"), "MED BAG"),
                    10,
                ),
                (
                    3,
                    exact(dictionaries.domain("p_brand"), "Brand#34"),
                    exact(dictionaries.domain("p_container"), "LG PKG"),
                    15,
                ),
                (
                    4,
                    exact(dictionaries.domain("p_brand"), "Brand#12"),
                    exact(dictionaries.domain("p_container"), "SM CASE"),
                    6,
                ),
            ],
            lineitem: vec![
                row(1, 1, 100, "AIR", "DELIVER IN PERSON"),
                row(1, 2, 1100, "AIR REG", "DELIVER IN PERSON"),
                row(2, 3, 1000, "AIR", "DELIVER IN PERSON"),
                row(2, 4, 2000, "AIR", "DELIVER IN PERSON"),
                row(3, 5, 2000, "AIR", "DELIVER IN PERSON"),
                row(3, 6, 3000, "AIR", "DELIVER IN PERSON"),
                row(1, 7, 99, "AIR", "DELIVER IN PERSON"),
                row(1, 8, 1101, "AIR", "DELIVER IN PERSON"),
                row(2, 9, 1000, "SHIP", "DELIVER IN PERSON"),
                row(3, 10, 2000, "AIR", "NONE"),
                row(4, 11, 100, "AIR", "DELIVER IN PERSON"),
                row(5, 12, 100, "AIR", "DELIVER IN PERSON"),
            ],
            dictionaries,
        };
        for config in CONFIGS {
            assert_eq!(run(&data, config), [Some(5_700_000)]);
            assert_eq!(canonical(&run(&data, config)), [vec!["570.0000"]]);
            assert_eq!(
                run(
                    &Data {
                        lineitem: vec![],
                        part: vec![],
                        dictionaries: cq_load::Dictionaries::default(),
                    },
                    config
                ),
                [None]
            );
        }
    }
}
