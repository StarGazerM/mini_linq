//! BE-Output and BE-CanonUnique on the stacks the default pipeline produces
//! for `answer(b) :- L(a), R(a,b)` and `answer(count()) :- R(_)`, and on the
//! checked-but-miscompiled variants recorded in
//! doc/formal/proposals/sequence-meaning.md §6.2 (E1-E5).
mod common;
use common::Stack as Program;
use quote::quote;

/// The default compile's graded stack for `answer(b) :- L(a), R(a,b)`:
/// `r3` is the returned `let canon` projection, deduplicated by `dedup::Sort`.
fn join(sequence: proc_macro2::TokenStream) -> Program {
    syn::parse2(quote! {
        physical {
            relation L(a:i32); relation R(a:i32,b:i32);
            r0 = pipe rename L {a -> a}; r1 = pipe rename R {a -> a, b -> b};
            r2 = pipe probe first [a] r0, r1; r3 = let canon project r2 keep {b};
            return r3 as answer(b);
        }
        structures {
            providers {
                hash_index = ::cq_storage::HashIndex<'_, _, _> { reads [exact, membership], supports [keys], build typed };
                sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared };
                host_scan = ::core::iter::Map<_, _> { reads [], build typed };
            }
            r0 host scan = @host_scan as ::core::iter::Map<_, _> [];
            r1 host scan = @host_scan as ::core::iter::Map<_, _> [];
            r1 host result(r2) = @hash_index as ::cq_storage::HashIndex<'_, _, _> [a];
            r3 canon = rows; r3 rows = @sort as ::cq_storage::dedup::Sort;
        }
        sequence { #sequence }
    })
    .unwrap()
}

/// The default stack for `answer(count()) :- R(_)`: the valuation set is the
/// `exists` result `r1`, whose `Exists` rows record deduplicates at its Store.
fn count(sequence: proc_macro2::TokenStream) -> Program {
    syn::parse2(quote! {
        physical {
            relation R(b:i32);
            r0 = pipe rename R {b -> b};
            r1 = exists canon project r0 keep {};
            r2 = pipe group r1 by [] { n: usize = count(); };
            return r2 as answer(n);
        }
        structures {
            providers {
                exists = ::cq_storage::Exists { reads [distinct], build inferred, shared };
                host_scan = ::core::iter::Map<_, _> { reads [], build typed };
            }
            r0 host scan = @host_scan as ::core::iter::Map<_, _> [];
            r1 canon = rows; r1 rows = @exists as ::cq_storage::Exists;
        }
        sequence { #sequence }
    })
    .unwrap()
}

fn rejected(program: &Program, rule: &str) {
    let error = common::check(program).unwrap_err().to_string();
    assert!(error.contains(rule), "expected {rule}, got {error}");
}

fn rewrite(source: &Program, target: &Program) -> syn::Result<()> {
    cq_lang_sequence::check_rewrite(
        &source.physical, &source.structures, &source.program,
        &target.physical, &target.structures, &target.program,
    )
}

#[test]
fn default_answer_stacks_are_accepted() {
    common::check(&join(quote! {
        r0 = rows r0; r1 = rows r1; r2 = flatten lookup r1 [a] r0;
        r3 = canon map r3 r2; __sequence_output = store r3; output count;
    }))
    .unwrap();
    common::check(&count(quote! {
        r0 = rows r0; r1 = store canon map r1 r0; r2 = group r2 r1;
        __sequence_output = store r2; output count;
    }))
    .unwrap();
}

#[test]
fn dropping_the_answer_canon_is_rejected() {
    let source = join(quote! {
        r0 = rows r0; r1 = rows r1; r2 = flatten lookup r1 [a] r0;
        r3 = canon map r3 r2; __sequence_output = store r3;
    });
    // E1/E3: the projection repeats `b` for every matching `a`.
    let target = join(quote! {
        r0 = rows r0; r1 = rows r1; r2 = flatten lookup r1 [a] r0;
        r3 = map r3 r2; __sequence_output = store r3;
    });
    rejected(&target, "BE-Output");
    assert!(rewrite(&source, &target).unwrap_err().to_string().contains("BE-Output"));
}

#[test]
fn the_output_must_denote_the_returned_result() {
    // E2: `r1` has the answer's columns but is not Physical's returned `r3`.
    rejected(&join(quote!(r1 = rows r1; __sequence_output = store r1;)), "BE-Output");
    rejected(
        &join(quote!(r0 = rows r0; r1 = rows r1; r2 = flatten lookup r1 [a] r0;)),
        "BE-Output",
    );
}

#[test]
fn an_unpublished_exists_canon_proves_no_group_input_uniqueness() {
    // E4/E5: without the Store, the `Exists` rows record is never built and
    // `canon` passes every witness through, so `count()` would count 2 for {7, 8}.
    rejected(
        &count(quote! {
            r0 = rows r0; r1 = canon map r1 r0; r2 = group r2 r1;
            __sequence_output = store r2;
        }),
        "BE-Group",
    );
}
