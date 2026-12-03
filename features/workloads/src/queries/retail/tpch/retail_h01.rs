//! String columns use load-time sorted dictionary codes throughout query execution.
//! Text is decoded only when publishing the final answer.
//! TPC-H H01-style grouped sums/count over distinct projected lineitems.
//! Order/line identity is retained, so equal prices on different lines add twice.
//! Sums are exact scale-two integer coefficients; this derived query omits
//! Q1's averages, discount/tax expressions, and final ordering.
use cq_load::{Date, Decimal, Load};

use cq_load::StringCode;

pub const NAME: &str = "retail_h01";

pub const EXPORTS: &[(&str, &str)] = &[(
    "lineitem",
    "l_orderkey,l_linenumber,l_returnflag,l_linestatus,l_quantity,l_extendedprice,l_shipdate",
)];
pub const SQL: &str = r#"SELECT l_returnflag, l_linestatus,
    CAST(SUM(l_quantity) * 100 AS BIGINT) AS sum_quantity,
    CAST(SUM(l_extendedprice) * 100 AS BIGINT) AS sum_price, COUNT(*) AS count_order
FROM (SELECT DISTINCT l_orderkey, l_linenumber, l_returnflag, l_linestatus,
    l_quantity, l_extendedprice, l_shipdate FROM lineitem
    WHERE l_shipdate <= DATE '1998-09-02') AS matches
GROUP BY l_returnflag, l_linestatus"#;

pub type Lineitem = (i64, i64, StringCode, StringCode, Decimal, Decimal, Date);
pub type Answer = (String, String, i64, i64, usize);
pub struct Data {
    pub lineitem: Vec<Lineitem>,
    pub dictionaries: cq_load::Dictionaries,
}

// TPC-H 3.0.1 refinements at contract scope (SF <= 100), loaded by refined
// entry points; derivations in features/workloads/tpch/numeric_contract.txt.
cq_load::interned_relation_loaders! {
    relation Lineitem(
        l_orderkey: i64 where 1..=600_000_000, l_linenumber: i64 where 1..=7,
        l_returnflag: StringCode, l_linestatus: StringCode, l_quantity: Decimal where 100..=5_000,
        l_extendedprice: Decimal where 90_001..=10_494_950, l_shipdate: Date where 8_036..=10_561
    ) where key(l_orderkey, l_linenumber), degree(l_orderkey) <= 7, rows <= 1_050_000_000;
}

pub fn load(root: &std::path::Path, config: &str) -> Result<Data, Box<dyn std::error::Error>> {
    assert!(CONFIGS.contains(&config), "unknown H01 configuration");
    let mut dictionaries = cq_load::Dictionaries::default();
    Ok(Data {
        lineitem: <relation_loader!(Lineitem)>::parquet_interned_refined::<
            relation_refinement!(Lineitem),
        >(
            root.join("lineitem.parquet"),
            cq_load::ParquetOptions::default(),
            &mut dictionaries,
        )?
        .into_inner(),
        dictionaries,
    })
}

crate::tpch_runtime::standalone_configs! { $;
    pub(super) fn run(data: &Data, config: &str) -> Vec<Answer> {
        assert!(CONFIGS.contains(&config), "unknown H01 configuration");
        let Lineitem = data.lineitem.as_slice();
        let cutoff = Date::load("1998-09-02").expect("authored ISO date");
        query! {
            plan(no_reduce, order(Lineitem));
            // Every valuation column has an OrderKey (StringCode codes, Decimal
            // coefficients, Date days, i64): the canonical rows record is the
            // packed sorted run (PL-PackedCanon) instead of a comparison sort.
            canon(packed);
            struct Query;
            relation Lineitem(
                l_orderkey: i64 where 1..=600_000_000, l_linenumber: i64 where 1..=7,
                l_returnflag: StringCode, l_linestatus: StringCode,
                l_quantity: Decimal where 100..=5_000,
                l_extendedprice: Decimal where 90_001..=10_494_950,
                l_shipdate: Date where 8_036..=10_561
            ) where key(l_orderkey, l_linenumber), degree(l_orderkey) <= 7, rows <= 1_050_000_000;
            relation answer(returnflag: StringCode, linestatus: StringCode,
                sum_quantity: i64, sum_price: i64, count_order: usize);
            answer(returnflag, linestatus, sum(quantity_units), sum(price_units), count()) :-
                Lineitem(order_key, line_number, returnflag, linestatus, quantity, price, shipdate),
                where shipdate <= cutoff,
                let quantity_units: i64 = quantity.scaled(),
                let price_units: i64 = price.scaled();
        }
        .map(|(flag, status, quantity, price, count)| {
            (
                // DECODE P: publish l_returnflag in H01 answer.
                data.dictionaries.publish("l_returnflag", *flag),
                // DECODE P: publish l_linestatus in H01 answer.
                data.dictionaries.publish("l_linestatus", *status),
                quantity, price, count,
            )
        })
        .collect()
    }
}

pub fn canonical(rows: &[Answer]) -> Vec<Vec<String>> {
    rows.iter().map(canonical_row).collect()
}

pub fn canonical_row((flag, status, quantity, price, count): &Answer) -> Vec<String> {
    {
        vec![
            flag.clone(),
            status.clone(),
            quantity.to_string(),
            price.to_string(),
            count.to_string(),
        ]
    }
}
