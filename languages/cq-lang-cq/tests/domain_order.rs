//! A-Domain reads of the code order and branch scope.
//!
//! An ordered comparison of two variables of one code domain and a `min`/`max`
//! over one compare stored codes; they equal the logical answers only for an
//! order-preserving domain, so A-Domain records the domain's `ordered`
//! requirement and rustc rejects a domain that is not `OrderedCodeDomain`.
//! A negated variable bound inside a branch is a query variable of that branch.
#![allow(non_snake_case)]
use cq_lang_cq as cq;
use quote::{ToTokens, quote};
use std::collections::BTreeSet;

fn normalize(tokens: proc_macro2::TokenStream) -> cq::Program {
    let source: cq::Program = syn::parse2(tokens).unwrap();
    let normal = cq::normal::normalize(&source).unwrap();
    cq::normal::check(&normal).unwrap();
    assert_eq!(cq::normal::normalize(&normal).unwrap(), normal);
    let reparsed: cq::Program = syn::parse2(normal.to_token_stream()).unwrap();
    assert_eq!(reparsed, normal);
    normal
}

fn captures(program: &cq::Program) -> Vec<String> {
    program
        .query
        .captures
        .items
        .iter()
        .map(|item| item.to_token_stream().to_string())
        .collect()
}

/// Dropping every `ordered` capture leaves a program WF-Domain rejects.
fn requirement_is_checked(normal: &cq::Program) {
    let mut invalid = normal.clone();
    invalid.query.captures.items.retain(|capture| {
        !matches!(capture, cq::syntax::Capture::Domain(capture)
            if capture.function == cq::syntax::capture::DomainFunction::Ordered)
    });
    assert_ne!(&invalid, normal);
    let error = cq::normal::check(&invalid).unwrap_err().to_string();
    assert!(error.contains("`ordered` requirement"), "{error}");
}

const NAMES: &str = "domain __cq_c_0 : :: cq_storage :: domain :: Ordered in [0] (names) = ordered (_)";

#[test]
fn ordered_comparisons_of_coded_variables_record_one_order_requirement() {
    let normal = normalize(quote! {
        struct Q;
        relation R(a: i32, m: Code in (names));
        relation S(a: i32, n: Code in (names), k: Code in (kinds));
        relation answer(a: i32);
        answer(a) :- R(a, m), S(a, n, k), where m < n, where n >= m, where m != n;
    });
    assert_eq!(captures(&normal), [NAMES]);
    requirement_is_checked(&normal);
}

#[test]
fn equality_of_coded_variables_needs_no_order() {
    let normal = normalize(quote! {
        struct Q;
        relation R(a: i32, m: Code in (names));
        relation answer(a: i32, b: i32);
        answer(a, b) :- R(a, m), R(b, n), where m != n, where m == n;
    });
    assert!(captures(&normal).is_empty(), "{:?}", captures(&normal));
}

#[test]
fn min_and_max_over_coded_variables_record_one_order_requirement() {
    let normal = normalize(quote! {
        struct Q;
        relation R(a: i32, m: Code in (names), k: Code in (kinds));
        relation answer(a: i32, lo: Option<Code>, hi: Option<Code>, n: usize);
        answer(a, min(m), max(m), count()) :- R(a, m, k);
    });
    assert_eq!(captures(&normal), [NAMES]);
    requirement_is_checked(&normal);
    let counted = normalize(quote! {
        struct Q;
        relation R(a: i32, m: Code in (names));
        relation answer(m: Code, n: usize);
        answer(m, count()) :- R(a, m);
    });
    assert!(captures(&counted).is_empty(), "{:?}", captures(&counted));
}

/// A head `sum` denotes the sum of logical values, but a code domain has no
/// decode: summing codes is rejected, at normalization and by WF-Domain.
#[test]
fn sum_over_a_coded_variable_is_rejected() {
    let source: cq::Program = syn::parse2(quote! {
        struct Q;
        relation R(a: i32, m: Code in (names));
        relation answer(a: i32, total: u64);
        answer(a, sum(m)) :- R(a, m);
    })
    .unwrap();
    let error = cq::normal::normalize(&source).unwrap_err().to_string();
    assert!(error.contains("WF-Domain") && error.contains("`sum(m)`"), "{error}");
    // The same normal form over an uncoded column is valid; recording the
    // domain on that column afterwards leaves a program WF-Domain rejects.
    let normal = normalize(quote! {
        struct Q;
        relation R(a: i32, m: u64);
        relation answer(a: i32, total: u64);
        answer(a, sum(m)) :- R(a, m);
    });
    let mut invalid = normal;
    invalid.declarations[0].columns[1].domain = Some(syn::parse_quote!(in [0] (names)));
    let error = cq::normal::check(&invalid).unwrap_err().to_string();
    assert!(error.contains("WF-Domain") && error.contains("`sum(m)`"), "{error}");
}

#[test]
fn branch_local_variables_are_query_variables_under_negation_and_comparison() {
    let normal = normalize(quote! {
        struct Q;
        relation R(a: i32, m: Code in (names));
        relation T(m: Code in (names));
        relation answer(a: i32);
        answer(a) :- R(a, x), { R(a, y), !T(y) } | { R(a, z) };
    });
    assert!(captures(&normal).is_empty(), "{:?}", captures(&normal));
    // A negated branch binder of another domain is still rejected.
    let source: cq::Program = syn::parse2(quote! {
        struct Q;
        relation R(a: i32, m: Code in (names));
        relation T(m: Code in (other));
        relation answer(a: i32);
        answer(a) :- R(a, x), { R(a, y), !T(y) } | { R(a, z) };
    })
    .unwrap();
    let error = cq::normal::normalize(&source).unwrap_err().to_string();
    assert!(error.contains("WF-Domain"), "{error}");
    // A branch-local ordered comparison reads the code order too.
    let normal = normalize(quote! {
        struct Q;
        relation R(a: i32, m: Code in (names));
        relation answer(a: i32);
        answer(a) :- R(a, x), { R(a, y), R(a, w), where y < w } | { R(a, z), where z == "AIR" };
    });
    assert_eq!(captures(&normal)[0], NAMES);
    requirement_is_checked(&normal);
}

const RETAIL: [(i32, &str); 6] = [
    (1, "AIR"),
    (1, "MAIL"),
    (2, "SHIP"),
    (3, "AIR"),
    (4, "TRUCK"),
    (4, "RAIL"),
];

/// R2 through the facade: answers equal the logical oracle over strings.
#[test]
fn branch_local_negation_compiles_to_oracle_answers() {
    let names = cq_load::StringDictionary::new(RETAIL.iter().map(|(_, m)| *m));
    let code = |value: &str| cq_storage::domain::exact(&names, value);
    let rows: Vec<_> = RETAIL.iter().map(|(a, m)| (*a, code(m))).collect();
    let rows = rows.as_slice();
    let excluded = ["AIR", "TRUCK"];
    let marks: Vec<_> = excluded.iter().map(|m| (code(m),)).collect();
    let marks = marks.as_slice();
    let flagged = [(3_i32,)];
    let flagged = flagged.as_slice();

    let answers: BTreeSet<i32> = mini_linq::compile! { pipeline { }
        struct BranchNegation;
        relation R(a: i32, m: cq_load::StringCode in (names)) = (rows);
        relation T(m: cq_load::StringCode in (names)) = (marks);
        relation answer(a: i32);
        answer(a) :- R(a, x), { R(a, y), !T(y) } | { R(a, z) };
    }
    .map(|(a,)| *a)
    .collect();
    let oracle: BTreeSet<i32> = RETAIL.iter().map(|(a, _)| *a).collect();
    assert_eq!(answers, oracle);

    let answers: BTreeSet<i32> = mini_linq::compile! { pipeline { }
        struct BranchNegationSelective;
        relation R(a: i32, m: cq_load::StringCode in (names)) = (rows);
        relation T(m: cq_load::StringCode in (names)) = (marks);
        relation U(a: i32) = (flagged);
        relation answer(a: i32);
        answer(a) :- R(a, x), { R(a, y), !T(y) } | { U(a) };
    }
    .map(|(a,)| *a)
    .collect();
    let oracle: BTreeSet<i32> = RETAIL
        .iter()
        .filter(|(a, m)| !excluded.contains(m) || flagged.contains(&(*a,)))
        .map(|(a, _)| *a)
        .collect();
    assert_eq!(oracle, [1, 2, 3, 4].into());
    assert_eq!(answers, oracle);
}

/// R1 and R5 on an order-preserving domain: code order is value order.
#[test]
fn ordered_reads_of_an_ordered_domain_compile_to_oracle_answers() {
    let names = cq_load::StringDictionary::new(RETAIL.iter().map(|(_, m)| *m));
    let code = |value: &str| cq_storage::domain::exact(&names, value);
    let rows: Vec<_> = RETAIL.iter().map(|(a, m)| (*a, code(m))).collect();
    let rows = rows.as_slice();

    let answers: BTreeSet<(i32, i32)> = mini_linq::compile! { pipeline { }
        struct CodeOrder;
        relation R(a: i32, m: cq_load::StringCode in (names)) = (rows);
        relation answer(a: i32, b: i32);
        answer(a, b) :- R(a, m), R(b, n), where m < n;
    }
    .map(|(a, b)| (*a, *b))
    .collect();
    let oracle: BTreeSet<(i32, i32)> = RETAIL
        .iter()
        .flat_map(|(a, m)| RETAIL.iter().filter(move |(_, n)| m < n).map(|(b, _)| (*a, *b)))
        .collect();
    assert_eq!(answers, oracle);

    let answers: BTreeSet<(i32, Option<cq_load::StringCode>)> = mini_linq::compile! { pipeline { }
        struct CodeMaximum;
        relation R(a: i32, m: cq_load::StringCode in (names)) = (rows);
        relation answer(a: i32, m: Option<cq_load::StringCode>);
        answer(a, max(m)) :- R(a, m);
    }
    .map(|(a, m)| (*a, m))
    .collect();
    let oracle: BTreeSet<(i32, Option<cq_load::StringCode>)> = RETAIL
        .iter()
        .map(|(a, _)| {
            let maximum = RETAIL.iter().filter(|(b, _)| b == a).map(|(_, m)| *m).max();
            (*a, maximum.map(code))
        })
        .collect();
    assert_eq!(answers, oracle);
}

/// A first-sight interner: codes in insertion order, not value order.
const UNORDERED: &str = r#"
#![allow(non_snake_case, dead_code)]
struct FirstSight(Vec<&'static str>);
impl cq_storage::CodeDomain for FirstSight {
    type Value = str;
    type Code = u32;
    fn exact(&self, value: &str) -> u32 {
        self.0.iter().position(|v| *v == value).map_or(u32::MAX, |p| p as u32)
    }
}
fn main() {
    let names = FirstSight(vec!["SHIP", "AIR", "MAIL"]);
    let code = |value: &str| cq_storage::domain::exact(&names, value);
    let rows = [(1_i32, code("AIR")), (2, code("MAIL")), (3, code("SHIP")), (4, code("AIR"))];
    let rows = rows.as_slice();
    let answers: std::collections::BTreeSet<_> = mini_linq::compile! { pipeline { }
        struct Unordered;
        relation R(a: i32, m: u32 in (names)) = (rows);
        QUERY
    }
    .map(|(a, b)| (a.clone(), b.clone()))
    .collect();
    println!("{answers:?}");
}
"#;

/// The fixture with `query`, and a runtime linking the facade and storage
/// crates of this test's own dependency graph.
fn unordered(query: &str) -> (cq_testkit::rustc::Runtime, String) {
    let runtime = cq_testkit::rustc::Runtime::with_dependencies(vec![
        cq_testkit::rustc::linked_dependency::<cq_storage::NoDense>(
            "cq_storage",
            "cq_storage::NoDense",
        ),
        cq_testkit::rustc::linked_dependency::<cq_load::ColumnAt<0>>(
            "mini_linq",
            "mini_linq::cq_load::ColumnAt<0>",
        ),
    ]);
    (runtime, UNORDERED.replace("QUERY", query))
}

#[test]
fn an_unordered_domain_is_rejected_by_rustc_for_reads_of_its_code_order() {
    for query in [
        "relation answer(a: i32, b: i32); answer(a, b) :- R(a, m), R(b, n), where m < n;",
        "relation answer(a: i32, m: Option<u32>); answer(a, max(m)) :- R(a, m);",
        "relation answer(a: i32, m: Option<u32>); answer(a, min(m)) :- R(a, m);",
    ] {
        let (runtime, source) = unordered(query);
        let output = runtime.compile(&source);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{query} compiled");
        // Rejected at the A-Domain witness, not elsewhere in the program.
        assert!(
            stderr.contains("FirstSight: OrderedCodeDomain")
                && stderr.contains("required by a bound in `cq_storage::domain::ordered`"),
            "{query}: {stderr}"
        );
    }
}

/// The codes are `u32`, so a sum of codes would type-check and run; the
/// compiler rejects it instead of answering the sum of codes.
#[test]
fn sum_over_coded_variables_does_not_compile() {
    let (runtime, source) = unordered(
        "relation answer(a: i32, total: u32); answer(a, sum(m)) :- R(a, m);",
    );
    let output = runtime.compile(&source);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "a sum of codes compiled");
    assert!(
        stderr.contains("WF-Domain") && stderr.contains("`sum(m)` would add the codes"),
        "{stderr}"
    );
}

#[test]
fn an_unordered_domain_is_accepted_for_equality() {
    let (runtime, source) = unordered(
        "relation answer(a: i32, b: i32); answer(a, b) :- R(a, m), R(b, n), where m == n, where a != b;",
    );
    let output = runtime.run(&source);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "{(1, 4), (4, 1)}"
    );
}
