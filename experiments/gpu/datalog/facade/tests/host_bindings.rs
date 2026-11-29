//! A generated iterator that must execute on the host has no GPU Datalog
//! lowering. Keep the CPU engine as the semantic oracle for both forms.
use std::collections::BTreeSet;

#[test]
fn cpu_generators_and_computed_keys_preserve_their_meaning() {
    let limits = [(0u32,), (1,), (4,)];
    let keys = [(1u32,), (3,), (4,)];
    let blocked = [(2u32,)];
    let (inferred, typed) = cq_datalog::datalog! {
        struct HostBindings;
        relation Limit(n:u32) = (&limits);
        relation Key(k:u32) = (&keys);
        relation Blocked(k:u32) = (&blocked);
        relation Inferred(n:u32, k:u32);
        relation Typed(n:u32, k:u32);
        output Inferred, Typed;
        Inferred(*n, *key) :- Limit(n), for x in 0..*n, Key(x), let key = *x + 1, Key(key);
        Typed(*n, *key) :- Limit(n), for x: u32 in 0..*n, let key: u32 = *x + 1, !Blocked(key);
    };
    assert_eq!(inferred.collect::<BTreeSet<_>>(), BTreeSet::from([(4, 4)]));
    assert_eq!(typed.collect::<BTreeSet<_>>(), BTreeSet::from([(1, 1), (4, 1), (4, 3), (4, 4)]));
}
