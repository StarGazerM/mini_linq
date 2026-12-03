use cq_lang_vo::{self as vo,cq};
use cq_order::{Heuristic,Options,Ranking,Split};
use quote::ToTokens;
use syn::parse::Parser;

fn plan(q: cq::Program,split:Split) -> (cq::Program,vo::Program) {
    let q = cq::normal::normalize(&q).unwrap();
    let p = cq_order::compile(&q,&Options { heuristic:Heuristic::Prefix(Ranking::Connected),split }).unwrap();
    vo::contract::check(&q,&p).unwrap();
    let copy = (|i: syn::parse::ParseStream| vo::Program::parse(i,&q)).parse2(p.to_token_stream()).unwrap();
    assert_eq!(p,copy);
    (q,p)
}
fn unary(p:&vo::Program)->Vec<(usize,&vo::access::Field)> {
    p.valuation.steps.iter().enumerate().filter_map(|(k,s)| if let vo::Step::Restrict(r,_) = s {r.ordered.as_ref().map(|a| (k,&a.search))} else {None}).collect()
}
#[test]
fn three_independent_fields_include_hidden_input_and_preserve_duplicate_source_ids() {
    let (q,p) = plan(syn::parse_quote! { struct Q; relation R(tag:i32,id:i32,ship:i32,qty:i32,cost:i32);
        answer(id) :- R(0,id,ship,qty,cost), where ship >= 3, where qty <= 9, where ship >= 3, where cost > 100; },Split::Fine);
    let fields = unary(&p);
    assert_eq!(fields.iter().map(|(_,f)| f.column).collect::<Vec<_>>(),[2,3,4]);
    let b = &fields[0].1.bounds; assert_eq!(b.len(),2); assert_ne!(b[0].source,b[1].source);
    assert!(p.valuation.steps.iter().any(|s| matches!(s,vo::Step::Atom(a,_) if a.columns.iter().any(|c| matches!(c,vo::Column::Dropped(_))))));
    assert!(p.valuation.steps.iter().all(|s| !matches!(s,vo::Step::Atom(a,_) if a.access.is_some())));
    for edit in [0,1,2,3] {
        let mut changed = p.clone();
        let vo::Step::Restrict(r,_) = &mut changed.valuation.steps[fields[0].0] else {unreachable!()};
        let f = &mut r.ordered.as_mut().unwrap().search;
        match edit { 0=>{ f.bounds.pop(); }, 1=> f.column=3, 2=> f.bounds[1].source=f.bounds[0].source, _=>f.bounds[0].exact=false }
        assert!(vo::contract::check(&q,&changed).unwrap_err().to_string().contains("VO-UnaryAccess"));
    }
}
#[test]
fn closed_restriction_and_correlated_read_have_distinct_sources() {
    let (_,p) = plan(syn::parse_quote! {struct Q; relation P(k:i32,cap:i32); relation R(k:i32,qty:i32,price:i32);
        answer(price) :- P(k,cap), R(k,qty,price), where qty > 0, where price < cap; },Split::Coarse);
    let local=unary(&p);assert_eq!(local[0].1.column,1);
    let read=p.valuation.steps.iter().find_map(|s| if let vo::Step::Atom(a,_) = s { a.access.as_deref() } else {None}).unwrap();
    assert_eq!(read.search.column,2); assert!(read.summary.is_none()); assert!(read.residual.is_empty());
    assert_ne!(read.search.bounds[0].source,local[0].1.bounds[0].source);
}
#[test]
fn non_window_conjunct_cannot_disappear_from_a_unary_filter() {
    let (_,p) = plan(syn::parse_quote! {struct Q; relation R(x:i32); answer(x) :- R(x), where x > 1, where x != 3;},Split::Coarse);
    assert!(unary(&p).is_empty());
}
