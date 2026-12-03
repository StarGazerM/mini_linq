//! String columns use load-time sorted dictionary codes throughout query execution.
//! Dictionary predicate memberships are prepared once during loading.
//! Text is decoded only when publishing the final answer.
//! TPC-H Q2 minimum-cost European suppliers, without final ordering or LIMIT.
//! A keyed minimum is materialized and joined back; no aggregate consumes another
//! aggregate. All tied minimum-cost suppliers survive. Money uses scale-two units.
use cq_load::Decimal;

use cq_load::StringCode;

pub const NAME: &str = "retail_h02";

pub const EXPORTS: &[(&str, &str)] = &[
    ("part", "p_partkey,p_mfgr,p_size,p_type"),
    ("partsupp", "ps_partkey,ps_suppkey,ps_supplycost"),
    (
        "supplier",
        "s_suppkey,s_nationkey,s_acctbal,s_name,s_address,s_phone,s_comment",
    ),
    ("nation", "n_nationkey,n_regionkey,n_name"),
    ("region", "r_regionkey,r_name"),
];
pub const SQL: &str = r#"SELECT DISTINCT CAST(s.s_acctbal * 100 AS BIGINT),
    s.s_name, n.n_name, p.p_partkey, p.p_mfgr, s.s_address, s.s_phone, s.s_comment
FROM part p JOIN partsupp ps ON ps.ps_partkey = p.p_partkey
JOIN supplier s ON s.s_suppkey = ps.ps_suppkey
JOIN nation n ON n.n_nationkey = s.s_nationkey
JOIN region r ON r.r_regionkey = n.n_regionkey
WHERE p.p_size = 15 AND p.p_type LIKE '%BRASS' AND r.r_name = 'EUROPE'
AND ps.ps_supplycost = (
    SELECT MIN(ps2.ps_supplycost) FROM partsupp ps2
    JOIN supplier s2 ON s2.s_suppkey = ps2.ps_suppkey
    JOIN nation n2 ON n2.n_nationkey = s2.s_nationkey
    JOIN region r2 ON r2.r_regionkey = n2.n_regionkey
    WHERE ps2.ps_partkey = p.p_partkey AND r2.r_name = 'EUROPE')"#;

pub type Part = (i64, StringCode, i32, StringCode);
pub type Partsupp = (i64, i64, Decimal);
pub type Supplier = (
    i64,
    i32,
    Decimal,
    StringCode,
    StringCode,
    StringCode,
    StringCode,
);
pub type Nation = (i32, i32, StringCode);
pub type Region = (i32, StringCode);
pub type Answer = (i64, String, String, i64, String, String, String, String);
pub struct Data {
    pub part: Vec<Part>,
    pub partsupp: Vec<Partsupp>,
    pub supplier: Vec<Supplier>,
    pub nation: Vec<Nation>,
    pub region: Vec<Region>,
    pub brass_types: Vec<(StringCode,)>,
    pub dictionaries: cq_load::Dictionaries,
}

// TPC-H 3.0.1 refinements at contract scope (SF <= 100), loaded by refined
// entry points; derivations in features/workloads/tpch/numeric_contract.txt.
cq_load::interned_relation_loaders! {
    relation Part(
        p_partkey: i64 where 1..=20_000_000, p_mfgr: StringCode, p_size: i32 where 1..=50,
        p_type: StringCode
    ) where key(p_partkey), rows <= 20_000_000;
    relation Partsupp(
        ps_partkey: i64 where 1..=20_000_000, ps_suppkey: i64 where 1..=1_000_000,
        ps_supplycost: Decimal where 100..=100_000
    ) where key(ps_partkey, ps_suppkey), degree(ps_partkey) <= 4, rows <= 80_000_000;
    relation Supplier(
        s_suppkey: i64 where 1..=1_000_000, s_nationkey: i32 where 0..=24,
        s_acctbal: Decimal where -99_999..=999_999, s_name: StringCode, s_address: StringCode,
        s_phone: StringCode, s_comment: StringCode
    ) where key(s_suppkey), rows <= 1_000_000;
    relation Nation(
        n_nationkey: i32 where 0..=24, n_regionkey: i32 where 0..=4, n_name: StringCode
    ) where key(n_nationkey), rows <= 25;
    relation Region(
        r_regionkey: i32 where 0..=4, r_name: StringCode
    ) where key(r_regionkey), rows <= 5;
}

pub fn load(root: &std::path::Path, config: &str) -> Result<Data, Box<dyn std::error::Error>> {
    assert!(CONFIGS.contains(&config), "unknown H02 configuration");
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
        region: <relation_loader!(Region)>::parquet_interned_refined::<relation_refinement!(Region)>(
            root.join("region.parquet"),
            cq_load::ParquetOptions::default(),
            &mut dictionaries,
        )?.into_inner(),
        brass_types: cq_load::dictionary_where(&dictionaries, "p_type", |value: &str| {
            value.ends_with("BRASS")
        }),
        dictionaries,
    })
}

crate::tpch_runtime::standalone_configs! { $;
    pub(super) fn run(data: &Data, config: &str) -> Vec<Answer> {
        assert!(CONFIGS.contains(&config), "unknown H02 configuration");
        let Part = data.part.as_slice();
        let Partsupp = data.partsupp.as_slice();
        let Supplier = data.supplier.as_slice();
        let Nation = data.nation.as_slice();
        let Region = data.region.as_slice();
        let BrassTypes = data.brass_types.as_slice();
        let MinimumCost: Vec<(i64, Option<i64>)> = query! {
            plan(no_reduce, order(Region, Nation, Supplier, Partsupp));
            struct Minimum;
            relation Partsupp(
                ps_partkey: i64 where 1..=20_000_000, ps_suppkey: i64 where 1..=1_000_000,
                ps_supplycost: Decimal where 100..=100_000
            ) where key(ps_partkey, ps_suppkey), degree(ps_partkey) <= 4, rows <= 80_000_000;
            relation Supplier(
                s_suppkey: i64 where 1..=1_000_000, s_nationkey: i32 where 0..=24,
                s_acctbal: Decimal where -99_999..=999_999, s_name: StringCode,
                s_address: StringCode, s_phone: StringCode, s_comment: StringCode
            ) where key(s_suppkey), rows <= 1_000_000;
            relation Nation(
                n_nationkey: i32 where 0..=24, n_regionkey: i32 where 0..=4, n_name: StringCode
            ) where key(n_nationkey), rows <= 25;
            relation Region(
                r_regionkey: i32 where 0..=4,
                r_name: StringCode in (data.dictionaries.domain("r_name"))
            ) where key(r_regionkey), rows <= 5;
            relation answer(part_key: i64, minimum_cost: Option<i64>);
            answer(part_key, min(cost_units)) :-
                Partsupp(part_key, supplier_key, cost),
                Supplier(supplier_key, nation_key, _, _, _, _, _),
                Nation(nation_key, region_key, _), Region(region_key, "EUROPE"),
                let cost_units: i64 = cost.scaled();
        }
        .map(|(part_key, cost)| (*part_key, cost))
        .collect();
        let MinimumCost = MinimumCost.as_slice();
        query! {
            plan(no_reduce, order(Part, BrassTypes, Partsupp, MinimumCost, Supplier, Nation, Region));
            struct Query;
            relation Part(
                p_partkey: i64 where 1..=20_000_000, p_mfgr: StringCode, p_size: i32 where 1..=50,
                p_type: StringCode
            ) where key(p_partkey), rows <= 20_000_000;
            relation BrassTypes(name: StringCode);
            relation Partsupp(
                ps_partkey: i64 where 1..=20_000_000, ps_suppkey: i64 where 1..=1_000_000,
                ps_supplycost: Decimal where 100..=100_000
            ) where key(ps_partkey, ps_suppkey), degree(ps_partkey) <= 4, rows <= 80_000_000;
            relation Supplier(
                s_suppkey: i64 where 1..=1_000_000, s_nationkey: i32 where 0..=24,
                s_acctbal: Decimal where -99_999..=999_999, s_name: StringCode,
                s_address: StringCode, s_phone: StringCode, s_comment: StringCode
            ) where key(s_suppkey), rows <= 1_000_000;
            relation Nation(
                n_nationkey: i32 where 0..=24, n_regionkey: i32 where 0..=4, n_name: StringCode
            ) where key(n_nationkey), rows <= 25;
            relation Region(
                r_regionkey: i32 where 0..=4,
                r_name: StringCode in (data.dictionaries.domain("r_name"))
            ) where key(r_regionkey), rows <= 5;
            relation MinimumCost(part_key: i64, minimum_cost: Option<i64>);
            relation answer(balance: i64, supplier_name: StringCode, nation_name: StringCode,
                part_key: i64, manufacturer: StringCode, address: StringCode, phone: StringCode, comment: StringCode);
            answer(*balance_units, supplier_name, nation_name, part_key, manufacturer,
                address, phone, comment) :-
                Part(part_key, manufacturer, 15, kind), BrassTypes(kind),
                Partsupp(part_key, supplier_key, cost), MinimumCost(part_key, minimum_cost),
                if *minimum_cost == Some(cost.scaled()),
                Supplier(supplier_key, nation_key, balance, supplier_name, address, phone, comment),
                Nation(nation_key, region_key, nation_name), Region(region_key, "EUROPE"),
                let balance_units: i64 = balance.scaled();
        }
        .map(|(balance, supplier, nation, part, manufacturer, address, phone, comment)| {
            (balance,
                // DECODE P: publish s_name in H02 answer.
                data.dictionaries.publish("s_name", *supplier),
                // DECODE P: publish n_name in H02 answer.
                data.dictionaries.publish("n_name", *nation),
                *part,
                // DECODE P: publish p_mfgr in H02 answer.
                data.dictionaries.publish("p_mfgr", *manufacturer),
                // DECODE P: publish s_address in H02 answer.
                data.dictionaries.publish("s_address", *address),
                // DECODE P: publish s_phone in H02 answer.
                data.dictionaries.publish("s_phone", *phone),
                // DECODE P: publish s_comment in H02 answer.
                data.dictionaries.publish("s_comment", *comment),
            )
        })
        .collect()
    }
}

pub fn canonical(rows: &[Answer]) -> Vec<Vec<String>> {
    rows.iter().map(canonical_row).collect()
}

pub fn canonical_row((balance, supplier, nation, part, manufacturer, address, phone, comment): &Answer) -> Vec<String> {
    {
        vec![
            balance.to_string(),
            supplier.clone(),
            nation.clone(),
            part.to_string(),
            manufacturer.clone(),
            address.clone(),
            phone.clone(),
            comment.clone(),
        ]
    }
}
