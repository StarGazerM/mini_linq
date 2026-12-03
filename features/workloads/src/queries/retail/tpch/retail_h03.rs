// TPC-H-derived positive Q3 join core: no revenue, grouping, ordering, or limit.
use crate::tpch_runtime::date;
use cq_load::Date;

// String-valued input columns stay dictionary-coded throughout execution.

pub const NAME: &str = "retail_h03";
pub const SQL: &str = r#"SELECT DISTINCT o.o_orderkey, c.c_custkey
FROM customer c JOIN orders o ON o.o_custkey = c.c_custkey
JOIN lineitem l ON l.l_orderkey = o.o_orderkey
WHERE c.c_mktsegment = 'BUILDING' AND o.o_orderdate < DATE '1995-03-15'
AND l.l_shipdate > DATE '1995-03-15'"#;
pub const CONFIGS: &[&str] = &[
    "default",
    "par",
    "radix",
    "radix_retained",
    "built_hash",
    "built_radix",
    "no-reduce",
    "transfer",
    "le",
    "le_runs",
    "hypergraph",
    "advised",
];
pub const EXPORTS: &[(&str, &str)] = &[
    ("customer", "c_custkey,c_mktsegment"),
    ("orders", "o_orderkey,o_custkey,o_orderdate"),
    ("lineitem", "l_orderkey,l_shipdate"),
];

pub type Customer = (i64, cq_load::StringCode);
pub type Orders = (i64, i64, Date);
pub type Lineitem = (i64, Date);
pub type Answer = (i64, i64);
pub struct Data {
    pub customer: Vec<Customer>,
    pub orders: Vec<Orders>,
    pub lineitem: Vec<Lineitem>,
    pub dictionaries: cq_load::Dictionaries,
}

// TPC-H 3.0.1 refinements at contract scope (SF <= 100), loaded by refined
// entry points; derivations in features/workloads/tpch/numeric_contract.txt.
cq_load::interned_relation_loaders! {
    relation Customer(
        c_custkey: i64 where 1..=15_000_000, c_mktsegment: cq_load::StringCode
    ) where key(c_custkey), rows <= 15_000_000;
    relation Orders(
        o_orderkey: i64 where 1..=600_000_000, o_custkey: i64 where 1..=15_000_000,
        o_orderdate: Date where 8_035..=10_440
    ) where key(o_orderkey), rows <= 150_000_000;
    relation Lineitem(
        l_orderkey: i64 where 1..=600_000_000, l_shipdate: Date where 8_036..=10_561
    ) where degree(l_orderkey) <= 7, rows <= 1_050_000_000;
}

pub fn load(root: &std::path::Path, config: &str) -> Result<Data, Box<dyn std::error::Error>> {
    let _ = config;
    let mut dictionaries = cq_load::Dictionaries::default();
    let data = Data {
        customer: <relation_loader!(Customer)>::parquet_interned_refined::<relation_refinement!(Customer)>(
            root.join("customer.parquet"),
            cq_load::ParquetOptions::default(),
            &mut dictionaries,
        )?.into_inner(),
        orders: <relation_loader!(Orders)>::parquet_interned_refined::<relation_refinement!(Orders)>(
            root.join("orders.parquet"),
            cq_load::ParquetOptions::default(),
            &mut dictionaries,
        )?.into_inner(),
        lineitem: <relation_loader!(Lineitem)>::parquet_interned_refined::<relation_refinement!(Lineitem)>(
            root.join("lineitem.parquet"),
            cq_load::ParquetOptions::default(),
            &mut dictionaries,
        )?.into_inner(),
        dictionaries,
    };
    Ok(data)
}

macro_rules! runner {
    ($d:tt; $module:ident, {$($stages:tt)*}, [$($extra:path),*]) => {
        crate::tpch_runtime::configuration!($module, $d, {
            $($stages)*
            select = ::mini_linq::passes::select(positional(Customer, Orders, Lineitem));
        }, [$($extra),*], {
            #[allow(non_snake_case)]
            pub(super) fn run(data: &Data) -> Vec<Answer> {
                let Customer = data.customer.as_slice();
                let Orders = data.orders.as_slice();
                let Lineitem = data.lineitem.as_slice();
                let dictionaries = &data.dictionaries;
                let cutoff = date("1995-03-15");
                query! {
                    struct Query;
                    relation Customer(
                        c_custkey: i64 where 1..=15_000_000,
                        c_mktsegment: cq_load::StringCode in (dictionaries.domain("c_mktsegment"))
                    ) where key(c_custkey), rows <= 15_000_000;
                    relation Orders(
                        o_orderkey: i64 where 1..=600_000_000, o_custkey: i64 where 1..=15_000_000,
                        o_orderdate: Date where 8_035..=10_440
                    ) where key(o_orderkey), rows <= 150_000_000;
                    relation Lineitem(
                        l_orderkey: i64 where 1..=600_000_000, l_shipdate: Date where 8_036..=10_561
                    ) where degree(l_orderkey) <= 7, rows <= 1_050_000_000;
                    relation answer(order_key: i64, customer_key: i64);
                    answer(order_key, customer_key) :-
                        Lineitem(order_key, ship_date), where ship_date > cutoff,
                        Orders(order_key, customer_key, order_date), where order_date < cutoff,
                        Customer(customer_key, "BUILDING");
                }
                .map(|(order_key, customer_key,)| (*order_key, *customer_key,))
                .collect()
            }
        });
    };
}

runner!($; default, {}, []);
runner!($; par, {
    decompose = [::cq_sequence_tasks_macros::plan];
    grade = ::cq_sequence_tasks_macros::tasks;
    print = ::cq_sequence_tasks_macros::translate_tasks;
}, []);
runner!($; no_reduce, { plan = ::mini_linq::passes::plan(no_reduce); }, []);
runner!($; transfer, { plan = ::cq_planners::order(transfer); }, []);
runner!($; le, { plan = ::cq_planners::order(le); }, []);
runner!($; le_runs, { plan = ::cq_planners::order(le); }, [::cq_rewrites::sorted_runs, ::cq_rewrites::retain_lookups]);
runner!($; tuned, { plan = ::cq_planners::order(hypergraph); }, []);
runner!($; advised, { plan = ::mini_linq::passes::plan(no_reduce, order(Customer, Orders, Lineitem)); }, []);

pub fn run(data: &Data, config: &str) -> Vec<Answer> {
    match config {
        "default" => default::run(data),
        "radix" => radix::run(data),
        "radix_retained" => radix_retained::run(data),
        "built_hash" => built_hash::run(data),
        "built_radix" => built_radix::run(data),
        "par" => par::run(data),
        "no-reduce" => no_reduce::run(data),
        "transfer" => transfer::run(data),
        "le" => le::run(data),
        "le_runs" => le_runs::run(data),
        "hypergraph" => tuned::run(data),
        "advised" => advised::run(data),
        _ => panic!("unknown configuration {}", config),
    }
}

pub fn canonical(rows: &[Answer]) -> Vec<Vec<String>> {
    rows.iter().map(canonical_row).collect()
}

pub fn canonical_row((order_key, customer_key): &Answer) -> Vec<String> {
    vec![order_key.to_string(), customer_key.to_string()]
}
