use cq_syntax::{
    ColumnSigma, LogicalTypeId, RefinementId, RelationDecl, RelationSigma,
    check_input_declarations, intern_logical_types,
};
use quote::ToTokens;

fn parse(source: &str) -> RelationDecl {
    syn::parse_str(source).unwrap()
}

fn reparsed(declaration: &RelationDecl) -> RelationDecl {
    syn::parse2(declaration.to_token_stream()).unwrap()
}

#[test]
fn refinements_round_trip_and_column_lists_stay_unambiguous() {
    let declaration = parse(
        "relation Lineitem(
            l_orderkey: i64 where 1..=6_000_000_000,
            l_linenumber: i64 [3] where [4] 1..8, unordered: u8,
            l_flag: StringCode where unordered, eq(lexicon::Fold) in (dictionaries.domain(\"f\")),
            eq: i32 where -5..=-1)
          where key(l_orderkey, l_linenumber), degree(l_orderkey) <= 7, rows <= 10_500_000_000
          = (rows);",
    );
    assert_eq!(declaration.columns.len(), 5);
    assert_eq!(declaration.columns[2].name, "unordered");
    assert!(declaration.columns[3].domain.is_some());
    assert_eq!(
        declaration.columns[1].refinement.as_ref().unwrap().id,
        Some(RefinementId(4))
    );
    assert_eq!(
        declaration.columns[1].logical_type_id,
        Some(LogicalTypeId(3))
    );
    assert!(declaration.value.is_some());
    assert_eq!(reparsed(&declaration), declaration);
    assert_eq!(
        declaration.sigma().unwrap(),
        RelationSigma {
            columns: vec![
                ColumnSigma {
                    range: Some((1, 6_000_000_000)),
                    ordered: true
                },
                ColumnSigma {
                    range: Some((1, 7)),
                    ordered: true
                },
                ColumnSigma::UNREFINED,
                ColumnSigma {
                    range: None,
                    ordered: false
                },
                ColumnSigma {
                    range: Some((-5, -1)),
                    ordered: true
                },
            ],
            keys: vec![vec![0, 1]],
            degrees: vec![(vec![0], 7)],
            rows: Some(10_500_000_000),
        }
    );
}

#[test]
fn refinements_are_interned_without_changing_logical_type_ids() {
    let mut refined = vec![parse(
        "relation R(a: i64 where 0..=9, b: i64, c: i64 where 0..=9, d: u8 where 0..=9);",
    )];
    let mut unrefined = vec![parse("relation R(a: i64, b: i64, c: i64, d: u8);")];
    intern_logical_types(&mut refined).unwrap();
    intern_logical_types(&mut unrefined).unwrap();
    let ids = |declarations: &[RelationDecl]| -> Vec<_> {
        declarations[0]
            .columns
            .iter()
            .map(|column| column.logical_type_id)
            .collect()
    };
    assert_eq!(ids(&refined), ids(&unrefined));
    let refinements: Vec<_> = refined[0]
        .columns
        .iter()
        .map(|column| {
            column
                .refinement
                .as_ref()
                .and_then(|refinement| refinement.id)
        })
        .collect();
    assert_eq!(
        refinements,
        [
            Some(RefinementId(0)),
            None,
            Some(RefinementId(0)),
            Some(RefinementId(0))
        ]
    );
    let recorded = refined.clone();
    let mut reprinted = vec![reparsed(&refined[0])];
    intern_logical_types(&mut reprinted).unwrap();
    assert_eq!(reprinted, recorded);
}

#[test]
fn explicit_refinement_ids_survive_and_new_spellings_get_fresh_ids() {
    let mut declarations = vec![parse(
        "relation R(a: i64 where [5] 0..=9, b: i64 where 0..=9, c: i64 where 1..=9);",
    )];
    intern_logical_types(&mut declarations).unwrap();
    let ids: Vec<_> = declarations[0]
        .columns
        .iter()
        .map(|column| column.refinement.as_ref().unwrap().id.unwrap())
        .collect();
    assert_eq!(ids, [RefinementId(5), RefinementId(5), RefinementId(6)]);
}

#[test]
fn ill_formed_refinements_are_rejected() {
    for source in [
        "relation R(a: i64 where 3..=2);",
        "relation R(a: i64 where 3..3);",
        "relation R(a: i64 where 0..=1, 2..=3);",
        "relation R(a: i64 where 0..=1, unordered);",
        "relation R(a: i64) where key(b);",
        "relation R(a: i64) where degree(a, a) <= 2;",
    ] {
        let declaration = parse(source);
        assert!(
            check_input_declarations([&declaration]).is_err(),
            "{source}"
        );
    }
    for source in [
        "relation R(a: i64 where);",
        "relation R(a: i64) where key();",
        "relation R(a: i64) where rows < 3;",
        "relation R(a: i64 where 1.5..=2);",
    ] {
        assert!(syn::parse_str::<RelationDecl>(source).is_err(), "{source}");
    }
}

#[test]
fn several_bounds_take_the_tightest() {
    let sigma = parse(
        "relation R(a: i64, b: i64) where rows <= 9, key(b), rows <= 4, key(b), degree(a) <= 3;",
    )
    .sigma()
    .unwrap();
    assert_eq!(sigma.rows, Some(4));
    assert_eq!(sigma.keys, [vec![1]]);
    assert_eq!(sigma.degree(&[0, 1].into()), Some(1));
    assert_eq!(sigma.degree(&[0].into()), Some(3));
    assert_eq!(sigma.degree(&Default::default()), None);
}

#[test]
fn result_declarations_carry_no_refinement() {
    assert!(
        parse("relation out(a: i64 where 0..=1);")
            .check_result()
            .is_err()
    );
    assert!(
        parse("relation out(a: i64) where rows <= 1;")
            .check_result()
            .is_err()
    );
    assert!(parse("relation out(a: i64);").check_result().is_ok());
}
