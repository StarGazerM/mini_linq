use cq_lang_ra as ra;
use cq_lang_vo::{self as vo,cq};
use cq_relational_lowering::{check,compile};

fn lower(q: cq::Program) -> (cq::Program, vo::Program, ra::Program, cq_relational_lowering::Steps) {
    let q = cq::normal::normalize(&q).unwrap();
    let vo = cq_order::compile(&q,&cq_order::Options::default()).unwrap();
    let (ra,table) = compile(&q,&vo).unwrap();
    check(&q,&vo,&ra,&table).unwrap();
    (q,vo,ra,table)
}
#[test]
fn membership_checks_raw_guard_and_summary_before_first_witness() {
    let (q,vo,mut p,table) = lower(syn::parse_quote! {
        struct Q; relation P(k:i32,p:i32); relation R(k:i32,s:i32,e:i32);
        answer(k) :- P(k,p), R(k,s,e), where s <= p, where e > p, if raw(e);
    });
    let read = p.plan.definitions.iter_mut().find_map(|d| if let ra::Operator::Bounded(r) = &mut d.operator {Some(r)} else {None}).unwrap();
    assert!(read.membership); assert_eq!(read.search.column,"s"); assert_eq!(read.summary.as_ref().unwrap().column,"e");
    assert!(read.predicates.iter().any(|p| p.residual && matches!(p.test,ra::ReadTest::Guard(_))));
    // Removing the summary affects no tuple or erased predicate. A semantic
    // equivalence check alone cannot detect this violation of VO ownership.
    read.summary = None;
    assert!(check(&q,&vo,&p,&table).unwrap_err().to_string().contains("RL-Bounded"));
}
#[test]
fn first_constant_read_names_preselected_right_without_parent_or_duplicate_test() {
    let (_,_,p,_) = lower(syn::parse_quote! {
        struct Q; relation R(x:i32); answer(x) :- R(x), where x >= 7, where x < 20;
    });
    let r = p.plan.definitions.iter().find_map(|d| if let ra::Operator::Bounded(r) = &d.operator {Some(r)} else {None}).unwrap();
    assert!(r.left.is_none()); assert!(r.input_result.is_none()); assert!(!r.membership);
    assert_eq!(r.search.bounds.len(),2);
    assert_eq!(r.predicates.len(),2);
    assert_eq!(r.predicates[0].result,r.predicates[1].result);
    assert!(r.predicates.iter().all(|p| p.result.is_some() && !p.residual && matches!(p.test,ra::ReadTest::Select(_))));
}

#[test]
fn two_unary_fields_feed_the_correlated_read_in_occurrence_order() {
    let (_,_,p,_) = lower(syn::parse_quote! {
        struct Q; relation P(k:i32,cap:i32); relation R(k:i32,x:i32,y:i32,z:i32);
        answer(z) :- P(k,cap), R(k,x,y,z), where y >= 2, where x < 5, where z < cap;
    });
    let mut reads = p.plan.definitions.iter().filter_map(|d| match &d.operator {
        ra::Operator::Bounded(b) => Some((&d.result,b)), _ => None,
    });
    let (first,y) = reads.next().unwrap();
    let (second,x) = reads.next().unwrap();
    let (_,z) = reads.next().unwrap();
    assert!(reads.next().is_none());
    assert_eq!(y.search.column,"y"); assert!(y.left.is_none());
    assert_eq!(x.search.column,"x"); assert!(x.left.is_none()); assert_eq!(&x.right,first);
    assert_eq!(z.search.column,"z"); assert!(z.left.is_some()); assert_eq!(&z.right,second);
    assert!(z.summary.is_none()); assert_eq!(z.predicates.len(),1);
}

#[test]
fn refused_recursive_order_keeps_original_join_and_filter() {
    let q: cq::Program = syn::parse_quote! {
        struct Q; relation P(k:i32,cap:i32); relation R(x:i32,k:i32);
        answer(x) :- P(k,cap), R(x,k), where x < cap;
    };
    let q = cq::normal::normalize(&q).unwrap();
    let mut vo = cq_order::compile(&q,&cq_order::Options::default()).unwrap();
    vo.valuation.ordering=Some(syn::parse_quote!(ordering(seed=true, delta=none, driver=WrittenOrder,
        permutation=[], shared_demand=none, origins=[R=recursive_r [x,k] [] true [[0,1]]])));
    cq_order::access::attach(&q,&mut vo).unwrap();
    let (p,table)=compile(&q,&vo).unwrap();
    check(&q,&vo,&p,&table).unwrap();
    assert!(!p.plan.definitions.iter().any(|d| matches!(d.operator,ra::Operator::Bounded(_))));
    assert!(p.plan.definitions.iter().any(|d| matches!(&d.operator,ra::Operator::Select(s)
        if s.condition.constraints.first() == Some(&syn::parse_quote!(x < cap)))));
}
