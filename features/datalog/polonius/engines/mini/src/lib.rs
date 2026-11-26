#![recursion_limit = "1024"]
// `record` only adds the plan dump (POLONIUS_PLAN_DUMP); the Round is unchanged.

// The default CPU pipeline: semi-naive variants keep written order.
polonius_shared::polonius_engine!(run, pipeline {
    round = [::polonius_plans::record(mini)];
});

// The same pipeline with the GPU benchmarks' target-independent advice
// `driver(delta_first)`: each recursive variant leads with its delta.
polonius_shared::polonius_engine!(run_delta_first, pipeline {
    incremental = ::cq_datalog::passes::incremental(driver(delta_first););
    round = [::polonius_plans::record(mini_delta_first)];
});
