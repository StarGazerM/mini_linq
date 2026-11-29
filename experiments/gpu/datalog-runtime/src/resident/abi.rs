//! Fixed-width device ABI. All quantities are rows unless explicitly named bytes.
//! Device addresses are CUDA virtual addresses, never host pointers.

/// With `page_rows == 0`, `base` addresses contiguous rows. Otherwise `base`
/// addresses an array of device page addresses, each for `page_rows` rows.
/// `layout` indexes the compiler's immutable row-schema/order/packing table.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Lease {
    pub base: u64,
    pub capacity: u64,
    pub page_rows: u32,
    pub layout: u32,
}

/// One permanent table slot. Only the serialized device publisher after the
/// last writer and reader may change it. A staged lease is not a snapshot.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Relation {
    pub lease: Lease,
    pub live: u64,
    pub generation: u64,
    pub status: u32,
    reserved: u32,
}

/// Persist numeric codes, not Rust enum discriminants, in shared memory.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure { NoCapacity = 1, ArithmeticOverflow = 2, InvalidLease = 3, BlockBound = 4, RunTableFull = 5 }

/// One counted operator output: a candidate bag (`live` = rows requested by
/// all appends of this attempt, possibly above `lease.capacity`) or a sorted
/// unique run (`live` = initialized rows, `aux` = distinct input keys). Rows
/// at or past `lease.capacity` are never written; rows at or past `live` are
/// never read. `attempt` counts exact retries of the same input.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counted {
    pub lease: Lease,
    pub live: u64,
    pub aux: u64,
    pub status: u32,
    pub attempt: u32,
}

/// A device bump region reserved before SCC entry. `cursor` only grows; the
/// whole region is reclaimed after SCC exit. All quantities are bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SlabState {
    pub base: u64,
    pub bytes: u64,
    pub cursor: u64,
    pub allocations: u64,
}

/// All-zero means success. On failure detail is the requested/available extent
/// (rows for a relation lease or bytes for the allocator, according to site).
/// First fatal error wins; fatal errors suppress all subsequent publications.
/// Written exclusively by the ordered publisher, not by competing producers.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ErrorRecord {
    pub code: u32,
    pub relation: u32,
    pub required: u64,
    pub available: u64,
}
impl Relation {
    /// Commit an already initialized prefix, after any exact retries. On fatal
    /// failure retain the last committed generation and its backing lease.
    pub fn publish(&mut self, id: u32, lease: Lease, live: u64, error: &mut ErrorRecord) {
        if self.status != 0 || error.code != 0 { return; }
        let failure = if lease.capacity != 0 && lease.base == 0 {
            Some((Failure::InvalidLease, lease.capacity, 0))
        } else if live > lease.capacity {
            Some((Failure::NoCapacity, live, lease.capacity))
        } else if self.generation == u64::MAX {
            Some((Failure::ArithmeticOverflow, self.generation, u64::MAX))
        } else { None };
        if let Some((code, required, available)) = failure {
            self.status = code as u32;
            *error = ErrorRecord { code: self.status, relation: id, required, available };
        } else {
            self.lease = lease;
            self.live = live;
            self.generation += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{align_of, offset_of, size_of};
    #[test]
    fn wire_layout() {
        assert_eq!((size_of::<Lease>(), size_of::<Relation>(), size_of::<ErrorRecord>()), (24, 48, 24));
        assert_eq!((align_of::<Relation>(), align_of::<ErrorRecord>()), (8, 8));
        assert_eq!((offset_of!(Lease, base), offset_of!(Lease, capacity), offset_of!(Lease, page_rows), offset_of!(Lease, layout)), (0, 8, 16, 20));
        assert_eq!((offset_of!(Relation, lease), offset_of!(Relation, live), offset_of!(Relation, generation), offset_of!(Relation, status)), (0, 24, 32, 40));
        assert_eq!((offset_of!(ErrorRecord, code), offset_of!(ErrorRecord, relation), offset_of!(ErrorRecord, required), offset_of!(ErrorRecord, available)), (0, 4, 8, 16));
        assert_eq!((size_of::<Counted>(), align_of::<Counted>(), size_of::<SlabState>()), (48, 8, 32));
        assert_eq!((offset_of!(Counted, live), offset_of!(Counted, aux), offset_of!(Counted, status), offset_of!(Counted, attempt)), (24, 32, 40, 44));
    }
    #[test]
    fn commits_only_initialized_prefix_and_first_failure_is_sticky() {
        let mut r = Relation::default(); let mut e = ErrorRecord::default();
        r.publish(3, Lease::default(), 0, &mut e);
        assert_eq!((r.generation, r.live), (1, 0));
        let lease = Lease { base: 0x1000, capacity: 1 << 40, page_rows: 512, layout: 7 };
        r.publish(3, lease, 1 << 35, &mut e);
        let old = r;
        let short = Lease { base: 0x8000, capacity: 2, page_rows: 0, layout: 3 };
        r.publish(3, short, 3, &mut e);
        let mut sibling = Relation::default(); sibling.publish(8, lease, 1, &mut e);
        r.publish(3, short, 0, &mut e);
        assert_eq!(r, Relation { status: Failure::NoCapacity as u32, ..old });
        assert_eq!(sibling, Relation::default());
        assert_eq!(e, ErrorRecord { code: 1, relation: 3, required: 3, available: 2 });
    }
    #[test]
    fn invalid_address_and_generation_overflow_never_publish() {
        let mut r = Relation { generation: u64::MAX, ..Relation::default() };
        let mut e = ErrorRecord::default(); r.publish(4, Lease::default(), 0, &mut e);
        assert_eq!((r.generation, e.code), (u64::MAX, Failure::ArithmeticOverflow as u32));
        let mut r = Relation::default(); let mut e = ErrorRecord::default();
        r.publish(4, Lease { capacity: 2, ..Lease::default() }, 0, &mut e);
        assert_eq!((r.generation, e.code), (0, Failure::InvalidLease as u32));
    }
}
