//! The full ddisasm extraction (`datalog_ddisasm_full`) instantiated with the
//! same GPU pipeline as the 23-rule `ddisasm-gpu` benchmark. Numeric columns
//! hold W31B word codes (`cq_word`); generated device callables decode, look
//! up and intern through the captured [`gpu_datalog_runtime::word::DeviceWords`]
//! handle of the evaluation's resident dictionary.
#![recursion_limit = "4096"]
#![allow(non_snake_case, unused_variables)]

pub mod engine {
    datalog_ddisasm_full::ddisasm_full_engine!(evaluate, ::gpu_datalog_runtime::word::DeviceWords, pipeline {
        incremental = ::cq_datalog::passes::incremental(driver(delta_first); factor_roots;);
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
        round = [::cq_gpu_datalog::bind_round(binding = 5, head_cursor)];
        print = ::cq_gpu_datalog::print_rounds;
    });
}
