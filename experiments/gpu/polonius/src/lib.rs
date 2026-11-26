#![recursion_limit = "2048"]
#![allow(non_snake_case, unused_variables)]

// `record` only adds the plan dump (POLONIUS_PLAN_DUMP) and returns the Round unchanged.
// Every Polonius column is already a u32 id (rustc's interned facts), so the
// device receives the input codes directly and no dictionary is needed.
polonius_shared::polonius_engine!(run, pipeline {
    incremental = ::cq_datalog::passes::incremental(driver(delta_first););
    storage_rewrites = [::cq_datalog_canonical::canonical(ordered), ::cq_gpu_datalog::device_storage];
    cq = pipeline {
        physical = [::cq_gpu_sequence::capture_constants];
        structures = [::cq_gpu_datalog::bind_inputs, ::cq_gpu_sequence::bind_runs, ::cq_gpu_sequence::select_catalog];
        sequence = ::mini_linq::passes::sequence;
        decompose = [::cq_gpu_sequence::decompose, ::cq_sequence_rewrites::output(reserve_previous), ::cq_sequence_rewrites::roots(spread)];
        stage = ::cq_gpu_sequence::stage;
        grade = ::cq_gpu_sequence::machine_grade;
        print = ::cq_gpu_sequence::translate_arena;
    };
    terminals = [::cq_gpu_sequence::translate_arena => batch];
    round = [::cq_gpu_datalog::bind_round(binding = 5, head_cursor), ::polonius_plans::record(gpu)];
    print = ::cq_gpu_datalog::print_rounds;
});
