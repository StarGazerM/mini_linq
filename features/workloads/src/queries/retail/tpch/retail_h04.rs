//! TPC-H Q4 existence core: DISTINCT joins implement EXISTS; no priority aggregation.
//! SQL below is the independent DuckDB oracle, not the full canonical Q4.
use crate::tpch_runtime::date;
use cq_load::Date;

crate::tpch_runtime::retail_kernel! { $;
    name "retail_h04";
    sql r#"SELECT DISTINCT o.o_orderkey
FROM orders o JOIN lineitem l ON l.l_orderkey = o.o_orderkey
WHERE o.o_orderdate >= DATE '1993-07-01' AND o.o_orderdate < DATE '1993-10-01'
AND l.l_commitdate < l.l_receiptdate"#;
    candidate hypergraph;
    advise plan(no_reduce, order(Lineitem, Orders));
    setup { let start = date("1993-07-01"); let end = date("1993-10-01"); }
    // TPC-H 3.0.1 refinements at contract scope (SF <= 100), loaded by refined
    // entry points; derivations in features/workloads/tpch/numeric_contract.txt.
    relations {
        relation Orders => orders(
            o_orderkey: i64 where 1..=600_000_000, o_orderdate: Date where 8_035..=10_440
        ) where key(o_orderkey), rows <= 150_000_000;
        relation Lineitem => lineitem(
            l_orderkey: i64 where 1..=600_000_000, l_commitdate: Date where 8_065..=10_530,
            l_receiptdate: Date where 8_037..=10_591
        ) where degree(l_orderkey) <= 7, rows <= 1_050_000_000;
    }
    answer(order_key: i64) :-
        Orders(order_key, order_date), where order_date >= start && order_date < end,
        Lineitem(order_key, commit_date, receipt_date), where commit_date < receipt_date;
}
