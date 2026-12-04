//! Host-only: export the SF1/SF10 lineitem rows that `grouped_h01` uploads into the
//! per-build cache, so that test's GPU hold covers the oracle and the device run only.
use cq_gpu_sequence_runtime::Result;

#[path = "support/h01_inputs.rs"]
mod h01_inputs;

#[test]
fn h01_inputs_cached() -> Result<()> {
    for scale in [1, 10] {
        let start = std::time::Instant::now();
        let rows = h01_inputs::rows(scale)?;
        eprintln!("H01 SF{scale}: {} lineitem rows in {:.0} ms", rows.len(), start.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(())
}
