//! Q4's NOT EXISTS variant: orders without a late lineitem in the Q4 quarter.
//! SQL below is the independent DuckDB oracle; priority aggregation is omitted.
use crate::tpch_runtime::date;
use cq_load::Date;

crate::tpch_runtime::retail_kernel! { $;
    name "retail_h04_not_exists";
    sql r#"SELECT DISTINCT o.o_orderkey FROM orders o
WHERE o.o_orderdate >= DATE '1993-07-01' AND o.o_orderdate < DATE '1993-10-01'
AND NOT EXISTS (SELECT 1 FROM lineitem l WHERE l.l_orderkey = o.o_orderkey
AND l.l_commitdate < l.l_receiptdate)"#;
    candidate hypergraph;
    advise plan(no_reduce, order(Orders));
    setup {
        let start = date("1993-07-01"); let end = date("1993-10-01");
        let mut LateLineitem: Vec<(i64,)> = Lineitem.iter()
            .filter(|row| row.1 < row.2).map(|row| (row.0,)).collect();
        cq_load::canonicalize(&mut LateLineitem);
    }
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
    derived { relation LateLineitem(order_key: i64); }
    answer(order_key: i64) :-
        Orders(order_key, order_date), where order_date >= start && order_date < end,
        !LateLineitem(order_key);
}
