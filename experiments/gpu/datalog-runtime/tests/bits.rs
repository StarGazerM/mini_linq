//! CUDA runs every `Bits` function, plus the native rule operators `<< >> & | ^`,
//! on edge and pseudo-random operands; each result must equal the CPU oracle's.
//! One kernel per function, so each function's SASS is isolated (R11Bits.md).
use cuda_core::LaunchConfig1D;
use gpu_datalog_runtime::{Bits, Buffer, Pool};

#[cuda_host::cuda_module]
mod kernels {
    use gpu_datalog_runtime::Bits;
    use cuda_device::{kernel, launch_bounds, launch_contract, thread};

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_ql_bit_and(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::ql_bit_and(a as i32, b as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_ql_bit_or(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::ql_bit_or(a as i32, b as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_ql_bit_xor(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::ql_bit_xor(a as i32, b as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_ql_bit_not(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::ql_bit_not(a as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_ql_bit_shift_left(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::ql_bit_shift_left(a as i32, b as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_ql_bit_shift_right(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::ql_bit_shift_right(a as i32, b as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_ql_bit_shift_right_signed(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::ql_bit_shift_right_signed(a as i32, b as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_band_n(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_band_n(a as i64, b as i64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bor_n(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bor_n(a as i64, b as i64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bxor_n(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bxor_n(a as i64, b as i64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bshl_n(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bshl_n(a as i64, b as i64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bshr_n(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bshr_n(a as i64, b as i64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bshru_n(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bshru_n(a as i64, b as i64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_land_n(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_land_n(a as i64, b as i64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_lor_n(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_lor_n(a as i64, b as i64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_lxor_n(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_lxor_n(a as i64, b as i64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bnot_n(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bnot_n(a as i64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_lnot_n(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_lnot_n(a as i64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_band_u(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_band_u(a as u64, b as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bor_u(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bor_u(a as u64, b as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bxor_u(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bxor_u(a as u64, b as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bshl_u(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bshl_u(a as u64, b as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bshr_u(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bshr_u(a as u64, b as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bshru_u(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bshru_u(a as u64, b as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_land_u(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_land_u(a as u64, b as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_lor_u(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_lor_u(a as u64, b as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_lxor_u(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_lxor_u(a as u64, b as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_bnot_u(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_bnot_u(a as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_souffle_lnot_u(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::souffle_lnot_u(a as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_popc32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::popc32(a as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_clz32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::clz32(a as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_ctz32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::ctz32(a as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_parity32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::parity32(a as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_brev32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::brev32(a as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_bswap32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::bswap32(a as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_rotl32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::rotl32(a as u32, b as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_rotr32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::rotr32(a as u32, b as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_extract32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::extract32(a as u32, b as u32, c as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_extract_signed32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::extract_signed32(a as i32, b as u32, c as u32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_insert32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::insert32(a as u32, d as u32, b as u32, c as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_popc64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::popc64(a as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_clz64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::clz64(a as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_ctz64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::ctz64(a as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_parity64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::parity64(a as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_brev64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::brev64(a as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_bswap64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::bswap64(a as u64)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_rotl64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::rotl64(a as u64, b as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_rotr64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::rotr64(a as u64, b as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_extract64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::extract64(a as u64, b as u32, c as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_extract_signed64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::extract_signed64(a as i64, b as u32, c as u32)) as u64 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_insert64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write((Bits::insert64(a as u64, d as u64, b as u32, c as u32)) as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_shl_i32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as i32) << (b as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_shr_i32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as i32) >> (b as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_and_i32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as i32) & (b as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_or_i32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as i32) | (b as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_xor_i32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as i32) ^ (b as i32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_shl_u32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as u32) << (b as u32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_shr_u32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as u32) >> (b as u32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_and_u32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as u32) & (b as u32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_or_u32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as u32) | (b as u32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_xor_u32(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as u32) ^ (b as u32)) as u32 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_shl_i64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as i64) << (b as i64)) as u64 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_shr_i64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as i64) >> (b as i64)) as u64 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_and_i64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as i64) & (b as i64)) as u64 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_or_i64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as i64) | (b as i64)) as u64 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_xor_i64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as i64) ^ (b as i64)) as u64 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_shl_u64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as u64) << (b as u64)) as u64 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_shr_u64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as u64) >> (b as u64)) as u64 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_and_u64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as u64) & (b as u64)) as u64 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_or_u64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as u64) | (b as u64)) as u64 as u64); }
        }
    }

    #[kernel]
    #[launch_bounds(64)]
    #[launch_contract(domain = 1, block = (64, 1, 1))]
    pub unsafe fn bits_native_xor_u64(cases: *const [u64; 4], out: *mut u64, len: usize) {
        let i = thread::index_1d().get() as usize;
        if i < len {
            let [a, b, c, d] = unsafe { cases.add(i).read() };
            let _ = (a, b, c, d);
            unsafe { out.add(i).write(((a as u64) ^ (b as u64)) as u64 as u64); }
        }
    }
}

type Host = fn(u64, u64, u64, u64) -> u64;

#[allow(clippy::type_complexity)]
fn cases() -> Vec<[u64; 4]> {
    let mut values = vec![0u64, 1, 2, 7, 0xff, 0x8000_0000, 0x7fff_ffff, 0xffff_ffff, 0x1_0000_0000,
        0x0123_4567_89ab_cdef, 1 << 63, u64::MAX >> 1, u64::MAX, (-8i64) as u64, (-33i64) as u64];
    let mut s = 0x2545_f491_4f6c_dd1du64;
    for _ in 0..49 { s ^= s << 13; s ^= s >> 7; s ^= s << 17; values.push(s); }
    let counts: Vec<u64> = (0..=70).chain([127, 128, 255, 256]).map(|c| c as u64)
        .chain([-1i64, -4, -31, -32, -33, -63, -64, -65, i32::MIN as i64, i64::MIN].map(|c| c as u64))
        .chain([u32::MAX as u64]).collect();
    let mut cases = Vec::new();
    for (i, &a) in values.iter().enumerate() {
        for (j, &b) in counts.iter().enumerate() {
            let c = counts[(i * 7 + j * 3) % counts.len()];
            cases.push([a, b, c, values[(i + j) % values.len()]]);
        }
    }
    cases
}
#[test]
fn device_results_equal_the_cpu_oracle() -> gpu_datalog_runtime::Result<()> {
    let pool = Pool::new(0, 1 << 20, 16 << 20)?;
    let host = cases();
    let n = host.len();
    let input = Buffer::from_host(pool.clone(), &host)?;
    let output = Buffer::<u64>::zeroed(pool.clone(), n)?;
    let module = unsafe { kernels::load(pool.context())? };
    let config = LaunchConfig1D::new(n.div_ceil(64) as u32, 64, 0);
    let mut checked = 0;
    macro_rules! check {
        ($prepare:ident, $kernel:ident, $host:expr) => {{
            let launch = module.$prepare(config)?;
            unsafe { module.$kernel(pool.stream(), &launch, input.ptr(), output.ptr(), n)?; }
            let reference: Host = $host;
            for (case, actual) in host.iter().zip(output.to_host()?) {
                let [a, b, c, d] = *case;
                assert_eq!(actual, reference(a, b, c, d), "{} {case:x?}", stringify!($kernel));
            }
            checked += 1;
        }};
    }
    check!(prepare_bits_ql_bit_and, bits_ql_bit_and, |a, b, c, d| { let _ = (a, b, c, d); (Bits::ql_bit_and(a as i32, b as i32)) as u32 as u64 });
    check!(prepare_bits_ql_bit_or, bits_ql_bit_or, |a, b, c, d| { let _ = (a, b, c, d); (Bits::ql_bit_or(a as i32, b as i32)) as u32 as u64 });
    check!(prepare_bits_ql_bit_xor, bits_ql_bit_xor, |a, b, c, d| { let _ = (a, b, c, d); (Bits::ql_bit_xor(a as i32, b as i32)) as u32 as u64 });
    check!(prepare_bits_ql_bit_not, bits_ql_bit_not, |a, b, c, d| { let _ = (a, b, c, d); (Bits::ql_bit_not(a as i32)) as u32 as u64 });
    check!(prepare_bits_ql_bit_shift_left, bits_ql_bit_shift_left, |a, b, c, d| { let _ = (a, b, c, d); (Bits::ql_bit_shift_left(a as i32, b as i32)) as u32 as u64 });
    check!(prepare_bits_ql_bit_shift_right, bits_ql_bit_shift_right, |a, b, c, d| { let _ = (a, b, c, d); (Bits::ql_bit_shift_right(a as i32, b as i32)) as u32 as u64 });
    check!(prepare_bits_ql_bit_shift_right_signed, bits_ql_bit_shift_right_signed, |a, b, c, d| { let _ = (a, b, c, d); (Bits::ql_bit_shift_right_signed(a as i32, b as i32)) as u32 as u64 });
    check!(prepare_bits_souffle_band_n, bits_souffle_band_n, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_band_n(a as i64, b as i64)) as u64 });
    check!(prepare_bits_souffle_bor_n, bits_souffle_bor_n, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bor_n(a as i64, b as i64)) as u64 });
    check!(prepare_bits_souffle_bxor_n, bits_souffle_bxor_n, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bxor_n(a as i64, b as i64)) as u64 });
    check!(prepare_bits_souffle_bshl_n, bits_souffle_bshl_n, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bshl_n(a as i64, b as i64)) as u64 });
    check!(prepare_bits_souffle_bshr_n, bits_souffle_bshr_n, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bshr_n(a as i64, b as i64)) as u64 });
    check!(prepare_bits_souffle_bshru_n, bits_souffle_bshru_n, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bshru_n(a as i64, b as i64)) as u64 });
    check!(prepare_bits_souffle_land_n, bits_souffle_land_n, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_land_n(a as i64, b as i64)) as u64 });
    check!(prepare_bits_souffle_lor_n, bits_souffle_lor_n, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_lor_n(a as i64, b as i64)) as u64 });
    check!(prepare_bits_souffle_lxor_n, bits_souffle_lxor_n, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_lxor_n(a as i64, b as i64)) as u64 });
    check!(prepare_bits_souffle_bnot_n, bits_souffle_bnot_n, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bnot_n(a as i64)) as u64 });
    check!(prepare_bits_souffle_lnot_n, bits_souffle_lnot_n, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_lnot_n(a as i64)) as u64 });
    check!(prepare_bits_souffle_band_u, bits_souffle_band_u, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_band_u(a as u64, b as u64)) as u64 });
    check!(prepare_bits_souffle_bor_u, bits_souffle_bor_u, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bor_u(a as u64, b as u64)) as u64 });
    check!(prepare_bits_souffle_bxor_u, bits_souffle_bxor_u, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bxor_u(a as u64, b as u64)) as u64 });
    check!(prepare_bits_souffle_bshl_u, bits_souffle_bshl_u, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bshl_u(a as u64, b as u64)) as u64 });
    check!(prepare_bits_souffle_bshr_u, bits_souffle_bshr_u, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bshr_u(a as u64, b as u64)) as u64 });
    check!(prepare_bits_souffle_bshru_u, bits_souffle_bshru_u, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bshru_u(a as u64, b as u64)) as u64 });
    check!(prepare_bits_souffle_land_u, bits_souffle_land_u, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_land_u(a as u64, b as u64)) as u64 });
    check!(prepare_bits_souffle_lor_u, bits_souffle_lor_u, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_lor_u(a as u64, b as u64)) as u64 });
    check!(prepare_bits_souffle_lxor_u, bits_souffle_lxor_u, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_lxor_u(a as u64, b as u64)) as u64 });
    check!(prepare_bits_souffle_bnot_u, bits_souffle_bnot_u, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_bnot_u(a as u64)) as u64 });
    check!(prepare_bits_souffle_lnot_u, bits_souffle_lnot_u, |a, b, c, d| { let _ = (a, b, c, d); (Bits::souffle_lnot_u(a as u64)) as u64 });
    check!(prepare_bits_popc32, bits_popc32, |a, b, c, d| { let _ = (a, b, c, d); (Bits::popc32(a as u32)) as u64 });
    check!(prepare_bits_clz32, bits_clz32, |a, b, c, d| { let _ = (a, b, c, d); (Bits::clz32(a as u32)) as u64 });
    check!(prepare_bits_ctz32, bits_ctz32, |a, b, c, d| { let _ = (a, b, c, d); (Bits::ctz32(a as u32)) as u64 });
    check!(prepare_bits_parity32, bits_parity32, |a, b, c, d| { let _ = (a, b, c, d); (Bits::parity32(a as u32)) as u64 });
    check!(prepare_bits_brev32, bits_brev32, |a, b, c, d| { let _ = (a, b, c, d); (Bits::brev32(a as u32)) as u64 });
    check!(prepare_bits_bswap32, bits_bswap32, |a, b, c, d| { let _ = (a, b, c, d); (Bits::bswap32(a as u32)) as u64 });
    check!(prepare_bits_rotl32, bits_rotl32, |a, b, c, d| { let _ = (a, b, c, d); (Bits::rotl32(a as u32, b as u32)) as u64 });
    check!(prepare_bits_rotr32, bits_rotr32, |a, b, c, d| { let _ = (a, b, c, d); (Bits::rotr32(a as u32, b as u32)) as u64 });
    check!(prepare_bits_extract32, bits_extract32, |a, b, c, d| { let _ = (a, b, c, d); (Bits::extract32(a as u32, b as u32, c as u32)) as u64 });
    check!(prepare_bits_extract_signed32, bits_extract_signed32, |a, b, c, d| { let _ = (a, b, c, d); (Bits::extract_signed32(a as i32, b as u32, c as u32)) as u32 as u64 });
    check!(prepare_bits_insert32, bits_insert32, |a, b, c, d| { let _ = (a, b, c, d); (Bits::insert32(a as u32, d as u32, b as u32, c as u32)) as u64 });
    check!(prepare_bits_popc64, bits_popc64, |a, b, c, d| { let _ = (a, b, c, d); (Bits::popc64(a as u64)) as u64 });
    check!(prepare_bits_clz64, bits_clz64, |a, b, c, d| { let _ = (a, b, c, d); (Bits::clz64(a as u64)) as u64 });
    check!(prepare_bits_ctz64, bits_ctz64, |a, b, c, d| { let _ = (a, b, c, d); (Bits::ctz64(a as u64)) as u64 });
    check!(prepare_bits_parity64, bits_parity64, |a, b, c, d| { let _ = (a, b, c, d); (Bits::parity64(a as u64)) as u64 });
    check!(prepare_bits_brev64, bits_brev64, |a, b, c, d| { let _ = (a, b, c, d); (Bits::brev64(a as u64)) as u64 });
    check!(prepare_bits_bswap64, bits_bswap64, |a, b, c, d| { let _ = (a, b, c, d); (Bits::bswap64(a as u64)) as u64 });
    check!(prepare_bits_rotl64, bits_rotl64, |a, b, c, d| { let _ = (a, b, c, d); (Bits::rotl64(a as u64, b as u32)) as u64 });
    check!(prepare_bits_rotr64, bits_rotr64, |a, b, c, d| { let _ = (a, b, c, d); (Bits::rotr64(a as u64, b as u32)) as u64 });
    check!(prepare_bits_extract64, bits_extract64, |a, b, c, d| { let _ = (a, b, c, d); (Bits::extract64(a as u64, b as u32, c as u32)) as u64 });
    check!(prepare_bits_extract_signed64, bits_extract_signed64, |a, b, c, d| { let _ = (a, b, c, d); (Bits::extract_signed64(a as i64, b as u32, c as u32)) as u64 as u64 });
    check!(prepare_bits_insert64, bits_insert64, |a, b, c, d| { let _ = (a, b, c, d); (Bits::insert64(a as u64, d as u64, b as u32, c as u32)) as u64 });
    check!(prepare_bits_native_shl_i32, bits_native_shl_i32, |a, b, c, d| { let _ = (a, b, c, d); ((a as i32).wrapping_shl(b as u32)) as u32 as u64 });
    check!(prepare_bits_native_shr_i32, bits_native_shr_i32, |a, b, c, d| { let _ = (a, b, c, d); ((a as i32).wrapping_shr(b as u32)) as u32 as u64 });
    check!(prepare_bits_native_and_i32, bits_native_and_i32, |a, b, c, d| { let _ = (a, b, c, d); ((a as i32) & (b as i32)) as u32 as u64 });
    check!(prepare_bits_native_or_i32, bits_native_or_i32, |a, b, c, d| { let _ = (a, b, c, d); ((a as i32) | (b as i32)) as u32 as u64 });
    check!(prepare_bits_native_xor_i32, bits_native_xor_i32, |a, b, c, d| { let _ = (a, b, c, d); ((a as i32) ^ (b as i32)) as u32 as u64 });
    check!(prepare_bits_native_shl_u32, bits_native_shl_u32, |a, b, c, d| { let _ = (a, b, c, d); ((a as u32).wrapping_shl(b as u32)) as u32 as u64 });
    check!(prepare_bits_native_shr_u32, bits_native_shr_u32, |a, b, c, d| { let _ = (a, b, c, d); ((a as u32).wrapping_shr(b as u32)) as u32 as u64 });
    check!(prepare_bits_native_and_u32, bits_native_and_u32, |a, b, c, d| { let _ = (a, b, c, d); ((a as u32) & (b as u32)) as u32 as u64 });
    check!(prepare_bits_native_or_u32, bits_native_or_u32, |a, b, c, d| { let _ = (a, b, c, d); ((a as u32) | (b as u32)) as u32 as u64 });
    check!(prepare_bits_native_xor_u32, bits_native_xor_u32, |a, b, c, d| { let _ = (a, b, c, d); ((a as u32) ^ (b as u32)) as u32 as u64 });
    check!(prepare_bits_native_shl_i64, bits_native_shl_i64, |a, b, c, d| { let _ = (a, b, c, d); ((a as i64).wrapping_shl(b as u32)) as u64 as u64 });
    check!(prepare_bits_native_shr_i64, bits_native_shr_i64, |a, b, c, d| { let _ = (a, b, c, d); ((a as i64).wrapping_shr(b as u32)) as u64 as u64 });
    check!(prepare_bits_native_and_i64, bits_native_and_i64, |a, b, c, d| { let _ = (a, b, c, d); ((a as i64) & (b as i64)) as u64 as u64 });
    check!(prepare_bits_native_or_i64, bits_native_or_i64, |a, b, c, d| { let _ = (a, b, c, d); ((a as i64) | (b as i64)) as u64 as u64 });
    check!(prepare_bits_native_xor_i64, bits_native_xor_i64, |a, b, c, d| { let _ = (a, b, c, d); ((a as i64) ^ (b as i64)) as u64 as u64 });
    check!(prepare_bits_native_shl_u64, bits_native_shl_u64, |a, b, c, d| { let _ = (a, b, c, d); ((a as u64).wrapping_shl(b as u32)) as u64 as u64 });
    check!(prepare_bits_native_shr_u64, bits_native_shr_u64, |a, b, c, d| { let _ = (a, b, c, d); ((a as u64).wrapping_shr(b as u32)) as u64 as u64 });
    check!(prepare_bits_native_and_u64, bits_native_and_u64, |a, b, c, d| { let _ = (a, b, c, d); ((a as u64) & (b as u64)) as u64 as u64 });
    check!(prepare_bits_native_or_u64, bits_native_or_u64, |a, b, c, d| { let _ = (a, b, c, d); ((a as u64) | (b as u64)) as u64 as u64 });
    check!(prepare_bits_native_xor_u64, bits_native_xor_u64, |a, b, c, d| { let _ = (a, b, c, d); ((a as u64) ^ (b as u64)) as u64 as u64 });
    assert_eq!(checked, 71);
    Ok(())
}
