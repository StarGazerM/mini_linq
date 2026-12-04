//! A mutation is rejected at VO, before RA can erase the decision.
use cq_lang_cq as cq;
use cq_lang_vo::{self as vo, access::Access};
use cq_order::{Heuristic, Options, Ranking, Split};
use quote::{quote, ToTokens};
use syn::parse::Parser;

fn plan(source: cq::Program) -> (cq::Program, vo::Program) {
    let cq = cq::normal::normalize(&source).unwrap();
    let p = cq_order::compile(&cq, &Options { heuristic: Heuristic::Prefix(Ranking::Connected), split: Split::Coarse }).unwrap();
    vo::contract::check(&cq, &p).unwrap();
    let parsed = (|i: syn::parse::ParseStream| vo::Program::parse(i,&cq)).parse2(p.to_token_stream()).unwrap();
    assert_eq!(parsed,p);
    (cq,p)
}
fn access(p: &mut vo::Program) -> &mut Access {
    p.valuation.steps.iter_mut().find_map(|step| match step { vo::Step::Atom(r,_) if r.relation == "R" => r.access.as_deref_mut(), _ => None }).unwrap()
}
fn rejects(cq: &cq::Program, p: &vo::Program, edit: impl FnOnce(&mut Access)) {
    let mut changed = p.clone(); edit(access(&mut changed));
    assert!(vo::contract::check(cq, &changed).unwrap_err().to_string().contains("VO-Access"));
}
#[test]
fn stab_rechecks_lossy_source_and_returns_only_live_columns() {
    let (cq, mut p) = plan(syn::parse_quote! {struct Q; relation P(k:i32,p:i32); relation R(k:i32,e:i32,s:i32); answer(k) :- P(k,p), R(k,e,s), where p < e, where s <= p;});
    let a = access(&mut p);
    assert_eq!(a.key, [0]);
    assert_eq!(a.search.column,2); // start, despite reversed declaration and constraint order
    let s = a.summary.as_ref().unwrap();
    assert_eq!(s.column,1); assert_eq!(a.residual,[s.bounds[0].source]); assert!(a.membership);
    rejects(&cq, &p, |a| a.residual.clear());
    rejects(&cq, &p, |a| a.summary.as_mut().unwrap().bounds[0].exact = true);
    rejects(&cq, &p, |a| a.search.bounds[0].source = a.summary.as_ref().unwrap().bounds[0].source);
    rejects(&cq, &p, |a| a.search.bounds[0].term = syn::parse_quote!(e));
    rejects(&cq, &p, |a| a.search.column = 0);
    let (cq,p) = plan(syn::parse_quote! {struct Q; relation P(k:i32,p:i32); relation R(k:i32,e:i32,s:i32); answer(s) :- P(k,p), R(k,e,s), where s <= p, where p < e;});
    rejects(&cq, &p, |a| a.membership = true);
}
#[test]
fn an_occurrence_key_is_not_a_parent_only_endpoint() {
    let (cq, mut p) = plan(syn::parse_quote! {
        struct Q; relation P(k:i32,p:i32); relation R(k:i32,s:i32);
        answer(s) :- P(k,p), R(k,s), where s <= p, where s > k;
    });
    let a = access(&mut p);
    let [bound] = &a.search.bounds[..] else { panic!("the shared key cannot tighten the window") };
    assert_eq!(bound.term, syn::parse_quote!(p));
    let [source] = a.residual[..] else { panic!("the key comparison must survive") };
    let mut invalid = bound.clone();
    invalid.source = source;
    invalid.op = syn::parse_quote!(>);
    invalid.term = syn::parse_quote!(k);
    a.search.bounds.push(invalid);
    a.residual.clear();
    assert!(vo::contract::check(&cq, &p).unwrap_err().to_string().contains("absent from the right heading"));
}

#[test]
fn duplicate_bounds_name_distinct_sources_after_reduction_insertion() {
    let (cq,mut p) = plan(syn::parse_quote! {struct Q; relation P(k:i32,p:i32); relation R(k:i32,s:i32); answer(s) :- P(k,p), R(k,s), where s <= p, where s <= p;});
    let a = access(&mut p);
    assert_ne!(a.search.bounds[0].source, a.search.bounds[1].source);
    assert!(a.residual.is_empty());
    rejects(&cq,&p, |a| a.search.bounds[1].source = a.search.bounds[0].source);
    let reduction = (|i: syn::parse::ParseStream| vo::Program::parse(i,&cq)).parse2(quote! { valuation { reduce R@1 with P@0(k,_); } }).unwrap().valuation.steps.remove(0);
    p.valuation.steps.insert(0,reduction);
    vo::contract::check(&cq,&p).unwrap();
}
#[test]
fn ready_range_connects_a_read_ahead_of_cross_product() {
    let (_,p) = plan(syn::parse_quote! {struct Q; relation P(p:i32); relation Cross(z:i32); relation R(x:i32); answer(x,z) :- P(p), Cross(z), R(x), where x < p;});
    let atoms: Vec<_> = p.valuation.steps.iter().filter_map(|s| if let vo::Step::Atom(r,_) = s {Some(r.relation.to_string())} else {None}).collect();
    assert_eq!(atoms,["P","R","Cross"]);
}
#[test]
fn new_recursive_order_needs_evidence_but_existing_order_does_not() {
    let (cq,mut p) = plan(syn::parse_quote! {struct Q; relation P(k:i32,p:i32); relation R(s:i32,k:i32); answer(s) :- P(k,p), R(s,k), where s < p;});
    p.valuation.ordering = Some(syn::parse_quote!(ordering(seed = true, delta = none, driver = WrittenOrder, permutation = [], shared_demand = none, origins = [R = recursive_r [s,k] [] true [[0,1]]])));
    cq_order::access::attach(&cq,&mut p).unwrap();
    let a = access(&mut p); assert!(a.refused); assert_eq!(a.residual, [a.search.bounds[0].source]);
    vo::contract::check(&cq,&p).unwrap();
    rejects(&cq,&p, |a| a.refused = false);
    p.valuation.ordering.as_mut().unwrap().origins[0].orders.push(vec![1,0]);
    cq_order::access::attach(&cq,&mut p).unwrap();
    let a = access(&mut p); assert!(!a.refused); assert!(a.residual.is_empty());
    vo::contract::check(&cq,&p).unwrap();
    p.valuation.ordering.as_mut().unwrap().origins[0].unordered.push(0);
    assert!(vo::contract::check(&cq,&p).unwrap_err().to_string().contains("order realization"));
}
