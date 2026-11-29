//! CUDA executes the same typed operators as the CPU test. The dedicated
//! `ql_float_mul_then_add` kernel also isolates the non-contraction PTX gate.
#[path = "../../../../io/cq-load/tests/float_oracle/mod.rs"]
mod float_oracle;
use cuda_core::{DeviceCopy, LaunchConfig1D};
use float_oracle::Probe;
use gpu_datalog_runtime::{Buffer, Pool};

// SAFETY: repr(C), only an initialized repr(u64) discriminator, three
// transparent u64 carriers, and an i64. No Rust-owned host pointer is copied.
unsafe impl DeviceCopy for Probe {}

#[cuda_host::cuda_module]
mod kernels {
    use super::Probe;
    use cuda_device::{kernel, launch_bounds, launch_contract, thread};

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn ql_float_probes(cases: *const Probe, out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            unsafe { out.add(i).write(cases.add(i).read().observe()); }
        }
    }

    #[kernel]
    #[launch_bounds(1)]
    #[launch_contract(domain = 1, block = (1, 1, 1))]
    pub unsafe fn ql_float_mul_then_add(input: *const Probe, out: *mut u64) {
        let p = unsafe { input.read() };
        let result = p.a * p.b + p.c;
        unsafe { out.write(result.to_f64().to_bits()); }
    }
}

#[test]
fn bit_exact_device_probes() -> gpu_datalog_runtime::Result<()> {
    let pool = Pool::new(0, 1 << 20, 16 << 20)?;
    let cases = float_oracle::cases();
    let host: Vec<_> = cases.iter().map(|&(_, probe, _)| probe).collect();
    let input = Buffer::from_host(pool.clone(), &host)?;
    let output = Buffer::<u64>::zeroed(pool.clone(), host.len())?;
    let module = unsafe { kernels::load(pool.context())? };
    let launch = module.prepare_ql_float_probes(LaunchConfig1D::new(host.len().div_ceil(64) as u32, 64, 0))?;
    unsafe { module.ql_float_probes(pool.stream(), &launch, input.ptr(), output.ptr(), host.len())?; }
    for ((id, probe, expected), actual) in cases.iter().zip(output.to_host()?) {
        assert_eq!(actual, *expected, "probe {id}: {probe:?}");
    }
    let i = cases.iter().position(|case| case.0 == "contraction").unwrap();
    let launch = module.prepare_ql_float_mul_then_add(LaunchConfig1D::new(1, 1, 0))?;
    unsafe { module.ql_float_mul_then_add(pool.stream(), &launch, input.ptr().add(i), output.ptr())?; }
    assert_eq!(output.to_host_prefix(1)?[0], cases[i].2);
    Ok(())
}
