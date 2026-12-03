//! TPC-H Q20 Canadian suppliers with excess stock of forest-prefixed parts.
//! A single keyed shipment sum feeds a non-aggregate join and the original
//! availability predicate. Missing shipment groups do not qualify (SQL NULL).
//! Quantities are scale-two coefficients; final ordering is omitted.
//! Forest-name predicates are prepared at load; result strings publish last.
use cq_load::{Date, Decimal, Load, StringCode};

pub const NAME: &str = "retail_h20";

pub const EXPORTS: &[(&str, &str)] = &[
    ("part", "p_partkey,p_name"),
    ("partsupp", "ps_partkey,ps_suppkey,ps_availqty"),
    (
        "lineitem",
        "l_orderkey,l_linenumber,l_partkey,l_suppkey,l_quantity,l_shipdate",
    ),
    ("supplier", "s_suppkey,s_nationkey,s_name,s_address"),
    ("nation", "n_nationkey,n_name"),
];
pub const SQL: &str = r#"SELECT DISTINCT s.s_name, s.s_address
FROM supplier s JOIN nation n ON n.n_nationkey = s.s_nationkey
WHERE n.n_name = 'CANADA' AND s.s_suppkey IN (
    SELECT ps.ps_suppkey FROM partsupp ps
    WHERE ps.ps_partkey IN (SELECT p.p_partkey FROM part p WHERE p.p_name LIKE 'forest%')
    AND ps.ps_availqty > 0.5 * (
        SELECT SUM(l.l_quantity) FROM (
            SELECT DISTINCT l_orderkey, l_linenumber, l_partkey, l_suppkey, l_quantity, l_shipdate
            FROM lineitem WHERE l_shipdate >= DATE '1994-01-01'
                AND l_shipdate < DATE '1995-01-01') l
        WHERE l.l_partkey = ps.ps_partkey AND l.l_suppkey = ps.ps_suppkey))"#;

pub type Part = (i64, StringCode);
pub type Partsupp = (i64, i64, i64);
pub type Lineitem = (i64, i64, i64, i64, Decimal, Date);
pub type Supplier = (i64, i32, StringCode, StringCode);
pub type Nation = (i32, StringCode);
pub type Answer = (String, String);
pub struct Data {
    pub part: Vec<Part>,
    pub partsupp: Vec<Partsupp>,
    pub lineitem: Vec<Lineitem>,
    pub supplier: Vec<Supplier>,
    pub nation: Vec<Nation>,
    pub forest_names: Vec<(StringCode,)>,
    pub dictionaries: cq_load::Dictionaries,
}

// TPC-H 3.0.1 refinements at contract scope (SF <= 100), loaded by refined
// entry points; derivations in features/workloads/tpch/numeric_contract.txt.
cq_load::interned_relation_loaders! {
    relation Part(
        p_partkey: i64 where 1..=20_000_000, p_name: StringCode
    ) where key(p_partkey), rows <= 20_000_000;
    relation Partsupp(
        ps_partkey: i64 where 1..=20_000_000, ps_suppkey: i64 where 1..=1_000_000,
        ps_availqty: i64 where 1..=9_999
    ) where key(ps_partkey, ps_suppkey), degree(ps_partkey) <= 4, rows <= 80_000_000;
    relation Lineitem(
        l_orderkey: i64 where 1..=600_000_000, l_linenumber: i64 where 1..=7,
        l_partkey: i64 where 1..=20_000_000, l_suppkey: i64 where 1..=1_000_000,
        l_quantity: Decimal where 100..=5_000, l_shipdate: Date where 8_036..=10_561
    ) where key(l_orderkey, l_linenumber), degree(l_orderkey) <= 7, rows <= 1_050_000_000;
    relation Supplier(
        s_suppkey: i64 where 1..=1_000_000, s_nationkey: i32 where 0..=24, s_name: StringCode,
        s_address: StringCode
    ) where key(s_suppkey), rows <= 1_000_000;
    relation Nation(
        n_nationkey: i32 where 0..=24, n_name: StringCode
    ) where key(n_nationkey), rows <= 25;
}

pub fn load(root: &std::path::Path, config: &str) -> Result<Data, Box<dyn std::error::Error>> {
    assert!(CONFIGS.contains(&config), "unknown H20 configuration");
    let mut dictionaries = cq_load::Dictionaries::default();
    Ok(Data {
        part: <relation_loader!(Part)>::parquet_interned_refined::<relation_refinement!(Part)>(
            root.join("part.parquet"),
            cq_load::ParquetOptions::default(),
            &mut dictionaries,
        )?.into_inner(),
        partsupp: <relation_loader!(Partsupp)>::parquet_interned_refined::<relation_refinement!(Partsupp)>(
            root.join("partsupp.parquet"),
            cq_load::ParquetOptions::default(),
            &mut dictionaries,
        )?.into_inner(),
        lineitem: <relation_loader!(Lineitem)>::parquet_interned_refined::<relation_refinement!(Lineitem)>(
            root.join("lineitem.parquet"),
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
        forest_names: cq_load::dictionary_where(&dictionaries, "p_name", |value: &str| {
            value.starts_with("forest")
        }),
        dictionaries,
    })
}

crate::tpch_runtime::standalone_configs! { $;
    pub(super) fn run(data: &Data, config: &str) -> Vec<Answer> {
        assert!(CONFIGS.contains(&config), "unknown H20 configuration");
        let Part = data.part.as_slice();
        let Partsupp = data.partsupp.as_slice();
        let Lineitem = data.lineitem.as_slice();
        let Supplier = data.supplier.as_slice();
        let Nation = data.nation.as_slice();
        let ForestNames = data.forest_names.as_slice();
        let start = Date::load("1994-01-01").expect("authored ISO date");
        let end = Date::load("1995-01-01").expect("authored ISO date");
        let Shipped: Vec<(i64, i64, i64)> = query! {
            plan(no_reduce, order(Lineitem));
            struct Shipments;
            relation Lineitem(
                l_orderkey: i64 where 1..=600_000_000, l_linenumber: i64 where 1..=7,
                l_partkey: i64 where 1..=20_000_000, l_suppkey: i64 where 1..=1_000_000,
                l_quantity: Decimal where 100..=5_000, l_shipdate: Date where 8_036..=10_561
            ) where key(l_orderkey, l_linenumber), degree(l_orderkey) <= 7, rows <= 1_050_000_000;
            relation answer(part_key: i64, supplier_key: i64, quantity_units: i64);
            answer(part_key, supplier_key, sum(quantity_units)) :-
                Lineitem(order_key, line_number, part_key, supplier_key, quantity, shipdate),
                where shipdate >= start && shipdate < end,
                let quantity_units: i64 = quantity.scaled();
        }.map(|(part, supplier, quantity)| (*part, *supplier, quantity)).collect();
        let Shipped = Shipped.as_slice();
        query! {
            plan(no_reduce, order(Part, ForestNames, Partsupp, Shipped, Supplier, Nation));
            struct Query;
            relation Part(
                p_partkey: i64 where 1..=20_000_000, p_name: StringCode
            ) where key(p_partkey), rows <= 20_000_000;
            relation ForestNames(name: StringCode);
            relation Partsupp(
                ps_partkey: i64 where 1..=20_000_000, ps_suppkey: i64 where 1..=1_000_000,
                ps_availqty: i64 where 1..=9_999
            ) where key(ps_partkey, ps_suppkey), degree(ps_partkey) <= 4, rows <= 80_000_000;
            relation Shipped(part_key: i64, supplier_key: i64, quantity_units: i64);
            relation Supplier(
                s_suppkey: i64 where 1..=1_000_000, s_nationkey: i32 where 0..=24,
                s_name: StringCode, s_address: StringCode
            ) where key(s_suppkey), rows <= 1_000_000;
            relation Nation(
                n_nationkey: i32 where 0..=24,
                n_name: StringCode in (data.dictionaries.domain("n_name"))
            ) where key(n_nationkey), rows <= 25;
            relation answer(supplier_name: StringCode, address: StringCode);
            answer(supplier_name, address) :-
                Part(part_key, part_name), ForestNames(part_name),
                Partsupp(part_key, supplier_key, available), Shipped(part_key, supplier_key, quantity_units),
                if i128::from(*available) * 200 > i128::from(*quantity_units),
                Supplier(supplier_key, nation_key, supplier_name, address),
                Nation(nation_key, "CANADA");
        }.map(|(name, address)| {
            // DECODE P: publish the supplier name in the final answer.
            let name = data.dictionaries.publish("s_name", *name);
            // DECODE P: publish the supplier address in the final answer.
            let address = data.dictionaries.publish("s_address", *address);
            (name, address)
        }).collect()
    }
}

pub fn canonical(rows: &[Answer]) -> Vec<Vec<String>> {
    rows.iter().map(canonical_row).collect()
}

pub fn canonical_row((name, address): &Answer) -> Vec<String> {
    vec![name.clone(), address.clone()]
}
