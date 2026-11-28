//! Host bindings crossing the GPU row/lookup boundary.
use std::collections::BTreeSet;

#[test]
fn generated_items_and_computed_keys_survive_device_lookups() {
    let limits = [(0u32,), (1,), (4,)];
    let keys = [(1u32,), (3,), (4,)];
    let blocked = [(2u32,)];
    let _pool = gpu_datalog_runtime::thread_pool().unwrap();
    let (inferred, typed) = cq_datalog::datalog! {
        pipeline {
            storage_rewrites = [::cq_gpu_datalog::device_storage];
            cq = pipeline {
                physical = [::cq_gpu_sequence::capture_constants];
                structures = [::cq_gpu_datalog::bind_inputs, ::cq_gpu_sequence::bind_runs];
                sequence = ::mini_linq::passes::sequence;
                stage = ::cq_gpu_sequence::stage;
                decompose = [::cq_gpu_sequence::decompose];
                grade = ::cq_gpu_sequence::machine_grade;
                print = ::cq_gpu_sequence::translate_arena;
            };
            terminals = [::cq_gpu_sequence::translate_arena => batch];
            round = [::cq_gpu_datalog::bind_round(binding = 5)];
            print = ::cq_gpu_datalog::print_rounds;
        }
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
