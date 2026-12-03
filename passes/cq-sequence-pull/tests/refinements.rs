//! Declaration refinements ride unchanged through every IR and no printer
//! reads them: a refined program prints the same Rust as its unrefined
//! counterpart, and each IR equals the unrefined one up to its refinements.
use cq_lang_cq::RelationDecl;
use cq_lang_sequence::contract;
use quote::ToTokens;

/// The checked IRs of one program and its printed Rust.
struct Compiled {
    irs: Vec<(&'static str, Vec<RelationDecl>, String)>,
    printed: String,
}

fn strip(declarations: &mut [RelationDecl]) {
    for declaration in declarations {
        declaration.refinement = None;
        for column in &mut declaration.columns {
            column.refinement = None;
        }
    }
}

fn compile(source: &str) -> Compiled {
    let cq: cq_lang_cq::Program = syn::parse_str(source).unwrap();
    let normal = cq_lang_cq::normal::normalize(&cq).unwrap();
    let vo = cq_order::compile(&normal, &Default::default()).unwrap();
    let (ra, _) = cq_relational_lowering::compile(&normal, &vo).unwrap();
    let ix = cq_index_policy::compile(&ra).unwrap();
    let physical = cq_physical_lowering::compile(&ix).unwrap();
    let structures = cq_structure_selection::compile(&physical).unwrap();
    let program = cq_sequence_lowering::compile(&physical, &structures).unwrap();
    cq_sequence_lowering::check(&physical, &structures, &program).unwrap();
    let analysis = contract::check(&physical, &structures, &program).unwrap();
    let printed = cq_sequence_pull::translate(&physical, &structures, &program, &analysis)
        .unwrap()
        .to_token_stream()
        .to_string();
    // Each IR as printed, and as reparsed from its own printed text.
    fn reparse<T: syn::parse::Parse + ToTokens>(ir: &T) -> T {
        syn::parse2(ir.to_token_stream()).unwrap()
    }
    assert_eq!(reparse(&ra), ra, "RA′ reprints its declarations verbatim");
    let irs = vec![
        ("cq", cq.declarations.clone(), String::new()),
        (
            "normal",
            normal.declarations.clone(),
            normal.to_token_stream().to_string(),
        ),
        (
            "ra",
            ra.plan.declarations.clone(),
            ra.to_token_stream().to_string(),
        ),
        (
            "ix",
            ix.ra.plan.declarations.clone(),
            ix.to_token_stream().to_string(),
        ),
        (
            "physical",
            physical.program.declarations.clone(),
            physical.to_token_stream().to_string(),
        ),
        (
            "structures",
            Vec::new(),
            structures.to_token_stream().to_string(),
        ),
        (
            "sequence",
            Vec::new(),
            program.to_token_stream().to_string(),
        ),
    ];
    Compiled { irs, printed }
}

/// Compile `unrefined` and `refined` (the same program with refinements) and
/// require equal printed Rust, refinements carried into every IR that
/// carries declarations, and otherwise equal IRs.
fn assert_carried_and_ignored(unrefined: &str, refined: &str) {
    let plain = compile(unrefined);
    let rich = compile(refined);
    assert_eq!(
        rich.printed, plain.printed,
        "refinements changed the printed Rust"
    );
    let source = &rich.irs[0].1;
    assert!(
        source
            .iter()
            .any(|d| d.refinement.is_some() || d.columns.iter().any(|c| c.refinement.is_some()))
    );
    for ((stage, declarations, text), (_, plain_declarations, plain_text)) in
        rich.irs.iter().zip(&plain.irs)
    {
        if !declarations.is_empty() {
            for declaration in declarations {
                let original = source.iter().find(|d| d.name == declaration.name).unwrap();
                assert_eq!(
                    declaration.refinement, original.refinement,
                    "{stage}: relation predicates"
                );
                let refinements = |d: &RelationDecl| -> Vec<_> {
                    d.columns
                        .iter()
                        .map(|c| c.refinement.as_ref().map(|r| r.predicates.clone()))
                        .collect()
                };
                assert_eq!(
                    refinements(declaration),
                    refinements(original),
                    "{stage}: column refinements"
                );
                assert!(
                    declaration
                        .columns
                        .iter()
                        .all(|c| c.refinement.as_ref().is_none_or(|r| r.id.is_some()))
                );
            }
            let mut stripped = declarations.clone();
            strip(&mut stripped);
            assert_eq!(
                &stripped, plain_declarations,
                "{stage}: declarations beyond refinements"
            );
        }
        if declarations.is_empty() && !text.is_empty() {
            assert_eq!(text, plain_text, "{stage}: a declaration-free IR changed");
        }
    }
}

#[test]
fn refined_joins_print_like_unrefined_joins() {
    assert_carried_and_ignored(
        "struct Query;
         relation L(a: i32, b: i64);
         relation R(b: i64, c: i32);
         relation answer(a: i32, c: i32);
         answer(a, c) :- L(a, b), R(b, c), where c < 9;",
        "struct Query;
         relation L(a: i32 where 0..=100, b: i64 where 1..=7) where key(a), rows <= 1000;
         relation R(b: i64 where 1..=7, c: i32 where -3..4) where degree(b) <= 4;
         relation answer(a: i32, c: i32);
         answer(a, c) :- L(a, b), R(b, c), where c < 9;",
    );
}

#[test]
fn refined_grouped_folds_print_like_unrefined_folds() {
    assert_carried_and_ignored(
        "struct Query;
         relation Orders(o: i64, customer: i32);
         relation Lines(o: i64, line: i64, price: i64);
         relation answer(customer: i32, total: i64, n: usize);
         answer(customer, sum(price), count()) :- Orders(o, customer), Lines(o, line, price);",
        "struct Query;
         relation Orders(o: i64 where 1..=6_000_000, customer: i32 where unordered)
           where key(o), rows <= 1_500_000;
         relation Lines(o: i64 where 1..=6_000_000, line: i64 where 1..=7, price: i64 where 0..=10_494_950)
           where key(o, line), degree(o) <= 7, rows <= 10_500_000;
         relation answer(customer: i32, total: i64, n: usize);
         answer(customer, sum(price), count()) :- Orders(o, customer), Lines(o, line, price);",
    );
}

#[test]
fn refined_negation_and_blocks_print_like_unrefined_ones() {
    assert_carried_and_ignored(
        "struct Query;
         relation A(x: i32, y: i32);
         relation B(y: i32);
         relation C(y: i32);
         relation answer(x: i32);
         answer(x) :- A(x, y), !B(y), { C(y) } else { B(y) };",
        "struct Query;
         relation A(x: i32 where 0..=9, y: i32 where unordered) where rows <= 100;
         relation B(y: i32 where 0..=9) where key(y);
         relation C(y: i32 where 0..=9, eq(fold::Ascii));
         relation answer(x: i32);
         answer(x) :- A(x, y), !B(y), { C(y) } else { B(y) };",
    );
}
