//! GPU-resident packed Datalog tuples and immutable full-key radix sets.
//! All device work uses an explicitly ordered [`Pool`] stream.
//! [`RadixLayout`] retains typed immutable radix snapshots and field metadata.
//! [`CandidateArena`] leases packed output lanes to Sequence terminals.
//! [`EpochCut`] checks a publication's shared and private candidate counts in one
//! readback; [`CandidateBatch`] retains the initialized lanes and input owners
//! without a candidate-row download. Signed packing preserves numeric order.
//! [`DeviceRadixRun`] is the occurrence-preserving grouped index engine;
//! [`RadixLayout`] is its typed relational view over one immutable publication.
pub mod arena;
pub mod capture;
pub mod interval;
pub mod layout;
pub mod pack;
mod pair_bitmap;
#[cfg(feature = "packed-radix")]
pub mod packed_run;
pub mod phases;
mod publish;
pub mod radix_run;
mod runs;
pub mod shared_prefix;
mod stats;
pub mod sweep;
pub mod union_project;
pub mod word;
pub use arena::{concatenate_batches, CandidateArena, CandidateBatch, CandidateLease, EpochCut, EpochMember, Lanes};
/// Bit operations with exact QL/Soufflé semantics; the CPU engine runs the same functions.
pub use cq_bits as bits;
pub use cq_bits::Bits;
pub use gpu_device_columns::{Buffer, Pool};
pub use layout::{encode_scalar, PackedField, Scalar, ScalarTuple};
pub use pack::{Column, PackedRow, Packing, Word};
pub use publish::OutputStaging;
pub use radix_run::{
    DeviceItemColumns, DeviceRadixRun, ItemColumn, OffsetWord, RadixItemsView, RadixKeysView,
    RadixLayout, RadixLayoutView, RadixMatch, RadixMatches, RadixRunParams, RadixSnapshot,
    SourceItemColumns, SourceLane,
};
pub use runs::{AdmissionCounts, AdmissionSnapshot, PendingAdmission, SortedBatch};
pub use stats::{
    readback_count, record_readback, release_at_stratum_boundary, reset_work_counters,
    profile_enter, profile_report, profiling, trace_kernels, trace_memory, trace_work,
    work_counters, MemoryUse, SortWork, WorkCounters,
};
pub type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

/// Host-side bijection between logical symbols and their device integer codes.
///
/// Codes must be stable for an execution, preserve equality, and decode back to
/// the original logical value. Device kernels never receive `T` or invoke this
/// codec: uploads and captured constants call `code`, downloads call `decode`.
/// Numeric 64-bit words use the other codec, [`word`] (`cq_word` W31B): the
/// program's columns hold the `u32`/`i32` codes themselves (an identity
/// representation to the engine), and device callables decode, look up and
/// intern explicitly through a captured [`word::DeviceWords`] handle.
pub trait SymbolCodec<T> {
    fn code(value: &T) -> u32;
    // DECODE P: datalog print output reconstruction invokes this inverse for final host answer rows.
    fn decode(code: u32) -> T;
}

/// Type-only layout metadata for a logical column stored as a `u32` code.
pub struct Symbol<T, C>(std::marker::PhantomData<fn() -> (T, C)>);

thread_local! {
    static THREAD_POOL: std::cell::RefCell<Option<std::sync::Arc<Pool>>> =
        const { std::cell::RefCell::new(None) };
}

/// The calling thread's device-0 pool, created on first use and reused by
/// every later program on this thread. The runtime's thread-local scratch and
/// module caches retain their pool; one pool per program would keep each
/// finished program's peak reservation alive in those caches. Creating it also
/// loads the sweep closure's kernels when the executable links a swept program
/// (`sweep::preload`), a one-time cost.
pub fn thread_pool() -> Result<std::sync::Arc<Pool>> {
    THREAD_POOL.with(|slot| {
        if let Some(pool) = slot.borrow().as_ref() {
            return Ok(pool.clone());
        }
        let pool = Pool::new(0, 0, 0)?;
        sweep::preload(&pool)?;
        *slot.borrow_mut() = Some(pool.clone());
        Ok(pool)
    })
}

#[cfg(test)]
mod symbol_tests {
    use super::SymbolCodec;

    struct Text;
    impl SymbolCodec<String> for Text {
        fn code(value: &String) -> u32 {
            match value.as_str() {
                "" => 0,
                "first" => 1,
                "last" => u32::MAX,
                _ => panic!("unknown test symbol"),
            }
        }

        // DECODE P: diagnostic Text codec exposes logical strings for round-trip assertions.
        fn decode(code: u32) -> String {
            match code {
                0 => String::new(),
                1 => "first".to_owned(),
                u32::MAX => "last".to_owned(),
                _ => panic!("unknown test code"),
            }
        }
    }

    #[test]
    fn codecs_restore_owned_logical_values_across_the_full_code_domain() {
        for value in ["", "first", "last"] {
            let logical = value.to_owned();
            // DECODE P: diagnostic direct symbol round trip publishes its reconstructed String.
            assert_eq!(Text::decode(Text::code(&logical)), logical);
        }
        assert_eq!(Text::code(&"last".to_owned()), u32::MAX);
        type TextScalar = super::Symbol<String, Text>;
        for value in ["", "first", "last"] {
            let logical = value.to_owned();
            let code = <TextScalar as super::Scalar>::encode(&logical);
            assert_eq!(code, Text::code(&logical) as i64);
            // DECODE P: diagnostic Scalar symbol round trip publishes its reconstructed logical value.
            assert_eq!(<TextScalar as super::Scalar>::decode(code as i128), logical);
        }
    }
}
