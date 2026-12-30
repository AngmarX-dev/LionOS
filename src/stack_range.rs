//! Shared address-range rules for kernel-owned stack storage.
//!
//! Stack intervals are represented as half-open ranges: the lower endpoint is
//! included and the upper endpoint is excluded. Keeping one predicate avoids
//! boundary-policy drift between scheduler metadata and physical stack pools.

/// Return whether two half-open intervals share at least one address.
///
/// Empty or reversed intervals never overlap. Callers must still validate that
/// their ranges are representable and otherwise valid for the resource they
/// describe. Adjacent intervals are disjoint because neither interval includes
/// its upper endpoint.
pub(crate) const fn stack_ranges_overlap(
    first_bottom: u32,
    first_top: u32,
    second_bottom: u32,
    second_top: u32,
) -> bool {
    if first_bottom >= first_top || second_bottom >= second_top {
        return false;
    }
    first_bottom < second_top && second_bottom < first_top
}

const _: [(); 1] = [(); stack_ranges_overlap(0x1000, 0x2000, 0x1800, 0x2800) as usize];
const _: [(); 1] = [(); stack_ranges_overlap(0x1000, 0x3000, 0x1800, 0x2000) as usize];
const _: [(); 1] = [(); stack_ranges_overlap(0x1000, 0x2000, 0x1000, 0x2000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x1000, 0x2000, 0x2000, 0x3000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x2000, 0x3000, 0x1000, 0x2000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x1000, 0x2000, 0x3000, 0x4000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x1800, 0x1800, 0x1000, 0x2000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x1000, 0x1000, 0x1000, 0x2000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x2000, 0x2000, 0x1000, 0x2000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x2000, 0x1000, 0x1000, 0x3000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x1000, 0x3000, 0x2000, 0x1000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x1800, 0x1800, 0x1800, 0x1800) as usize];
