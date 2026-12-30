//! Early 32-bit physical frame allocator backed by a fixed bitmap.
//! Frames are 4 KiB; physical addresses above the 32-bit address space are ignored.
use core::ptr::read_unaligned;

use crate::sync::IrqSpinLock;

use crate::bootinfo::{
    aligned_tag_end, boot_info_range_valid, memory_map_entry_follows, memory_map_entry_valid,
    memory_map_layout_valid,
    module_command_line_terminated, module_range_valid,
};

pub const PAGE_SIZE: u32 = 4096;

/// Round a frame index up to a power-of-two frame alignment.
const fn aligned_frame_index(frame: usize, alignment: usize) -> Option<usize> {
    if alignment == 0 || alignment & (alignment - 1) != 0 { return None; }
    match frame.checked_add(alignment - 1) {
        Some(value) => Some(value & !(alignment - 1)),
        None => None,
    }
}
const _: [(); 1] = [(); match aligned_frame_index(256, 4) { Some(256) => 1, _ => 0 }];
const _: [(); 1] = [(); match aligned_frame_index(257, 4) { Some(260) => 1, _ => 0 }];
const _: [(); 1] = [(); match aligned_frame_index(257, 3) { None => 1, _ => 0 }];
const _: [(); 1] = [(); match aligned_frame_index(usize::MAX, 2) { None => 1, _ => 0 }];

/// Check that a non-empty half-open frame range stays inside one power-of-two window.
const fn frame_range_within_boundary(start: usize, end: usize, boundary: usize) -> bool {
    if boundary == 0 || boundary & (boundary - 1) != 0 || start >= end {
        return false;
    }
    start / boundary == (end - 1) / boundary
}

/// Exhaust every non-empty range in a 64-frame window against a per-frame oracle.
const fn frame_boundary_domain_is_exact() -> bool {
    let mut boundary = 1usize;
    while boundary <= 64 {
        let mut start = 0usize;
        while start < 64 {
            let mut end = start + 1;
            while end <= 64 {
                let actual = frame_range_within_boundary(start, end, boundary);
                let window = start / boundary;
                let mut expected = true;
                let mut frame = start + 1;
                while frame < end {
                    if frame / boundary != window {
                        expected = false;
                        break;
                    }
                    frame += 1;
                }
                if actual != expected {
                    return false;
                }
                end += 1;
            }
            start += 1;
        }
        boundary *= 2;
    }
    true
}
const _: [(); 1] = [(); frame_boundary_domain_is_exact() as usize];
const _: [(); 0] = [(); frame_range_within_boundary(0, 0, 16) as usize];
const _: [(); 0] = [(); frame_range_within_boundary(4, 3, 16) as usize];
const _: [(); 0] = [(); frame_range_within_boundary(0, 2, 0) as usize];
const _: [(); 0] = [(); frame_range_within_boundary(0, 2, 3) as usize];
const _: [(); 1] = [(); frame_range_within_boundary(15, 16, 16) as usize];
const _: [(); 0] = [(); frame_range_within_boundary(15, 17, 16) as usize];
// The largest representable power-of-two boundary must remain safe on both
// 32-bit and 64-bit targets, including ranges adjacent to usize::MAX.
const MAX_FRAME_BOUNDARY: usize = 1usize << (usize::BITS - 1);
const _: [(); 1] = [(); frame_range_within_boundary(0, MAX_FRAME_BOUNDARY, MAX_FRAME_BOUNDARY) as usize];
const _: [(); 1] = [(); frame_range_within_boundary(MAX_FRAME_BOUNDARY, usize::MAX, MAX_FRAME_BOUNDARY) as usize];
const _: [(); 1] = [(); frame_range_within_boundary(usize::MAX - 1, usize::MAX, MAX_FRAME_BOUNDARY) as usize];
const _: [(); 0] = [(); frame_range_within_boundary(MAX_FRAME_BOUNDARY - 1, MAX_FRAME_BOUNDARY + 1, MAX_FRAME_BOUNDARY) as usize];
const _: [(); 0] = [(); frame_range_within_boundary(0, usize::MAX, MAX_FRAME_BOUNDARY) as usize];

/// Sweep the final representable window for every power-of-two boundary.
const fn frame_boundary_top_windows_are_exact() -> bool {
    let mut boundary = 1usize;
    loop {
        let top_start = usize::MAX - (usize::MAX % boundary);
        let range_start = if boundary == 1 { usize::MAX - 1 } else { top_start };
        if !frame_range_within_boundary(range_start, usize::MAX, boundary)
            || !frame_range_within_boundary(usize::MAX - 1, usize::MAX, boundary)
        {
            return false;
        }
        if boundary > 1 {
            if top_start == 0
                || frame_range_within_boundary(top_start - 1, top_start + 1, boundary)
            {
                return false;
            }
        }
        if boundary == MAX_FRAME_BOUNDARY {
            break;
        }
        boundary *= 2;
    }
    true
}
const _: [(); 1] = [(); frame_boundary_top_windows_are_exact() as usize];

/// Return the bitmap bits intersecting the half-open frame range in one word.
const fn bitmap_range_mask(word_index: usize, start: usize, end: usize) -> u32 {
    let word_start = word_index * 32;
    let word_end = word_start + 32;
    let overlap_start = if start > word_start { start } else { word_start };
    let overlap_end = if end < word_end { end } else { word_end };
    if overlap_start >= overlap_end { return 0; }
    let low = (overlap_start - word_start) as u32;
    let high = (overlap_end - word_start) as u32;
    let high_mask = if high == 32 { u32::MAX } else { (1u32 << high) - 1 };
    high_mask & (u32::MAX << low)
}

const _: [(); 1] = [(); (bitmap_range_mask(0, 31, 34) == 0x8000_0000) as usize];
const _: [(); 1] = [(); (bitmap_range_mask(1, 31, 34) == 0x0000_0003) as usize];
const _: [(); 1] = [(); (bitmap_range_mask(2, 65, 95) == 0x7FFF_FFFE) as usize];
const _: [(); 1] = [(); (bitmap_range_mask(2, 64, 96) == u32::MAX) as usize];
const _: [(); 1] = [(); (bitmap_range_mask(2, 96, 96) == 0) as usize];
const _: [(); 1] = [(); (bitmap_range_mask(2, 0, 32) == 0) as usize];

/// Compare the masked range operation with a per-bit reference over every
/// half-open range spanning two adjacent bitmap words.
const fn bitmap_range_mask_domain_valid(start_begin: usize, start_end: usize) -> bool {
    let mut start = start_begin;
    while start < start_end {
        let mut end = start;
        while end <= 64 {
            let mut word = 0usize;
            while word < 2 {
                let actual = bitmap_range_mask(word, start, end);
                let mut expected = 0u32;
                let mut bit = 0usize;
                while bit < 32 {
                    let frame = word * 32 + bit;
                    if frame >= start && frame < end {
                        expected |= 1u32 << bit;
                    }
                    bit += 1;
                }
                if actual != expected {
                    return false;
                }
                word += 1;
            }
            end += 1;
        }
        start += 1;
    }
    true
}

// Split the exhaustive domain to keep each rustc const-evaluation bounded.
const _: [(); 1] = [(); bitmap_range_mask_domain_valid(0, 32) as usize];
const _: [(); 1] = [(); bitmap_range_mask_domain_valid(32, 65) as usize];


const MAX_FRAMES: usize = 65_536; // 256 MiB identity-mapped physical window / 4 KiB
const IDENTITY_MAP_LIMIT: u64 = 0x1000_0000;
/// Bound page-table mapping batches so allocator IRQ-lock work stays predictable.
const MAX_MAPPING_BATCH_FRAMES: usize = 16;
/// Bound zeroed contiguous release to 64 KiB so IRQ-disabled scrubbing has
/// a predictable upper bound. Larger runs must be retired in smaller units.
const MAX_ZEROED_CONTIGUOUS_RELEASE_FRAMES: usize = 16;

/// A zeroed contiguous release must fit completely in the writable identity map.
const fn zeroed_contiguous_range_valid(address: u32, count: usize) -> bool {
    if address == 0
        || address & (PAGE_SIZE - 1) != 0
        || count == 0
        || count > MAX_ZEROED_CONTIGUOUS_RELEASE_FRAMES
    {
        return false;
    }
    let Some(byte_len) = count.checked_mul(PAGE_SIZE as usize) else {
        return false;
    };
    let Some(end) = (address as u64).checked_add(byte_len as u64) else {
        return false;
    };
    end <= IDENTITY_MAP_LIMIT
}

const _: [(); 1] = [(); zeroed_contiguous_range_valid(PAGE_SIZE, 1) as usize];
const _: [(); 1] = [(); zeroed_contiguous_range_valid(PAGE_SIZE, MAX_ZEROED_CONTIGUOUS_RELEASE_FRAMES) as usize];
const _: [(); 0] = [(); zeroed_contiguous_range_valid(PAGE_SIZE, MAX_ZEROED_CONTIGUOUS_RELEASE_FRAMES + 1) as usize];
const _: [(); 0] = [(); zeroed_contiguous_range_valid(PAGE_SIZE + 1, 1) as usize];
const _: [(); 0] = [(); zeroed_contiguous_range_valid(0, 1) as usize];
const _: [(); 0] = [(); zeroed_contiguous_range_valid((IDENTITY_MAP_LIMIT - PAGE_SIZE as u64) as u32, 2) as usize];
const BITMAP_WORDS: usize = MAX_FRAMES / 32;

/// A zeroed-frame allocation is valid only when the complete 4 KiB frame is
/// covered by the bootstrap identity map, not merely when its first byte is.
const fn zeroed_frame_address_valid(address: u32) -> bool {
    address != 0
        && address & (PAGE_SIZE - 1) == 0
        && address as u64 + PAGE_SIZE as u64 <= IDENTITY_MAP_LIMIT
}

const _: [(); 1] = [(); zeroed_frame_address_valid(PAGE_SIZE) as usize];
const _: [(); 1] = [(); zeroed_frame_address_valid((IDENTITY_MAP_LIMIT - PAGE_SIZE as u64) as u32) as usize];
const _: [(); 0] = [(); zeroed_frame_address_valid(0) as usize];
const _: [(); 0] = [(); zeroed_frame_address_valid(1) as usize];
const _: [(); 0] = [(); zeroed_frame_address_valid(IDENTITY_MAP_LIMIT as u32) as usize];
const _: [(); 0] = [(); zeroed_frame_address_valid((IDENTITY_MAP_LIMIT - 1) as u32) as usize];
/// Validate the runtime allocator boundary before classifying a physical frame.
/// The accepted interval includes the first allocatable frame and one-past-end.
const fn runtime_frame_boundary_valid(first_frame: usize) -> bool {
    first_frame >= FIRST_ALLOCATABLE_FRAME && first_frame <= MAX_FRAMES
}

const _: [(); 1] = [(); runtime_frame_boundary_valid(FIRST_ALLOCATABLE_FRAME) as usize];
const _: [(); 1] = [(); runtime_frame_boundary_valid(MAX_FRAMES) as usize];
const _: [(); 0] = [(); runtime_frame_boundary_valid(FIRST_ALLOCATABLE_FRAME - 1) as usize];
const _: [(); 0] = [(); runtime_frame_boundary_valid(MAX_FRAMES + 1) as usize];


/// The free-frame counter can never exceed the allocator's configured window.
/// Keep this constant-time check on mutation paths so corrupted accounting
/// fails closed before a frame is handed out or returned.
const fn free_count_within_capacity(free_frames: u32, first_frame: usize) -> bool {
    first_frame >= FIRST_ALLOCATABLE_FRAME
        && first_frame <= MAX_FRAMES
        && free_frames as usize <= MAX_FRAMES - first_frame
}

const _: [(); 1] = [(); free_count_within_capacity(0, MAX_FRAMES) as usize];
const _: [(); 1] = [(); free_count_within_capacity(1, MAX_FRAMES - 1) as usize];
const _: [(); 0] = [(); free_count_within_capacity(2, MAX_FRAMES - 1) as usize];
const _: [(); 0] = [(); free_count_within_capacity(1, MAX_FRAMES) as usize];
const _: [(); 0] = [(); free_count_within_capacity(0, FIRST_ALLOCATABLE_FRAME - 1) as usize];

/// Keep every bitmap mutation inside the configured physical-frame window.
const fn frame_index_in_range(frame: usize) -> bool {
    frame < MAX_FRAMES
}

const _: [(); 1] = [(); frame_index_in_range(0) as usize];
const _: [(); 1] = [(); frame_index_in_range(MAX_FRAMES - 1) as usize];
const _: [(); 0] = [(); frame_index_in_range(MAX_FRAMES) as usize];
const _: [(); 0] = [(); frame_index_in_range(usize::MAX) as usize];

/// Compute the next free-frame count before changing either ownership bitmap.
/// Invalid metadata and arithmetic overflow/underflow are rejected without mutation.
const fn free_count_after_release(free_frames: u32, first_frame: usize) -> Option<u32> {
    if !free_count_within_capacity(free_frames, first_frame)
        || free_frames as usize >= MAX_FRAMES - first_frame
    {
        None
    } else {
        Some(free_frames + 1)
    }
}

/// Add one bitmap word's free-bit count without silently saturating.
/// The configured frame window is small, but invariant validation must still
/// reject arithmetic corruption rather than normalize it.
const fn checked_free_count_add(current: u32, additional: u32) -> Option<u32> {
    current.checked_add(additional)
}

const _: [(); 1] = [(); match checked_free_count_add(65_535, 1) {
    Some(65_536) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match checked_free_count_add(u32::MAX, 1) {
    None => 1,
    _ => 0,
}];

const fn free_count_after_reservation(free_frames: u32, first_frame: usize) -> Option<u32> {
    if !free_count_within_capacity(free_frames, first_frame) || free_frames == 0 {
        None
    } else {
        Some(free_frames - 1)
    }
}

// Match the exact Option payloads in const context; Option equality is not
// const-stable on every supported Rust toolchain.
const _: [(); 1] = [(); match free_count_after_release(0, MAX_FRAMES - 1) {
    Some(1) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match free_count_after_release(1, MAX_FRAMES - 1) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match free_count_after_release(0, MAX_FRAMES) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match free_count_after_reservation(1, MAX_FRAMES - 1) {
    Some(0) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match free_count_after_reservation(0, MAX_FRAMES - 1) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match free_count_after_reservation(2, MAX_FRAMES - 1) {
    None => 1,
    _ => 0,
}];

// Keep the frame geometry and bitmap representation coupled at compile time.
// A non-power-of-two page size breaks address masking; a truncated bitmap or
// an out-of-window reserved boundary can otherwise invalidate frame indexing.
const _: [(); 1] = [(); (PAGE_SIZE.is_power_of_two() && PAGE_SIZE == 4096) as usize];
const _: [(); MAX_FRAMES] = [(); BITMAP_WORDS * 32];
const _: [(); 1] = [(); (MAX_FRAMES > 0
    && FIRST_ALLOCATABLE_FRAME < MAX_FRAMES
    && MAX_FRAMES as u64 * PAGE_SIZE as u64 <= 0x1_0000_0000) as usize];
const FIRST_ALLOCATABLE_FRAME: usize = 256; // Keep the first MiB reserved.
static mut FIRST_RUNTIME_FRAME: usize = FIRST_ALLOCATABLE_FRAME;
const TAG_MEMORY_MAP: u32 = 6;

static mut FRAME_BITMAP: [u32; BITMAP_WORDS] = [u32::MAX; BITMAP_WORDS];
// Tracks frames returned by allocate_frame separately from the free/reserved
// bitmap, so free_frame cannot release firmware, kernel, or module pages.
static mut ALLOCATED_BITMAP: [u32; BITMAP_WORDS] = [0; BITMAP_WORDS];
// Mapping references keep allocator-owned frames from being returned while a
// kernel PTE still exposes them. Multiple virtual aliases are reference-counted.
/// Compute a mapping-reference increment without allowing counter wraparound.
const fn mapping_refs_after_pin(refs: u16) -> Option<u16> {
    refs.checked_add(1)
}

/// Compute a mapping-reference decrement without allowing an unmatched unpin.
const fn mapping_refs_after_unpin(refs: u16) -> Option<u16> {
    if refs == 0 { None } else { Some(refs - 1) }
}

const _: [(); 1] = [(); match mapping_refs_after_pin(0) {
    Some(1) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match mapping_refs_after_pin(u16::MAX) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match mapping_refs_after_unpin(1) {
    Some(0) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match mapping_refs_after_unpin(0) {
    None => 1,
    _ => 0,
}];

/// A reserved frame outside allocator ownership must never carry an allocator
/// mapping reference. Treat any such metadata as corruption instead of silently
/// bypassing the reference-count protocol.
const fn reserved_frame_mapping_state_valid(bitmap_reserved: bool, allocated: bool, refs: u16) -> bool {
    bitmap_reserved && !allocated && refs == 0
}

const _: [(); 1] = [(); reserved_frame_mapping_state_valid(true, false, 0) as usize];
const _: [(); 0] = [(); reserved_frame_mapping_state_valid(true, false, 1) as usize];
const _: [(); 0] = [(); reserved_frame_mapping_state_valid(false, false, 0) as usize];
const _: [(); 0] = [(); reserved_frame_mapping_state_valid(true, true, 0) as usize];

/// Compute the next mapping-reference count from the complete allocator state.
/// Reserved, unowned frames are valid only with zero references; allocated
/// frames must remain reserved and use checked increment/decrement semantics.
const fn mapping_pin_transition(bitmap_reserved: bool, allocated: bool, refs: u16) -> Option<u16> {
    if !bitmap_reserved { return None; }
    if allocated { mapping_refs_after_pin(refs) }
    else if refs == 0 { Some(0) }
    else { None }
}

const fn mapping_unpin_transition(bitmap_reserved: bool, allocated: bool, refs: u16) -> Option<u16> {
    if !bitmap_reserved { return None; }
    if allocated { mapping_refs_after_unpin(refs) }
    else if refs == 0 { Some(0) }
    else { None }
}

// Pin/unpin state-machine fixtures cover free, allocated, reserved and
// corrupted ownership combinations as well as counter overflow/underflow.
const _: [(); 1] = [(); match mapping_pin_transition(true, true, 0) { Some(1) => 1, _ => 0 }];
const _: [(); 1] = [(); match mapping_pin_transition(true, true, u16::MAX) { None => 1, _ => 0 }];
const _: [(); 1] = [(); match mapping_pin_transition(true, false, 0) { Some(0) => 1, _ => 0 }];
const _: [(); 1] = [(); match mapping_pin_transition(true, false, 1) { None => 1, _ => 0 }];
const _: [(); 1] = [(); match mapping_pin_transition(false, false, 0) { None => 1, _ => 0 }];
const _: [(); 1] = [(); match mapping_pin_transition(false, true, 1) { None => 1, _ => 0 }];
const _: [(); 1] = [(); match mapping_unpin_transition(true, true, 1) { Some(0) => 1, _ => 0 }];
const _: [(); 1] = [(); match mapping_unpin_transition(true, true, 0) { None => 1, _ => 0 }];
const _: [(); 1] = [(); match mapping_unpin_transition(true, false, 0) { Some(0) => 1, _ => 0 }];
const _: [(); 1] = [(); match mapping_unpin_transition(true, false, 1) { None => 1, _ => 0 }];
const _: [(); 1] = [(); match mapping_unpin_transition(false, false, 0) { None => 1, _ => 0 }];

/// A present allocator-window PTE must agree with the frame's ownership state.
/// Allocated frames require at least one pin; reserved non-owned frames require
/// zero pins; free or internally inconsistent frames are never valid mappings.
const fn mapping_query_state_valid(bitmap_reserved: bool, allocated: bool, refs: u16) -> bool {
    bitmap_reserved && if allocated { refs != 0 } else { refs == 0 }
}

const _: [(); 1] = [(); mapping_query_state_valid(true, true, 1) as usize];
const _: [(); 1] = [(); mapping_query_state_valid(true, true, u16::MAX) as usize];
const _: [(); 1] = [(); mapping_query_state_valid(true, false, 0) as usize];
const _: [(); 0] = [(); mapping_query_state_valid(true, true, 0) as usize];
const _: [(); 0] = [(); mapping_query_state_valid(true, false, 1) as usize];
const _: [(); 0] = [(); mapping_query_state_valid(false, false, 0) as usize];
const _: [(); 0] = [(); mapping_query_state_valid(false, true, 1) as usize];

/// Validate the allocator's per-frame ownership metadata independently of
/// whether the frame currently has a live page-table mapping. Allocated frames
/// must remain reserved; unallocated frames must never retain mapping pins.
const fn frame_metadata_state_valid(bitmap_reserved: bool, allocated: bool, refs: u16) -> bool {
    if allocated { bitmap_reserved } else { refs == 0 }
}

const _: [(); 1] = [(); frame_metadata_state_valid(false, false, 0) as usize];
const _: [(); 1] = [(); frame_metadata_state_valid(true, false, 0) as usize];
const _: [(); 1] = [(); frame_metadata_state_valid(true, true, 0) as usize];
const _: [(); 1] = [(); frame_metadata_state_valid(true, true, 1) as usize];
const _: [(); 0] = [(); frame_metadata_state_valid(false, true, 0) as usize];
const _: [(); 0] = [(); frame_metadata_state_valid(true, false, 1) as usize];
const _: [(); 0] = [(); frame_metadata_state_valid(false, false, 1) as usize];

static mut FRAME_MAPPING_REFS: [u16; MAX_FRAMES] = [0; MAX_FRAMES];
static mut FREE_FRAMES: u32 = 0;
// Serialize allocator metadata across CPUs and prevent a local IRQ from
// interrupting an allocator critical section and deadlocking on the same lock.
static ALLOCATOR_LOCK: IrqSpinLock<()> = IrqSpinLock::new(());
// Reinitializing the bitmap would invalidate every outstanding frame handle.
static mut ALLOCATOR_INITIALIZED: bool = false;

// If any defensive validation fails after bitmap mutation begins, restore the
// allocator to its pristine pre-init state before releasing ALLOCATOR_LOCK.
struct AllocatorInitRollback {
    committed: bool,
}

impl Drop for AllocatorInitRollback {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        unsafe {
            for word in 0..BITMAP_WORDS {
                core::ptr::write_volatile(
                    core::ptr::addr_of_mut!(FRAME_BITMAP[word]),
                    u32::MAX,
                );
                core::ptr::write_volatile(
                    core::ptr::addr_of_mut!(ALLOCATED_BITMAP[word]),
                    0,
                );
                // Mapping references are part of allocator ownership state;
                // never leave stale pins behind after a failed initialization.
                for bit in 0..32 {
                    let frame = word * 32 + bit;
                    core::ptr::write_volatile(
                        core::ptr::addr_of_mut!(FRAME_MAPPING_REFS[frame]),
                        0,
                    );
                }
            }
            core::ptr::write_volatile(core::ptr::addr_of_mut!(FREE_FRAMES), 0);
            core::ptr::write_volatile(
                core::ptr::addr_of_mut!(FIRST_RUNTIME_FRAME),
                FIRST_ALLOCATABLE_FRAME,
            );
            core::ptr::write_volatile(
                core::ptr::addr_of_mut!(ALLOCATOR_INITIALIZED),
                false,
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryError {
    InvalidBootInfo,
    MissingMemoryMap,
    InvalidMemoryMap,
    InvalidModuleRange,
    AlreadyInitialized,
    AccountingOverflow,
}

#[derive(Clone, Copy, Debug)]
pub struct MemoryStats {
    pub usable_frames: u32,
    pub bitmap_bytes: u32,
}

/// Consistent snapshot of free physical-memory fragmentation, measured in frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FreeRunMetrics {
    pub free_frames: u32,
    pub largest_contiguous_run: u32,
    pub free_run_count: u32,
}

/// Consistent snapshot of allocator-owned frames that currently have mappings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MappingReferenceMetrics {
    /// Number of allocated frames with at least one active mapping.
    pub mapped_frames: u32,
    /// Sum of all mapping references, including aliases.
    pub total_references: u32,
    /// Highest mapping-reference count held by any one allocated frame.
    pub maximum_references: u16,
}

/// Consistent accounting snapshot for the allocator's managed physical window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocatorMetrics {
    pub managed_frames: u32,
    pub free_frames: u32,
    pub allocated_frames: u32,
    pub reserved_frames: u32,
}

#[derive(Clone, Copy)]
struct FreeRunScan {
    metrics: FreeRunMetrics,
    current_run: u32,
}

const fn empty_free_run_scan() -> FreeRunScan {
    FreeRunScan {
        metrics: FreeRunMetrics { free_frames: 0, largest_contiguous_run: 0, free_run_count: 0 },
        current_run: 0,
    }
}

/// Fold one frame into the scan; current_run deliberately survives bitmap-word boundaries.
const fn free_run_scan_step(mut scan: FreeRunScan, is_free: bool) -> FreeRunScan {
    if is_free {
        scan.current_run += 1;
        scan.metrics.free_frames += 1;
        if scan.current_run > scan.metrics.largest_contiguous_run {
            scan.metrics.largest_contiguous_run = scan.current_run;
        }
    } else {
        if scan.current_run != 0 {
            scan.metrics.free_run_count += 1;
            scan.current_run = 0;
        }
    }
    scan
}

/// Fold one 32-frame bitmap word using bit runs instead of visiting every frame.
/// current_run is the suffix of the previous word, so a run crossing a word
/// boundary is merged with the low-bit prefix of this word.
const fn free_run_scan_word(mut scan: FreeRunScan, available: u32) -> FreeRunScan {
    scan.metrics.free_frames += available.count_ones();
    if available == 0 {
        // Every run is counted at its low-bit start; closing a suffix must
        // only clear the carry, not count that run a second time.
        scan.current_run = 0;
        return scan;
    }

    let starts = available & !(available << 1);
    let mut runs = starts.count_ones();
    let prefix = available.trailing_ones();
    if scan.current_run != 0 && prefix != 0 {
        runs -= 1;
        let combined = scan.current_run + prefix;
        if combined > scan.metrics.largest_contiguous_run {
            scan.metrics.largest_contiguous_run = combined;
        }
    } else if prefix > scan.metrics.largest_contiguous_run {
        // A low-bit prefix is itself a complete run when the preceding word
        // ends in a used frame (or this is the first scanned word).
        scan.metrics.largest_contiguous_run = prefix;
    }
    scan.metrics.free_run_count += runs;

    if available == u32::MAX {
        scan.current_run += 32;
        if scan.current_run > scan.metrics.largest_contiguous_run {
            scan.metrics.largest_contiguous_run = scan.current_run;
        }
        return scan;
    }

    let mut remaining = available >> prefix;
    while remaining != 0 {
        let zeros = remaining.trailing_zeros();
        remaining >>= zeros;
        if remaining == 0 { break; }
        let run = remaining.trailing_ones();
        if run > scan.metrics.largest_contiguous_run {
            scan.metrics.largest_contiguous_run = run;
        }
        remaining >>= run;
    }
    scan.current_run = available.leading_ones();
    scan
}

const fn finish_free_run_scan(mut scan: FreeRunScan) -> FreeRunMetrics {
    if scan.current_run != 0 { scan.metrics.free_run_count += 1; }
    scan.metrics
}

/// Bitmap-word scans count runs at their start bits, including a final open suffix.
const fn finish_free_run_word_scan(scan: FreeRunScan) -> FreeRunMetrics {
    scan.metrics
}
/// Exhaustively compare the optimized two-word scanner with the simple
/// per-frame reference over every pair of repeated four-bit patterns. This
/// covers empty/full words, isolated runs, and runs that join at bit 31/bit 0.
pub fn free_run_word_scan_self_test() -> bool {
    // Every byte value is repeated across each 32-bit word. Testing all
    // 256 x 256 word pairs broadens the previous four-bit-pattern matrix
    // while keeping the boot-time differential check bounded.
    let mut left = 0u32;
    while left < 256 {
        let first_word = left * 0x0101_0101;
        let mut right = 0u32;
        while right < 256 {
            let second_word = right * 0x0101_0101;
            let mut expected = empty_free_run_scan();
            let words = [first_word, second_word];
            let mut word_index = 0usize;
            while word_index < words.len() {
                let mut bit = 0u32;
                while bit < 32 {
                    expected = free_run_scan_step(expected, words[word_index] & (1u32 << bit) != 0);
                    bit += 1;
                }
                word_index += 1;
            }
            let actual = finish_free_run_word_scan(
                free_run_scan_word(
                    free_run_scan_word(empty_free_run_scan(), first_word),
                    second_word,
                ),
            );
            let reference = finish_free_run_scan(expected);
            if actual.free_frames != reference.free_frames
                || actual.largest_contiguous_run != reference.largest_contiguous_run
                || actual.free_run_count != reference.free_run_count
            {
                return false;
            }
            right += 1;
        }
        left += 1;
    }

    // Exercise every possible byte value in each byte lane with every
    // possible incoming suffix length. The reference starts with the same
    // already-open run, then visits each bit individually.
    let mut pattern = 0u32;
    while pattern < 256 {
        let mut lane = 0usize;
        while lane < 4 {
            let word = pattern << (lane * 8);
            let mut carry = 0u32;
            while carry <= 32 {
                let mut expected = empty_free_run_scan();
                let mut actual = empty_free_run_scan();
                let mut seeded = 0u32;
                while seeded < carry {
                    expected = free_run_scan_step(expected, true);
                    actual = free_run_scan_step(actual, true);
                    seeded += 1;
                }
                // The optimized scanner counts runs at their start bits.
                // A seeded carry represents a run that started in an earlier
                // word, so that start has already been counted by the scan.
                if carry != 0 {
                    actual.metrics.free_run_count += 1;
                }

                let mut bit = 0u32;
                while bit < 32 {
                    expected = free_run_scan_step(expected, word & (1u32 << bit) != 0);
                    bit += 1;
                }
                actual = free_run_scan_word(actual, word);
                let reference = finish_free_run_scan(expected);
                let optimized = finish_free_run_word_scan(actual);
                if optimized.free_frames != reference.free_frames
                    || optimized.largest_contiguous_run != reference.largest_contiguous_run
                    || optimized.free_run_count != reference.free_run_count
                {
                    return false;
                }
                carry += 1;
            }
            lane += 1;
        }
        pattern += 1;
    }
    // Exercise every possible 16-bit mask in both half-word positions.
    // This covers arbitrary adjacent-bit patterns beyond repeated-byte masks,
    // while keeping the reference work bounded to four million frame steps.
    let mut mask = 0u32;
    while mask <= u16::MAX as u32 {
        let mut half = 0usize;
        while half < 2 {
            let word = (mask as u16 as u32) << (half * 16);
            let mut expected = empty_free_run_scan();
            let mut bit = 0u32;
            while bit < 32 {
                expected = free_run_scan_step(expected, word & (1u32 << bit) != 0);
                bit += 1;
            }
            let actual = finish_free_run_word_scan(
                free_run_scan_word(empty_free_run_scan(), word),
            );
            let reference = finish_free_run_scan(expected);
            if actual.free_frames != reference.free_frames
                || actual.largest_contiguous_run != reference.largest_contiguous_run
                || actual.free_run_count != reference.free_run_count
            {
                return false;
            }
            half += 1;
        }
        mask += 1;
    }
    // Cross every 16-bit bitmap pattern in both half-word positions
    // with every possible incoming suffix length (0 through 32). The
    // per-frame oracle models the complete prior run; the optimized scan
    // carries its suffix and accounts for the run start exactly once. This
    // exhausts all carry states rather than sampling boundary representatives.
    let mut mask = 0u32;
    while mask <= u16::MAX as u32 {
        let mut half = 0usize;
        while half < 2 {
            let word = (mask as u16 as u32) << (half * 16);
            let mut carry = 0u32;
            while carry <= 32 {
                let mut expected = empty_free_run_scan();
                let mut actual = empty_free_run_scan();
                let mut seeded = 0u32;
                while seeded < carry {
                    expected = free_run_scan_step(expected, true);
                    actual = free_run_scan_step(actual, true);
                    seeded += 1;
                }
                if carry != 0 {
                    actual.metrics.free_run_count += 1;
                }

                let mut bit = 0u32;
                while bit < 32 {
                    expected = free_run_scan_step(expected, word & (1u32 << bit) != 0);
                    bit += 1;
                }
                actual = free_run_scan_word(actual, word);
                let reference = finish_free_run_scan(expected);
                let optimized = finish_free_run_word_scan(actual);
                if optimized.free_frames != reference.free_frames
                    || optimized.largest_contiguous_run != reference.largest_contiguous_run
                    || optimized.free_run_count != reference.free_run_count
                {
                    return false;
                }
                carry += 1;
            }
            half += 1;
        }
        mask += 1;
    }
    true
}


const fn free_run_scan_fixture(mask: u16, length: u8) -> FreeRunMetrics {
    let mut scan = empty_free_run_scan();
    let mut bit = 0u8;
    while bit < length {
        scan = free_run_scan_step(scan, mask & (1u16 << bit) != 0);
        bit += 1;
    }
    finish_free_run_scan(scan)
}

const _: [(); 1] = [(); {
    let m = free_run_scan_fixture(0b1110_1110_0111, 12);
    (m.free_frames == 9 && m.largest_contiguous_run == 3 && m.free_run_count == 3) as usize
}];
const _: [(); 1] = [(); {
    let m = free_run_scan_fixture(0xFFFF, 16);
    (m.free_frames == 16 && m.largest_contiguous_run == 16 && m.free_run_count == 1) as usize
}];
const _: [(); 1] = [(); {
    let m = free_run_scan_fixture(0, 16);
    (m.free_frames == 0 && m.largest_contiguous_run == 0 && m.free_run_count == 0) as usize
}];
const _: [(); 1] = [(); {
    let m = free_run_scan_fixture(0b1010_0101, 8);
    (m.free_frames == 4 && m.largest_contiguous_run == 1 && m.free_run_count == 4) as usize
}];
const _: [(); 1] = [(); {
    let first = free_run_scan_word(empty_free_run_scan(), 0xFFFF_0000);
    let joined = free_run_scan_word(first, 0x0000_000F);
    let m = finish_free_run_word_scan(joined);
    (m.free_frames == 20 && m.largest_contiguous_run == 20 && m.free_run_count == 1) as usize
}];
const _: [(); 1] = [(); {
    let m = finish_free_run_word_scan(
        free_run_scan_word(empty_free_run_scan(), 0x0000_000F),
    );
    (m.free_frames == 4 && m.largest_contiguous_run == 4 && m.free_run_count == 1) as usize
}];
const _: [(); 1] = [(); {
    let first = free_run_scan_word(empty_free_run_scan(), 0);
    let second = free_run_scan_word(first, 0x0000_000F);
    let m = finish_free_run_word_scan(second);
    (m.free_frames == 4 && m.largest_contiguous_run == 4 && m.free_run_count == 1) as usize
}];
const _: [(); 1] = [(); {
    let first = free_run_scan_word(empty_free_run_scan(), u32::MAX);
    let second = free_run_scan_word(first, u32::MAX);
    let m = finish_free_run_word_scan(second);
    (m.free_frames == 64 && m.largest_contiguous_run == 64 && m.free_run_count == 1) as usize
}];
const _: [(); 1] = [(); {
    let first = free_run_scan_word(empty_free_run_scan(), 0xAAAA_AAAA);
    let second = free_run_scan_word(first, 0x5555_5555);
    let m = finish_free_run_word_scan(second);
    (m.free_frames == 32 && m.largest_contiguous_run == 2 && m.free_run_count == 31) as usize
}];


#[inline]
fn bit_is_set(frame: usize) -> bool {
    unsafe { (FRAME_BITMAP[frame / 32] & (1u32 << (frame % 32))) != 0 }
}

#[inline]
fn allocation_is_set(frame: usize) -> bool {
    unsafe { (ALLOCATED_BITMAP[frame / 32] & (1u32 << (frame % 32))) != 0 }
}

/// Initialization may change reservation bits only while the ownership bit is clear.
/// An already-reserved or already-free bit is idempotent only when it has no live owner.
const fn frame_initialization_bit_unowned(allocated_word: u32, bit: u32) -> bool {
    if bit >= 32 {
        return false;
    }
    allocated_word & (1u32 << bit) == 0
}

const _: [(); 1] = [(); frame_initialization_bit_unowned(0, 0) as usize];
const _: [(); 1] = [(); frame_initialization_bit_unowned(0x7FFF_FFFF, 31) as usize];
const _: [(); 0] = [(); frame_initialization_bit_unowned(1, 0) as usize];
const _: [(); 0] = [(); frame_initialization_bit_unowned(0x8000_0000, 31) as usize];
const _: [(); 0] = [(); frame_initialization_bit_unowned(0, 32) as usize];

/// Compute an idempotent boot-time reservation change before publishing either
/// the reservation bitmap or free-frame count. Allocation ownership must be clear.
/// The boolean selects reservation (true) or release to the usable pool (false).
const fn frame_initialization_transition(
    bitmap_word: u32,
    allocated_word: u32,
    bit: u32,
    free_frames: u32,
    first_frame: usize,
    reserve: bool,
) -> Option<(u32, u32)> {
    if bit >= 32
        || !frame_initialization_bit_unowned(allocated_word, bit)
        || !free_count_within_capacity(free_frames, first_frame)
    {
        return None;
    }
    let mask = 1u32 << bit;
    if reserve {
        if bitmap_word & mask != 0 {
            Some((bitmap_word, free_frames))
        } else {
            match free_count_after_reservation(free_frames, first_frame) {
                Some(next_free_frames) => Some((bitmap_word | mask, next_free_frames)),
                None => None,
            }
        }
    } else if bitmap_word & mask == 0 {
        Some((bitmap_word, free_frames))
    } else {
        match free_count_after_release(free_frames, first_frame) {
            Some(next_free_frames) => Some((bitmap_word & !mask, next_free_frames)),
            None => None,
        }
    }
}

// Pin both real transitions, idempotent overlaps, ownership rejection and
// accounting boundaries without mutating allocator globals.
const _: [(); 1] = [(); match frame_initialization_transition(0, 0, 0, 4, 256, true) {
    Some((1, 3)) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_initialization_transition(1, 0, 0, 4, 256, true) {
    Some((1, 4)) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_initialization_transition(1, 0, 0, 4, 256, false) {
    Some((0, 5)) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_initialization_transition(0, 0, 0, 4, 256, false) {
    Some((0, 4)) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_initialization_transition(1, 1, 0, 4, 256, false) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_initialization_transition(0, 0, 32, 4, 256, true) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_initialization_transition(0, 0, 0, 0, 256, true) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_initialization_transition(
    1, 0, 0, (MAX_FRAMES - 256) as u32, 256, false,
) {
    None => 1,
    _ => 0,
}];

/// A frame may become allocation-owned only when it is reserved and has
/// no existing owner. Keep this predicate pure so transition boundaries can
/// be checked at compile time without mutating allocator globals.
const fn frame_allocation_is_valid(bitmap_word: u32, allocated_word: u32, bit: u32) -> bool {
    if bit >= 32 {
        return false;
    }
    let mask = 1u32 << bit;
    bitmap_word & mask != 0 && allocated_word & mask == 0
}

/// A frame may be released only when both allocator bitmaps agree that it is
/// currently reserved and explicitly owned by an outstanding allocation.
const fn frame_release_is_valid(bitmap_word: u32, allocated_word: u32, bit: u32) -> bool {
    if bit >= 32 {
        return false;
    }
    let mask = 1u32 << bit;
    bitmap_word & mask != 0 && allocated_word & mask != 0
}

// Allocation publication accepts only reserved/unowned frames and rejects
// free frames, duplicate ownership, and out-of-word bit indices.
const _: [(); 1] = [(); frame_allocation_is_valid(1, 0, 0) as usize];
const _: [(); 0] = [(); frame_allocation_is_valid(0, 0, 0) as usize];
const _: [(); 0] = [(); frame_allocation_is_valid(1, 1, 0) as usize];
const _: [(); 0] = [(); frame_allocation_is_valid(0, 1, 0) as usize];
const _: [(); 1] = [(); frame_allocation_is_valid(0x8000_0000, 0, 31) as usize];
const _: [(); 0] = [(); frame_allocation_is_valid(u32::MAX, 0, 32) as usize];

/// Compute a complete allocation claim before publishing any allocator metadata.
/// The returned tuple is (new reservation word, new ownership word, new free count).
const fn frame_allocation_transition(
    bitmap_word: u32,
    allocated_word: u32,
    bit: u32,
    mapping_refs: u16,
    free_frames: u32,
    first_frame: usize,
) -> Option<(u32, u32, u32)> {
    // A free bitmap bit with stale mapping references is not reusable: the
    // old mapping lifetime has not been accounted for, so fail closed.
    if bit >= 32 || mapping_refs != 0 {
        return None;
    }
    let mask = 1u32 << bit;
    if bitmap_word & mask != 0 || allocated_word & mask != 0 {
        return None;
    }
    match free_count_after_reservation(free_frames, first_frame) {
        Some(next_free_frames) => {
            let next_bitmap_word = bitmap_word | mask;
            if !frame_allocation_is_valid(next_bitmap_word, allocated_word, bit) {
                return None;
            }
            Some((next_bitmap_word, allocated_word | mask, next_free_frames))
        }
        None => None,
    }
}

// A frame claim succeeds only for a free, unowned bit with available accounting
// capacity; every failure rejects the entire transition without mutation.
const _: [(); 1] = [(); match frame_allocation_transition(0b10, 0, 0, 0, 4, 256) {
    Some((0b11, 0b01, 3)) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_allocation_transition(0b11, 0, 0, 0, 4, 256) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_allocation_transition(0b10, 0b01, 0, 0, 4, 256) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_allocation_transition(0b10, 0, 0, 0, 0, 256) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_allocation_transition(0b10, 0, 0, 0, 2, MAX_FRAMES - 1) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_allocation_transition(0b10, 0, 32, 0, 4, 256) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_allocation_transition(0b10, 0, 0, 1, 4, 256) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_allocation_transition(0b10, 0, 0, u16::MAX, 4, 256) {
    None => 1,
    _ => 0,
}];

// The release predicate rejects every inconsistent ownership combination,
// accepts a live allocation, and safely handles the highest bit in a word.
const _: [(); 1] = [(); frame_release_is_valid(1, 1, 0) as usize];
const _: [(); 0] = [(); frame_release_is_valid(0, 0, 0) as usize];
const _: [(); 0] = [(); frame_release_is_valid(1, 0, 0) as usize];
const _: [(); 0] = [(); frame_release_is_valid(0, 1, 0) as usize];
const _: [(); 1] = [(); frame_release_is_valid(0x8000_0000, 0x8000_0000, 31) as usize];
const _: [(); 0] = [(); frame_release_is_valid(u32::MAX, u32::MAX, 32) as usize];

/// Compute every value in a frame release before the caller mutates allocator state.
/// The returned tuple is (new reservation word, new ownership word, new free count).
const fn frame_release_transition(
    bitmap_word: u32,
    allocated_word: u32,
    bit: u32,
    mapping_refs: u16,
    free_frames: u32,
    first_frame: usize,
) -> Option<(u32, u32, u32)> {
    // A live mapping pin keeps this allocation owned until its final PTE is
    // removed and the matching unpin has completed.
    if mapping_refs != 0 || !frame_release_is_valid(bitmap_word, allocated_word, bit) {
        return None;
    }
    match free_count_after_release(free_frames, first_frame) {
        Some(next_free_frames) => {
            let mask = 1u32 << bit;
            Some((
                bitmap_word & !mask,
                allocated_word & !mask,
                next_free_frames,
            ))
        }
        None => None,
    }
}

// A valid release computes all three replacement values. Any ownership,
// bit-index or count-capacity failure rejects the entire transition.
const _: [(); 1] = [(); match frame_release_transition(0b11, 0b10, 1, 0, 4, 256) {
    Some((0b01, 0, 5)) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_release_transition(0b11, 0b10, 0, 0, 4, 256) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_release_transition(0b00, 0b01, 0, 0, 4, 256) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_release_transition(0b11, 0b10, 1, 0, 1, MAX_FRAMES - 1) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_release_transition(0b11, 0b10, 32, 0, 4, 256) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_release_transition(0b11, 0b10, 1, 1, 4, 256) {
    None => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match frame_release_transition(0b11, 0b10, 1, u16::MAX, 4, 256) {
    None => 1,
    _ => 0,
}];

/// Return free bits in one bitmap word without exposing frames below the
/// runtime allocation boundary. Keeping this arithmetic pure makes the
/// boundary behavior testable without touching global allocator state.
const fn eligible_free_bits(
    word_index: usize,
    first_frame: usize,
    bitmap_word: u32,
    allocated_word: u32,
) -> u32 {
    // Reject indices outside the tracked bitmap even when this helper is
    // exercised independently of the allocator's bounded scan loop.
    if word_index >= BITMAP_WORDS || first_frame >= MAX_FRAMES {
        return 0;
    }
    let first_word = first_frame / 32;
    if word_index < first_word {
        return 0;
    }
    // A frame must be free in the ownership bitmap as well as in the
    // allocation bitmap. If the two ever disagree, fail closed: do not hand
    // out a frame that is still marked as owned by an earlier allocation.
    let available = !bitmap_word & !allocated_word;
    if word_index == first_word {
        available & (u32::MAX << (first_frame % 32))
    } else {
        available
    }
}

// Boundary and ownership assertions: lower frames are excluded, valid free
// bits remain eligible, and stale ownership bits are never reallocated.
const _: [(); 1] = [(); (eligible_free_bits(0, 0, !0b1, 0) == 1) as usize];
const _: [(); 1] = [(); (eligible_free_bits(0, 1, !0b11, 0) == 0b10) as usize];
const _: [(); 1] = [(); (eligible_free_bits(0, 1, !0b10, 0) == 0b10) as usize];
const _: [(); 1] = [(); (eligible_free_bits(0, 31, 0, 0) == 0x8000_0000) as usize];
const _: [(); 1] = [(); (eligible_free_bits(1, 32, 0, 0) == u32::MAX) as usize];
const _: [(); 1] = [(); (eligible_free_bits(0, 33, 0, 0) == 0) as usize];
const _: [(); 1] = [(); (eligible_free_bits(1, 33, 0, 0) == 0xFFFF_FFFE) as usize];
const _: [(); 1] = [(); (eligible_free_bits(1, 32, 0, 1) == 0xFFFF_FFFE) as usize];
const _: [(); 1] = [(); (eligible_free_bits(1, 32, 0, u32::MAX) == 0) as usize];
// Exercise the allocator's configured 1 MiB boundary (frame 256), not only
// synthetic boundaries: words before it are unavailable and its first word
// starts with every bit eligible unless ownership metadata blocks a frame.
const _: [(); 1] = [(); (eligible_free_bits(8, FIRST_ALLOCATABLE_FRAME, 0, 0) == u32::MAX) as usize];
const _: [(); 1] = [(); (eligible_free_bits(7, FIRST_ALLOCATABLE_FRAME, 0, 0) == 0) as usize];
const _: [(); 1] = [(); (eligible_free_bits(8, FIRST_ALLOCATABLE_FRAME, 0, 1) == 0xFFFF_FFFE) as usize];
// The top of the tracked 256 MiB window is exclusive: the final frame
// remains eligible, while a boundary at or beyond MAX_FRAMES exposes none.
const _: [(); 1] = [(); (eligible_free_bits(BITMAP_WORDS - 1, MAX_FRAMES - 1, 0, 0) == 0x8000_0000) as usize];
const _: [(); 1] = [(); (eligible_free_bits(BITMAP_WORDS - 1, MAX_FRAMES, 0, 0) == 0) as usize];
const _: [(); 1] = [(); (eligible_free_bits(BITMAP_WORDS, MAX_FRAMES - 1, 0, 0) == 0) as usize];
const _: [(); 1] = [(); (eligible_free_bits(BITMAP_WORDS - 1, usize::MAX, 0, 0) == 0) as usize];

/// Convert a physical address into an allocator-owned frame index.
///
/// The runtime boundary is supplied by the initialized allocator; addresses
/// outside the tracked window, below that boundary, or not page-aligned are
/// rejected before any bitmap index is formed.
const fn frame_index_for_address(address: u32, first_frame: usize) -> Option<usize> {
    if address == 0
        || address & (PAGE_SIZE - 1) != 0
        || !runtime_frame_boundary_valid(first_frame)
    {
        return None;
    }
    let frame = (address / PAGE_SIZE) as usize;
    if frame < first_frame || frame >= MAX_FRAMES {
        None
    } else {
        Some(frame)
    }
}

const fn frame_index_matches(actual: Option<usize>, expected: Option<usize>) -> bool {
    match (actual, expected) {
        (None, None) => true,
        (Some(actual), Some(expected)) => actual == expected,
        _ => false,
    }
}

// Pin the public free-frame address contract at both ends of the 256 MiB
// window and around the runtime kernel-image boundary.
const _: [(); 1] = [(); frame_index_matches(frame_index_for_address(0, 256), None) as usize];
const _: [(); 1] = [(); frame_index_matches(frame_index_for_address(0x000F_F000, 256), None) as usize];
const _: [(); 1] = [(); frame_index_matches(frame_index_for_address(0x0010_0000, 256), Some(256)) as usize];
const _: [(); 1] = [(); frame_index_matches(frame_index_for_address(0x0010_0001, 256), None) as usize];
const _: [(); 1] = [(); frame_index_matches(frame_index_for_address(0x0FFF_F000, 256), Some(65_535)) as usize];
const _: [(); 1] = [(); frame_index_matches(frame_index_for_address(0x1000_0000, 256), None) as usize];
const _: [(); 1] = [(); frame_index_matches(frame_index_for_address(0x0FFF_F000, 65_536), None) as usize];
const _: [(); 1] = [(); frame_index_matches(frame_index_for_address(0x0010_0000, 65_536), None) as usize];
const _: [(); 1] = [(); frame_index_matches(
    frame_index_for_address(0x0010_0000, FIRST_ALLOCATABLE_FRAME - 1),
    None,
) as usize];
const _: [(); 1] = [(); frame_index_matches(
    frame_index_for_address(0x0010_0000, MAX_FRAMES + 1),
    None,
) as usize];

#[inline]
unsafe fn initialization_transition(frame: usize, reserve: bool) -> bool {
    if !frame_index_in_range(frame) {
        return false;
    }
    let word_index = frame / 32;
    let bit = (frame % 32) as u32;
    let bitmap_word = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[word_index]));
    let allocated_word = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[word_index]));
    let free_frames = core::ptr::read_volatile(core::ptr::addr_of!(FREE_FRAMES));
    let first_frame = core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME));
    let Some((next_bitmap_word, next_free_frames)) = frame_initialization_transition(
        bitmap_word,
        allocated_word,
        bit,
        free_frames,
        first_frame,
        reserve,
    ) else {
        return false;
    };

    // Publish the prevalidated bitmap and accounting replacements together
    // while the allocator initialization lock is held.
    core::ptr::write_volatile(
        core::ptr::addr_of_mut!(FRAME_BITMAP[word_index]),
        next_bitmap_word,
    );
    core::ptr::write_volatile(core::ptr::addr_of_mut!(FREE_FRAMES), next_free_frames);
    true
}

#[inline]
unsafe fn mark_free(frame: usize) -> bool {
    initialization_transition(frame, false)
}

#[inline]
unsafe fn mark_used(frame: usize) -> bool {
    initialization_transition(frame, true)
}

/// Convert an available byte range into fully covered, allocatable frames.
/// Partial pages at either edge remain unavailable.
const fn usable_frame_range(base: u64, length: u64) -> (usize, usize) {
    // This allocator only tracks the first 256 MiB of the 32-bit physical
    // address space. Reject ranges starting above 4 GiB before converting
    // their 64-bit page numbers to usize; on i686 that cast can wrap.
    if length == 0 || base >= 0x1_0000_0000 { return (0, 0); }
    let end = match base.checked_add(length) {
        Some(value) => value,
        None => return (0, 0),
    };
    let end = if end > 0x1_0000_0000 { 0x1_0000_0000 } else { end };
    let start_aligned = match base.checked_add(PAGE_SIZE as u64 - 1) {
        Some(value) => value & !((PAGE_SIZE as u64) - 1),
        None => return (0, 0),
    };
    let first = (start_aligned / PAGE_SIZE as u64) as usize;
    let last = (end / PAGE_SIZE as u64) as usize;
    let first = if first < FIRST_ALLOCATABLE_FRAME { FIRST_ALLOCATABLE_FRAME } else { first };
    let first = if first > MAX_FRAMES { MAX_FRAMES } else { first };
    let last = if last > MAX_FRAMES { MAX_FRAMES } else { last };
    if first >= last { (0, 0) } else { (first, last) }
}

/// Convert a reserved byte range into every frame it touches. Partial pages
/// are included so firmware and boot-owned bytes cannot share an allocatable page.
const fn reserved_frame_range(base: u64, length: u64) -> (usize, usize) {
    // Keep out-of-address-space regions out of the 32-bit frame index
    // conversion as well; they cannot overlap this allocator's window.
    if length == 0 || base >= 0x1_0000_0000 { return (0, 0); }
    let end = match base.checked_add(length) {
        Some(value) => value,
        None => return (0, 0),
    };
    let end = if end > 0x1_0000_0000 { 0x1_0000_0000 } else { end };
    let first = (base / PAGE_SIZE as u64) as usize;
    let rounded_end = end.saturating_add(PAGE_SIZE as u64 - 1);
    let last = (rounded_end / PAGE_SIZE as u64) as usize;
    let first = if first > MAX_FRAMES { MAX_FRAMES } else { first };
    let last = if last > MAX_FRAMES { MAX_FRAMES } else { last };
    if first >= last { (0, 0) } else { (first, last) }
}

const fn frame_range_matches(actual: (usize, usize), expected_first: usize, expected_last: usize) -> bool {
    actual.0 == expected_first && actual.1 == expected_last
}

const _: [(); 1] = [(); frame_range_matches(usable_frame_range(0x10_0001, 0x2FFF), 257, 259) as usize];
const _: [(); 1] = [(); frame_range_matches(usable_frame_range(0x10_0000, 0x1000), 256, 257) as usize];
const _: [(); 1] = [(); frame_range_matches(usable_frame_range(0x10_0001, 0x0FFF), 0, 0) as usize];
const _: [(); 1] = [(); frame_range_matches(usable_frame_range(0x0FFF_F000, 0x2000), 65_535, 65_536) as usize];
// Overflowing firmware ranges are malformed and must never be treated as
// available or reserved memory in the allocator's 32-bit physical window.
const _: [(); 1] = [(); frame_range_matches(usable_frame_range(0x0FFF_F000, u64::MAX), 0, 0) as usize];
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0x0FFF_FFFF, u64::MAX), 0, 0) as usize];
const _: [(); 1] = [(); frame_range_matches(usable_frame_range(u64::MAX - 2, 8), 0, 0) as usize];
// A range above 4 GiB must not wrap its 64-bit frame index into the 256 MiB
// allocator window on 32-bit targets.
const _: [(); 1] = [(); frame_range_matches(usable_frame_range(0x0000_1000_0020_0000, 0x1000), 0, 0) as usize];
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0x1001, 1), 1, 2) as usize];
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0x2000, 0x1000), 2, 3) as usize];
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0x0FFF_FFFF, 1), 65_535, 65_536) as usize];
// A reserved region crossing 4 GiB still protects the final tracked page,
// while an available region crossing that boundary contributes no partial page.
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0x0FFF_FFFF, 2), 65_535, 65_536) as usize];
const _: [(); 1] = [(); frame_range_matches(usable_frame_range(0x0FFF_FFFF, 2), 0, 0) as usize];
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0x1_0000_0000, 1), 0, 0) as usize];
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0x0000_1000_0020_0000, 0x1000), 0, 0) as usize];
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0, 0), 0, 0) as usize];
// Empty ranges and ranges that begin exactly at the 4 GiB limit cannot
// contribute frames to this allocator's 32-bit physical window.
const _: [(); 1] = [(); frame_range_matches(usable_frame_range(0x10_0000, 0), 0, 0) as usize];
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0x10_0000, 0), 0, 0) as usize];
const _: [(); 1] = [(); frame_range_matches(usable_frame_range(0x1_0000_0000, 0x2000), 0, 0) as usize];
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0x1_0000_0000, 0x2000), 0, 0) as usize];
// Ranges near 4 GiB are outside this allocator's 256 MiB physical
// window and must not be mistaken for the final allocatable frame.
const _: [(); 1] = [(); frame_range_matches(usable_frame_range(0xFFFF_F000, 0x2000), 0, 0) as usize];
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0xFFFF_FFFF, 2), 0, 0) as usize];
// The allocator window is exclusive at 256 MiB even when firmware reports
// a larger otherwise-valid available or reserved range.
const _: [(); 1] = [(); frame_range_matches(usable_frame_range(0x0FFF_F000, 0x2000), 65_535, 65_536) as usize];
const _: [(); 1] = [(); frame_range_matches(reserved_frame_range(0x0FFF_F000, 0x2000), 65_535, 65_536) as usize];

unsafe fn release_usable_range(base: u64, length: u64) -> bool {
    let (first, last) = usable_frame_range(base, length);
    for frame in first..last {
        if !mark_free(frame) {
            return false;
        }
    }
    true
}

unsafe fn reserve_range(base: u64, length: u64) -> bool {
    let (first, last) = reserved_frame_range(base, length);
    for frame in first..last {
        if !mark_used(frame) {
            return false;
        }
    }
    true
}

/// Compare the live Multiboot2 header against the size snapshot supplied by the caller.
/// The reserved word is required to remain zero by the Multiboot2 information format.
const fn boot_info_header_matches(live_size: u32, reserved: u32, expected_size: u32) -> bool {
    live_size == expected_size && reserved == 0
}

const _: [(); 1] = [(); boot_info_header_matches(56, 0, 56) as usize];
const _: [(); 0] = [(); boot_info_header_matches(48, 0, 56) as usize];
const _: [(); 0] = [(); boot_info_header_matches(56, 1, 56) as usize];

/// Validate the complete Multiboot2 block before changing allocator state.
/// The end tag must be present, exactly eight bytes, and terminate total_size;
/// this prevents accepting a truncated tag stream or partially initializing
/// the global frame bitmap from malformed boot metadata.
unsafe fn validate_boot_info(boot_info: u32, total_size: u32) -> Result<(), MemoryError> {
    if !boot_info_range_valid(boot_info, total_size) {
        return Err(MemoryError::InvalidBootInfo);
    }

    let base = boot_info as *const u8;
    // Re-read both live header fields at this allocator boundary: the caller's
    // size argument may be stale if boot metadata changed after initial parsing.
    let live_size = read_unaligned(base.cast::<u32>());
    let reserved = read_unaligned(base.add(4).cast::<u32>());
    if !boot_info_header_matches(live_size, reserved, total_size) {
        return Err(MemoryError::InvalidBootInfo);
    }
    let limit = total_size as usize;
    let mut offset = 8usize;
    let mut found_map = false;

    loop {
        if offset.checked_add(8).map_or(true, |end| end > limit) {
            return Err(MemoryError::InvalidMemoryMap);
        }
        let tag = base.add(offset);
        let kind = read_unaligned(tag.cast::<u32>());
        let size = read_unaligned(tag.add(4).cast::<u32>()) as usize;
        let tag_end = offset.checked_add(size).ok_or(MemoryError::InvalidMemoryMap)?;
        if size < 8 || tag_end > limit {
            return Err(MemoryError::InvalidMemoryMap);
        }

        if kind == 0 {
            if size != 8 || tag_end != limit {
                return Err(MemoryError::InvalidMemoryMap);
            }
            return if found_map {
                Ok(())
            } else {
                Err(MemoryError::MissingMemoryMap)
            };
        }

        if kind == TAG_MEMORY_MAP {
            // The allocator is also a public validation boundary: do not rely
            // on bootinfo::validate having run first to reject ambiguous maps.
            if found_map || size < 16 {
                return Err(MemoryError::InvalidMemoryMap);
            }
            let entry_size = read_unaligned(tag.add(8).cast::<u32>()) as usize;
            let entry_version = read_unaligned(tag.add(12).cast::<u32>());
            if !memory_map_layout_valid(size, entry_size, entry_version) {
                return Err(MemoryError::InvalidMemoryMap);
            }
            let mut entry_offset = 16usize;
            let mut previous_end = None;
            while entry_offset < size {
                let entry = tag.add(entry_offset);
                let region_base = read_unaligned(entry.cast::<u64>());
                let region_length = read_unaligned(entry.add(8).cast::<u64>());
                let region_type = read_unaligned(entry.add(16).cast::<u32>());
                let reserved = read_unaligned(entry.add(20).cast::<u32>());
                if !memory_map_entry_valid(region_base, region_length, region_type, reserved)
                    || !memory_map_entry_follows(previous_end, region_base)
                {
                    return Err(MemoryError::InvalidMemoryMap);
                }
                previous_end = region_base.checked_add(region_length);
                entry_offset += entry_size;
            }
            found_map = true;
        }

        if kind == 3 {
            if size < 17
                || !module_command_line_terminated(core::slice::from_raw_parts(tag.add(16), size - 16))
            {
                return Err(MemoryError::InvalidModuleRange);
            }
            let module_start = read_unaligned(tag.add(8).cast::<u32>());
            let module_end = read_unaligned(tag.add(12).cast::<u32>());
            if !module_range_valid(module_start, module_end) {
                return Err(MemoryError::InvalidModuleRange);
            }
        }

        let next = aligned_tag_end(offset, size, limit);
        if next == 0 {
            return Err(MemoryError::InvalidMemoryMap);
        }
        offset = next;
    }
}

/// Initialize from the already-validated Multiboot2 information block.
/// All non-available memory, low memory, the kernel image, and boot metadata stay reserved.
pub unsafe fn init(boot_info: u32, total_size: u32) -> Result<MemoryStats, MemoryError> {
    // Reject malformed or truncated metadata before clearing or publishing any
    // allocator state, so a failed initialization cannot leave a partial bitmap.
    validate_boot_info(boot_info, total_size)?;

    // Validate linker-provided kernel bounds before mutating global allocator
    // state. A bad image layout must not leave a partially initialized bitmap.
    extern "C" {
        static _kernel_start: u8;
        static _kernel_end: u8;
    }
    let kernel_start = core::ptr::addr_of!(_kernel_start) as u32;
    let kernel_end = core::ptr::addr_of!(_kernel_end) as u32;
    let physical_limit = (MAX_FRAMES as u64) * (PAGE_SIZE as u64);
    if kernel_start < 0x0010_0000 || kernel_end <= kernel_start
        || kernel_end as u64 > physical_limit {
        return Err(MemoryError::InvalidBootInfo);
    }
    let first_runtime_frame = ((kernel_end as usize + PAGE_SIZE as usize - 1)
        / PAGE_SIZE as usize).max(FIRST_ALLOCATABLE_FRAME);

    // Keep initialization atomic with respect to frame allocation and release.
    let _allocator_guard = ALLOCATOR_LOCK.lock();
    if core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) {
        return Err(MemoryError::AlreadyInitialized);
    }
    // Boot metadata may have changed while initialization waited for the
    // allocator lock. Re-run the complete structural preflight at the
    // mutation boundary, before rollback setup or any bitmap writes.
    validate_boot_info(boot_info, total_size)?;

    // Declared after the lock guard so rollback runs while the allocator is
    // still locked on every early-return path.
    let mut init_rollback = AllocatorInitRollback { committed: false };
    for word in 0..BITMAP_WORDS {
        core::ptr::write_volatile(core::ptr::addr_of_mut!(FRAME_BITMAP[word]), u32::MAX);
        core::ptr::write_volatile(core::ptr::addr_of_mut!(ALLOCATED_BITMAP[word]), 0);
        // Initialization starts from a fully pristine ownership state,
        // including the mapping pins associated with every tracked frame.
        for bit in 0..32 {
            let frame = word * 32 + bit;
            core::ptr::write_volatile(
                core::ptr::addr_of_mut!(FRAME_MAPPING_REFS[frame]),
                0,
            );
        }
    }
    FREE_FRAMES = 0;

    let base = boot_info as *const u8;
    let mut offset = 8usize;
    let limit = total_size as usize;
    let mut found_map = false;

    while offset.checked_add(8).map_or(false, |end| end <= limit) {
        let tag = base.add(offset);
        let kind = read_unaligned(tag.cast::<u32>());
        let size = read_unaligned(tag.add(4).cast::<u32>()) as usize;
        if size < 8 || offset.checked_add(size).map_or(true, |end| end > limit) {
            return Err(MemoryError::InvalidMemoryMap);
        }

        if kind == TAG_MEMORY_MAP {
            if size < 16 { return Err(MemoryError::InvalidMemoryMap); }
            let entry_size = read_unaligned(tag.add(8).cast::<u32>()) as usize;
            let entry_version = read_unaligned(tag.add(12).cast::<u32>());
            if !memory_map_layout_valid(size, entry_size, entry_version) {
                return Err(MemoryError::InvalidMemoryMap);
            }
            found_map = true;
            let mut entry_offset = 16usize;
            while entry_offset < size {
                let entry = tag.add(entry_offset);
                let region_base = read_unaligned(entry.cast::<u64>());
                let region_length = read_unaligned(entry.add(8).cast::<u64>());
                let region_type = read_unaligned(entry.add(16).cast::<u32>());
                if region_type == 1 && !release_usable_range(region_base, region_length) {
                    return Err(MemoryError::AccountingOverflow);
                }
                entry_offset += entry_size;
            }
        }

        if kind == 0 { break; }
        offset = aligned_tag_end(offset, size, limit);
        if offset == 0 {
            return Err(MemoryError::InvalidMemoryMap);
        }
    }

    if !found_map { return Err(MemoryError::MissingMemoryMap); }

    // Reserved firmware regions must win even if a malformed or overlapping
    // memory map lists an available region over the same physical pages.
    // Re-scan the map after exposing usable RAM so non-available entries
    // always take precedence independent of entry ordering.
    offset = 8;
    while offset.checked_add(8).map_or(false, |end| end <= limit) {
        let tag = base.add(offset);
        let kind = read_unaligned(tag.cast::<u32>());
        let size = read_unaligned(tag.add(4).cast::<u32>()) as usize;
        if size < 8 || offset.checked_add(size).map_or(true, |end| end > limit) {
            return Err(MemoryError::InvalidMemoryMap);
        }

        if kind == TAG_MEMORY_MAP {
            if size < 16 { return Err(MemoryError::InvalidMemoryMap); }
            let entry_size = read_unaligned(tag.add(8).cast::<u32>()) as usize;
            let entry_version = read_unaligned(tag.add(12).cast::<u32>());
            if !memory_map_layout_valid(size, entry_size, entry_version) {
                return Err(MemoryError::InvalidMemoryMap);
            }
            let mut entry_offset = 16usize;
            while entry_offset < size {
                let entry = tag.add(entry_offset);
                let region_base = read_unaligned(entry.cast::<u64>());
                let region_length = read_unaligned(entry.add(8).cast::<u64>());
                let region_type = read_unaligned(entry.add(16).cast::<u32>());
                // Only Multiboot type 1 is usable; unknown future types stay reserved.
                if region_type != 1 && !reserve_range(region_base, region_length) {
                    return Err(MemoryError::AccountingOverflow);
                }
                entry_offset += entry_size;
            }
        }

        if kind == 0 { break; }
        offset = aligned_tag_end(offset, size, limit);
        if offset == 0 {
            return Err(MemoryError::InvalidMemoryMap);
        }
    }

    // Re-apply reservations after exposing usable regions. The allocator's
    // runtime boundary is the first page after the linked kernel image, so
    // every frame below kernel_end must also be marked unavailable here.
    // Reserving only the kernel image would leave any available-map pages in
    // the gap between 1 MiB and kernel_start counted as free even though
    // allocate_frame() intentionally refuses to return them.
    if !reserve_range(0, kernel_end as u64)
        || !reserve_range(boot_info as u64, total_size as u64)
    {
        return Err(MemoryError::AccountingOverflow);
    }

    // Multiboot2 modules are outside the information block and must remain reserved.
    let mut tag_offset = 8usize;
    while tag_offset.checked_add(8).map_or(false, |end| end <= limit) {
        let tag = base.add(tag_offset);
        let kind = read_unaligned(tag.cast::<u32>());
        let size = read_unaligned(tag.add(4).cast::<u32>()) as usize;
        if size < 8 || tag_offset.checked_add(size).map_or(true, |end| end > limit) {
            return Err(MemoryError::InvalidMemoryMap);
        }
        if kind == 3 {
            if size < 17
                || !module_command_line_terminated(core::slice::from_raw_parts(tag.add(16), size - 16))
            {
                return Err(MemoryError::InvalidModuleRange);
            }
            let module_start = read_unaligned(tag.add(8).cast::<u32>());
            let module_end = read_unaligned(tag.add(12).cast::<u32>());
            if !module_range_valid(module_start, module_end) {
                return Err(MemoryError::InvalidModuleRange);
            }
            let module_start = module_start as u64;
            let module_end = module_end as u64;
            if !reserve_range(module_start, module_end - module_start) {
                return Err(MemoryError::AccountingOverflow);
            }
        }
        if kind == 0 { break; }
        // Keep module reservation traversal on the same bounded alignment
        // path used by the other allocator scans and the boot-info validator.
        tag_offset = aligned_tag_end(tag_offset, size, limit);
        if tag_offset == 0 {
            return Err(MemoryError::InvalidMemoryMap);
        }
    }

    // Publish initialization only after every map scan and reservation has
    // completed. Subsequent init calls must not invalidate live frame handles.
    core::ptr::write_volatile(
        core::ptr::addr_of_mut!(FIRST_RUNTIME_FRAME),
        first_runtime_frame,
    );
    // Audit every bitmap word, per-frame ownership/pin state, reserved-prefix
    // bit and the aggregate free count before making the allocator visible.
    // On failure, AllocatorInitRollback restores the pristine pre-init state.
    if !allocator_metadata_matches(first_runtime_frame, FREE_FRAMES) {
        return Err(MemoryError::AccountingOverflow);
    }
    core::ptr::write_volatile(core::ptr::addr_of_mut!(ALLOCATOR_INITIALIZED), true);
    init_rollback.committed = true;
    Ok(MemoryStats {
        usable_frames: FREE_FRAMES,
        bitmap_bytes: (BITMAP_WORDS * core::mem::size_of::<u32>()) as u32,
    })
}

/// Allocate one zeroed-state-independent physical frame. Returns its physical address.
pub fn allocate_frame() -> Option<u32> {
    let _allocator_guard = ALLOCATOR_LOCK.lock();
    unsafe {
        // Fail closed until init has published a complete bitmap. FREE_FRAMES
        // is zero in the pristine state today, but the explicit lifecycle
        // check keeps allocation safe if initialization internals change.
        if !core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED))
            || FREE_FRAMES == 0
        {
            return None;
        }
        let first_runtime_frame =
            core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME));
        if !free_count_within_capacity(FREE_FRAMES, first_runtime_frame) {
            return None;
        }
        let first_word = first_runtime_frame / 32;
        for word_index in first_word..BITMAP_WORDS {
            let word = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[word_index]));
            let allocated = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[word_index]));
            let available = eligible_free_bits(
                word_index,
                first_runtime_frame,
                word,
                allocated,
            );
            if available != 0 {
                let bit = available.trailing_zeros() as usize;
                let frame = word_index * 32 + bit;
                if frame >= first_runtime_frame && frame < MAX_FRAMES {
                    // A stale reference on a bitmap-free frame is allocator
                    // corruption. Never turn that frame into a new allocation:
                    // doing so would attach an unknown mapping lifetime to it.
                    let mapping_refs =
                        core::ptr::read_volatile(core::ptr::addr_of!(FRAME_MAPPING_REFS[frame]));
                    let word_index = frame / 32;
                    let bit = (frame % 32) as u32;
                    let Some((next_bitmap_word, next_allocated_word, next_free_frames)) =
                        frame_allocation_transition(
                            word,
                            allocated,
                            bit,
                            mapping_refs,
                            FREE_FRAMES,
                            first_runtime_frame,
                        )
                    else {
                        return None;
                    };
                    // Publish the fully validated reservation, ownership and
                    // accounting values together while the allocator lock is held.
                    core::ptr::write_volatile(
                        core::ptr::addr_of_mut!(FRAME_BITMAP[word_index]),
                        next_bitmap_word,
                    );
                    core::ptr::write_volatile(
                        core::ptr::addr_of_mut!(ALLOCATED_BITMAP[word_index]),
                        next_allocated_word,
                    );
                    core::ptr::write_volatile(
                        core::ptr::addr_of_mut!(FREE_FRAMES),
                        next_free_frames,
                    );
                    return Some((frame as u32) * PAGE_SIZE);
                }
            }
        }
        None
    }
}

/// Allocate an aligned contiguous run whose exclusive physical end is below a limit.
///
/// `count` is the number of 4 KiB frames, and `alignment_frames` aligns the
/// first physical frame index. The limit is rounded down to a complete frame
/// boundary; no byte in the returned run reaches `max_address_exclusive`.
/// The complete run can be released atomically with
/// `free_contiguous_frames`, or frame by frame with `free_frame` after all
/// mapping references have been removed. No metadata changes on failed allocation.
pub fn allocate_contiguous_frames_below(
    count: usize,
    alignment_frames: usize,
    max_address_exclusive: u32,
) -> Option<u32> {
    if max_address_exclusive == 0 { return None; }
    let max_frame_exclusive = core::cmp::min(
        (max_address_exclusive / PAGE_SIZE) as usize,
        MAX_FRAMES,
    );
    allocate_contiguous_frames_bounded(count, alignment_frames, max_frame_exclusive)
}

/// Allocate a physically contiguous run of frames with a power-of-two alignment.
///
/// `count` is the number of 4 KiB frames; `alignment_frames` aligns the
/// first physical frame index (for example, 4 requests a 16 KiB boundary).
/// Release the complete run atomically with `free_contiguous_frames`, or
/// release individual frames with `free_frame` once their mappings are gone.
pub fn allocate_contiguous_frames(count: usize, alignment_frames: usize) -> Option<u32> {
    allocate_contiguous_frames_bounded(count, alignment_frames, MAX_FRAMES)
}

/// Allocate a contiguous run that does not cross a power-of-two frame boundary.
///
/// `boundary_frames` is the size of the device boundary in 4 KiB frames
/// (for example, 16 prevents a run from crossing a 64 KiB boundary). The
/// boundary must be a power of two and at least as large as `count`.
pub fn allocate_contiguous_frames_with_boundary(
    count: usize,
    alignment_frames: usize,
    boundary_frames: usize,
) -> Option<u32> {
    if boundary_frames == 0 || !boundary_frames.is_power_of_two()
        || count == 0 || count > boundary_frames
    {
        return None;
    }
    allocate_contiguous_frames_bounded_with_boundary(
        count, alignment_frames, MAX_FRAMES, Some(boundary_frames),
    )
}

fn allocate_contiguous_frames_bounded(
    count: usize,
    alignment_frames: usize,
    max_frame_exclusive: usize,
) -> Option<u32> {
    allocate_contiguous_frames_bounded_with_boundary(
        count, alignment_frames, max_frame_exclusive, None,
    )
}

fn allocate_contiguous_frames_bounded_with_boundary(
    count: usize,
    alignment_frames: usize,
    max_frame_exclusive: usize,
    boundary_frames: Option<usize>,
) -> Option<u32> {
    if count == 0 || count > MAX_FRAMES || alignment_frames == 0
        || !alignment_frames.is_power_of_two() || max_frame_exclusive > MAX_FRAMES
        || boundary_frames.is_some_and(|boundary| {
            boundary == 0 || !boundary.is_power_of_two() || count > boundary
        })
    { return None; }

    let _allocator_guard = ALLOCATOR_LOCK.lock();
    unsafe {
        if !core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) {
            return None;
        }
        let first_frame = core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME));
        let free_frames = core::ptr::read_volatile(core::ptr::addr_of!(FREE_FRAMES));
        if !runtime_frame_boundary_valid(first_frame)
            || !free_count_within_capacity(free_frames, first_frame)
            || (free_frames as usize) < count
        { return None; }

        let mut candidate = first_frame;
        loop {
            let start = aligned_frame_index(candidate, alignment_frames)?;
            let end = start.checked_add(count)?;
            if end > max_frame_exclusive { return None; }
            if let Some(boundary) = boundary_frames {
                // A device boundary applies to the complete byte range: the
                // first and last frame must belong to the same boundary window.
                if !frame_range_within_boundary(start, end, boundary) {
                    let next_boundary = (start / boundary).checked_add(1)?.checked_mul(boundary)?;
                    if next_boundary >= max_frame_exclusive { return None; }
                    candidate = next_boundary;
                    continue;
                }
            }

            // Check reservation and ownership bitmaps a word at a time. This
            // finds the earliest occupied frame without three volatile loads
            // per candidate frame; mapping references are audited separately.
            let mut first_blocked = None;
            let first_word = start / 32;
            let last_word = (end - 1) / 32;
            let mut word_index = first_word;
            while word_index <= last_word {
                let mask = bitmap_range_mask(word_index, start, end);
                let bitmap = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[word_index]));
                let allocated = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[word_index]));
                let blocked = (bitmap | allocated) & mask;
                if blocked != 0 {
                    first_blocked = Some(word_index * 32 + blocked.trailing_zeros() as usize);
                    break;
                }
                word_index += 1;
            }

            // A stale mapping pin can exist independently of bitmap ownership,
            // so inspect references only after the faster bitmap preflight.
            if first_blocked.is_none() {
                for frame in start..end {
                    if core::ptr::read_volatile(core::ptr::addr_of!(FRAME_MAPPING_REFS[frame])) != 0 {
                        first_blocked = Some(frame);
                        break;
                    }
                }
            }

            if first_blocked.is_none() {
                // All fallible checks are complete; publish only the intersecting
                // bits in each word while the allocator lock excludes observers.
                word_index = first_word;
                while word_index <= last_word {
                    let mask = bitmap_range_mask(word_index, start, end);
                    let bitmap = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[word_index]));
                    let allocated = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[word_index]));
                    core::ptr::write_volatile(core::ptr::addr_of_mut!(FRAME_BITMAP[word_index]), bitmap | mask);
                    core::ptr::write_volatile(core::ptr::addr_of_mut!(ALLOCATED_BITMAP[word_index]), allocated | mask);
                    word_index += 1;
                }
                core::ptr::write_volatile(core::ptr::addr_of_mut!(FREE_FRAMES), free_frames - count as u32);
                return Some((start as u32) * PAGE_SIZE);
            }

            // Every candidate whose aligned start is at or before the first
            // blocked frame would still overlap it. Skip directly past that
            // frame rather than rescanning the same occupied prefix one page
            // at a time; alignment is recomputed at the next iteration.
            candidate = first_blocked?.checked_add(1)?;
            if candidate >= max_frame_exclusive { return None; }
        }
    }
}

/// Allocate one zeroed frame below an exclusive physical-address ceiling.
 ///
 /// The complete 4 KiB frame must fit below both the caller's ceiling and the
 /// writable bootstrap identity-map limit. The allocator reserves the frame
 /// before clearing it and releases it again if the final range audit fails.
 pub fn allocate_zeroed_frame_below(max_address_exclusive: u32) -> Option<u32> {
     if !crate::paging::paging_is_active() || max_address_exclusive == 0 {
         return None;
     }
     let ceiling = core::cmp::min(max_address_exclusive as u64, IDENTITY_MAP_LIMIT) as u32;
     let address = allocate_contiguous_frames_below(1, 1, ceiling)?;
     let end = address as u64 + PAGE_SIZE as u64;
     if !zeroed_frame_address_valid(address) || end > ceiling as u64 {
         let _ = free_frame(address);
         return None;
     }
     // SAFETY: paging is active, the complete frame is inside the writable
     // identity map and caller ceiling, and the allocator exclusively owns it.
     unsafe { core::ptr::write_bytes(address as *mut u8, 0, PAGE_SIZE as usize); }
     Some(address)
 }

 /// Allocate one physical frame and clear all 4 KiB before exposing it.
///
/// This API is intentionally unavailable until PAE paging is active: the
/// allocator's complete managed window is identity-mapped only after paging
/// initialization. The ordinary allocate_frame API remains usable during
/// early boot and does not promise zero-filled contents.
///
/// The returned frame is allocator-owned and has no mapping references. Its
/// identity alias is writable under the bootstrap page-table policy.
pub fn allocate_zeroed_frame() -> Option<u32> {
    if !crate::paging::paging_is_active() {
        return None;
    }
    let address = allocate_frame()?;
    // Keep the zeroing API coupled to the actual bootstrap identity-map
    // coverage. If allocator geometry is ever widened independently, return
    // the frame instead of dereferencing an address that may not be mapped.
    if !zeroed_frame_address_valid(address) {
        let _ = free_frame(address);
        return None;
    }
    // SAFETY: paging_is_active proves the low identity map is active;
    // zeroed_frame_address_valid proves the complete frame is covered by it,
    // and allocate_frame reserved this frame exclusively for the caller.
    unsafe {
        core::ptr::write_bytes(address as *mut u8, 0, PAGE_SIZE as usize);
    }
    Some(address)
}

/// Allocate an aligned contiguous run and clear every byte before returning it.
///
/// This API is available only after PAE paging is active and the complete run
/// is covered by the writable bootstrap identity map. The caller owns the
/// complete run and should release it atomically with free_contiguous_frames.
pub fn allocate_zeroed_contiguous_frames(count: usize, alignment_frames: usize) -> Option<u32> {
    allocate_zeroed_contiguous_frames_inner(count, alignment_frames, None, None)
}

/// Allocate a zero-filled contiguous run that stays within one power-of-two
/// physical boundary. This is useful for device buffers whose descriptors
/// must not span a DMA boundary window.
///
/// The run is zeroed before it is returned and can be released atomically with
/// free_contiguous_frames. The caller remains responsible for any device
/// address-width or cache-coherency requirements.
pub fn allocate_zeroed_contiguous_frames_with_boundary(
    count: usize,
    alignment_frames: usize,
    boundary_frames: usize,
) -> Option<u32> {
    allocate_zeroed_contiguous_frames_inner(
        count,
        alignment_frames,
        None,
        Some(boundary_frames),
    )
}

fn allocate_zeroed_contiguous_frames_inner(
    count: usize,
    alignment_frames: usize,
    max_address_exclusive: Option<u32>,
    boundary_frames: Option<usize>,
) -> Option<u32> {
    if !crate::paging::paging_is_active()
        || count == 0
        || count > MAX_FRAMES
        || max_address_exclusive == Some(0)
    {
        return None;
    }

    let byte_len = count.checked_mul(PAGE_SIZE as usize)?;
    let ceiling = max_address_exclusive
        .map_or(IDENTITY_MAP_LIMIT, |limit| limit as u64)
        .min(IDENTITY_MAP_LIMIT);
    let max_frame_exclusive = (ceiling / PAGE_SIZE as u64) as usize;
    let address = allocate_contiguous_frames_bounded_with_boundary(
        count,
        alignment_frames,
        max_frame_exclusive,
        boundary_frames,
    )?;
    let end = match (address as u64).checked_add(byte_len as u64) {
        Some(end) => end,
        None => {
            let _ = free_contiguous_frames(address, count);
            return None;
        }
    };
    let first_frame = (address / PAGE_SIZE) as usize;
    let last_frame_exclusive = match first_frame.checked_add(count) {
        Some(end) => end,
        None => {
            let _ = free_contiguous_frames(address, count);
            return None;
        }
    };
    let boundary_valid = boundary_frames.map_or(true, |boundary| {
        boundary != 0
            && boundary.is_power_of_two()
            && count <= boundary
            && frame_range_within_boundary(first_frame, last_frame_exclusive, boundary)
    });

    if address == 0 || end > ceiling as u64 || end > IDENTITY_MAP_LIMIT || !boundary_valid {
        // The run was allocated as one ownership unit. Roll it back with the
        // same all-or-nothing contract instead of exposing partial release.
        let _ = free_contiguous_frames(address, count);
        return None;
    }

    // SAFETY: paging is active, the complete range is below the effective
    // ceiling and inside the writable identity map, and the bounded allocator
    // exclusively reserved every frame (including any requested DMA window).
    unsafe { core::ptr::write_bytes(address as *mut u8, 0, byte_len); }
    Some(address)
}

/// Allocate an aligned contiguous run below an exclusive physical-address ceiling,
/// then clear every byte before returning it.
///
/// The full run must fit both the caller's ceiling and the writable bootstrap
/// identity map. The run is reserved atomically and rolled back as one unit if
/// the final address-range validation fails.
pub fn allocate_zeroed_contiguous_frames_below(
    count: usize,
    alignment_frames: usize,
    max_address_exclusive: u32,
) -> Option<u32> {
    allocate_zeroed_contiguous_frames_inner(
        count,
        alignment_frames,
        Some(max_address_exclusive),
        None,
    )
}

/// Allocate a zeroed contiguous run below an exclusive address ceiling and
/// within one power-of-two device boundary.
///
/// The complete run must fit below both the caller's ceiling and the writable
/// bootstrap identity-map limit. `boundary_frames` is measured in 4 KiB
/// frames (16 frames represent a 64 KiB boundary). The run is reserved as one
/// ownership unit and cleared before it is returned.
pub fn allocate_zeroed_contiguous_frames_below_with_boundary(
    count: usize,
    alignment_frames: usize,
    max_address_exclusive: u32,
    boundary_frames: usize,
) -> Option<u32> {
    allocate_zeroed_contiguous_frames_inner(
        count,
        alignment_frames,
        Some(max_address_exclusive),
        Some(boundary_frames),
    )
}

/// Return a previously allocated frame to the allocator without scrubbing it.
///
/// Use `free_zeroed_frame` when the previous contents must not be observable by
/// a later allocation. The result must be checked: `false` means the address
/// was not a releasable frame owned by this allocator and no state was changed.
#[must_use = "check whether the physical frame was actually released"]
pub fn free_frame(address: u32) -> bool {
    release_frame(address, false)
}

/// Clear a complete allocator-owned frame before making it available for reuse.
///
/// Scrubbing and the ownership transition occur under the allocator IRQ lock.
/// The frame must have no live mapping references, paging must be active, and
/// its complete 4 KiB identity-mapped range must be writable. A mapped frame,
/// malformed address, or inconsistent allocator state is rejected without
/// clearing memory or changing allocator metadata.
#[must_use = "check whether the zeroed physical frame was actually released"]
pub fn free_zeroed_frame(address: u32) -> bool {
    release_frame(address, true)
}

/// Shared frame-release transaction. When requested, scrub only after every
/// ownership, mapping-pin and accounting precondition has been validated, but
/// before publishing the frame as free. The allocator lock prevents a mapper
/// from acquiring a new pin between that validation and publication.
fn release_frame(address: u32, zero_contents: bool) -> bool {
    let _allocator_guard = ALLOCATOR_LOCK.lock();
    let initialized =
        unsafe { core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) };
    if !initialized || (zero_contents
        && (!crate::paging::paging_is_active() || !zeroed_frame_address_valid(address)))
    {
        return false;
    }
    let first_runtime_frame =
        unsafe { core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME)) };
    let Some(frame) = frame_index_for_address(address, first_runtime_frame) else {
        return false;
    };
    let mapping_refs =
        unsafe { core::ptr::read_volatile(core::ptr::addr_of!(FRAME_MAPPING_REFS[frame])) };
    let free_frames = unsafe { core::ptr::read_volatile(core::ptr::addr_of!(FREE_FRAMES)) };
    if !free_count_within_capacity(free_frames, first_runtime_frame)
        || free_frames as usize >= MAX_FRAMES - first_runtime_frame
    {
        return false;
    }

    unsafe {
        // A set free/reserved bit alone does not prove allocation ownership:
        // only frames handed out by allocate_frame may be returned.
        let word_index = frame / 32;
        let bitmap_word = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[word_index]));
        let allocated_word =
            core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[word_index]));
        // Compute all replacement metadata as one pure transition. If any
        // ownership, pin or accounting precondition fails, no state changes.
        let Some((next_bitmap_word, next_allocated_word, next_free_frames)) =
            frame_release_transition(
                bitmap_word,
                allocated_word,
                (frame % 32) as u32,
                mapping_refs,
                free_frames,
                first_runtime_frame,
            )
        else {
            return false;
        };

        if zero_contents {
            // Volatile byte stores make the scrub observable; the compiler
            // cannot elide it before the ownership handoff.
            let bytes = address as *mut u8;
            for offset in 0..PAGE_SIZE as usize {
                bytes.add(offset).write_volatile(0);
            }
        }

        // No fallible operation remains. Publish ownership and accounting only
        // after the optional scrub has completed under the same lock.
        core::ptr::write_volatile(
            core::ptr::addr_of_mut!(ALLOCATED_BITMAP[word_index]),
            next_allocated_word,
        );
        core::ptr::write_volatile(
            core::ptr::addr_of_mut!(FRAME_BITMAP[word_index]),
            next_bitmap_word,
        );
        core::ptr::write_volatile(
            core::ptr::addr_of_mut!(FREE_FRAMES),
            next_free_frames,
        );
    }
    true
}

/// Boot-time regression for zero-before-release and mapping-pin exclusion.
///
/// The BSP-only test poisons one frame, proves a live mapping pin prevents both
/// scrubbing and release, then unpins it and verifies the recycled frame is
/// completely zero before returning it to the allocator.
/// Verify that contiguous mapping-reference updates reject mixed-validity
/// runs without partially changing any frame's reference count.
fn mapping_batch_reference_transaction_self_test() -> bool {
    let baseline = free_frame_count();
    let Some(reference_metrics_baseline) = mapping_reference_metrics() else {
        return false;
    };
    let overflow_address = u64::MAX & !(PAGE_SIZE as u64 - 1);
    let invalid_inputs_rejected =
        !pin_contiguous_frame_mappings(PAGE_SIZE as u64, 0)
            && !unpin_contiguous_frame_mappings(PAGE_SIZE as u64, 0)
            && !pin_contiguous_frame_mappings(
                PAGE_SIZE as u64,
                MAX_MAPPING_BATCH_FRAMES + 1,
            )
            && !unpin_contiguous_frame_mappings(
                PAGE_SIZE as u64,
                MAX_MAPPING_BATCH_FRAMES + 1,
            )
            && !pin_contiguous_frame_mappings(PAGE_SIZE as u64 + 1, 1)
            && !unpin_contiguous_frame_mappings(PAGE_SIZE as u64 + 1, 1)
            && !pin_contiguous_frame_mappings(overflow_address, 1)
            && !unpin_contiguous_frame_mappings(overflow_address, 1)
            && !pin_contiguous_frame_mappings(overflow_address, 2)
            && !unpin_contiguous_frame_mappings(overflow_address, 2)
            && free_frame_count() == baseline
            && invariants_hold();

    // Aliases must contribute independent mapping references. Two complete
    // batch pins should produce a count of two per frame; each batch unpin
    // drops exactly one reference, and a third unpin must fail atomically.
    let Some(alias_start) = allocate_contiguous_frames(2, 1) else { return false; };
    let alias_second = alias_start + PAGE_SIZE;
    let alias_first_pin = pin_contiguous_frame_mappings(alias_start as u64, 2);
    let alias_second_pin = alias_first_pin
        && pin_contiguous_frame_mappings(alias_start as u64, 2);
    let alias_double_pinned = alias_second_pin
        && allocated_frame_mapping_refs_match(alias_start as u64, 2)
        && allocated_frame_mapping_refs_match(alias_second as u64, 2);
    // The aggregate diagnostic counts mapped frames separately from aliases:
    // these two frames add two mapped frames and four total references.
    let alias_metrics_match = match mapping_reference_metrics() {
        Some(metrics) => {
            metrics.mapped_frames
                == reference_metrics_baseline.mapped_frames.checked_add(2).unwrap_or(u32::MAX)
                && metrics.total_references
                    == reference_metrics_baseline.total_references.checked_add(4).unwrap_or(u32::MAX)
                && metrics.maximum_references >= 2
        }
        None => false,
    };
    let alias_first_unpin = alias_double_pinned
        && unpin_contiguous_frame_mappings(alias_start as u64, 2);
    let alias_single_pinned = alias_first_unpin
        && allocated_frame_mapping_refs_match(alias_start as u64, 1)
        && allocated_frame_mapping_refs_match(alias_second as u64, 1);
    // After one unpin, both frames remain mapped but the aggregate reference
    // total must fall by exactly two; this checks the intermediate transition.
    let alias_single_metrics_match = match mapping_reference_metrics() {
        Some(metrics) => {
            metrics.mapped_frames == reference_metrics_baseline.mapped_frames.checked_add(2).unwrap_or(u32::MAX)
                && metrics.total_references == reference_metrics_baseline.total_references.checked_add(2).unwrap_or(u32::MAX)
                && metrics.maximum_references >= 1
        }
        None => false,
    };
    let alias_second_unpin = alias_single_pinned
        && unpin_contiguous_frame_mappings(alias_start as u64, 2);
    let alias_zero_pinned = alias_second_unpin
        && allocated_frame_mapping_refs_match(alias_start as u64, 0)
        && allocated_frame_mapping_refs_match(alias_second as u64, 0);
    let alias_extra_unpin_rejected = alias_zero_pinned
        && !unpin_contiguous_frame_mappings(alias_start as u64, 2)
        && allocated_frame_mapping_refs_match(alias_start as u64, 0)
        && allocated_frame_mapping_refs_match(alias_second as u64, 0);

    // Recover any valid intermediate state before releasing the fixture. The
    // batch API is expected to leave both frames at the same reference count.
    let alias_recovered = if allocated_frame_mapping_refs_match(alias_start as u64, 0)
        && allocated_frame_mapping_refs_match(alias_second as u64, 0)
    {
        true
    } else if allocated_frame_mapping_refs_match(alias_start as u64, 1)
        && allocated_frame_mapping_refs_match(alias_second as u64, 1)
    {
        unpin_contiguous_frame_mappings(alias_start as u64, 2)
            && allocated_frame_mapping_refs_match(alias_start as u64, 0)
            && allocated_frame_mapping_refs_match(alias_second as u64, 0)
    } else if allocated_frame_mapping_refs_match(alias_start as u64, 2)
        && allocated_frame_mapping_refs_match(alias_second as u64, 2)
    {
        unpin_contiguous_frame_mappings(alias_start as u64, 2)
            && unpin_contiguous_frame_mappings(alias_start as u64, 2)
            && allocated_frame_mapping_refs_match(alias_start as u64, 0)
            && allocated_frame_mapping_refs_match(alias_second as u64, 0)
    } else {
        false
    };
    let alias_fixture_released = alias_recovered
        && free_contiguous_frames(alias_start, 2);

    // A free tail frame must make the complete pin operation fail while the
    // preceding allocated frame remains completely unpinned.
    let Some(pin_start) = allocate_contiguous_frames(2, 1) else { return false; };
    let pin_tail = pin_start + PAGE_SIZE;
    if !free_frame(pin_tail) {
        let _ = free_contiguous_frames(pin_start, 2);
        return false;
    }
    let pin_rejected = !pin_contiguous_frame_mappings(pin_start as u64, 2);
    let pin_unchanged = allocated_frame_mapping_refs_match(pin_start as u64, 0)
        && !mapping_reference_matches(pin_tail as u64);
    // Recover a hypothetical partial pin so a failing regression does not
    // strand the fixture's allocation while the boot self-test reports failure.
    let pin_recovered = if allocated_frame_mapping_refs_match(pin_start as u64, 0) {
        true
    } else if allocated_frame_mapping_refs_match(pin_start as u64, 1) {
        unpin_frame_mapping(pin_start as u64).is_some()
    } else {
        false
    };
    let pin_fixture_released = pin_recovered && free_frame(pin_start);
    if !pin_fixture_released {
        return false;
    }

    // An unpinned tail must make the complete unpin operation fail while the
    // preceding frame retains its original single mapping reference.
    let Some(unpin_start) = allocate_contiguous_frames(2, 1) else {
        return false;
    };
    let unpin_tail = unpin_start + PAGE_SIZE;
    let first_pinned = pin_frame_mapping(unpin_start as u64).is_some();
    let unpin_rejected = first_pinned
        && !unpin_contiguous_frame_mappings(unpin_start as u64, 2);
    let unpin_unchanged = first_pinned
        && allocated_frame_mapping_refs_match(unpin_start as u64, 1)
        && allocated_frame_mapping_refs_match(unpin_tail as u64, 0);
    // Accept either the expected still-pinned state or a fully-unpinned state
    // when recovering from a regression that partially applied the batch.
    let unpin_recovered = if !first_pinned {
        true
    } else if allocated_frame_mapping_refs_match(unpin_start as u64, 1) {
        unpin_frame_mapping(unpin_start as u64).is_some()
    } else {
        allocated_frame_mapping_refs_match(unpin_start as u64, 0)
    };
    let unpin_fixture_released = unpin_recovered
        && free_contiguous_frames(unpin_start, 2);

    invalid_inputs_rejected
        && pin_rejected
        && pin_unchanged
        && alias_double_pinned
        && alias_metrics_match
        && alias_single_pinned
        && alias_single_metrics_match
        && alias_zero_pinned
        && alias_extra_unpin_rejected
        && alias_fixture_released
        && unpin_rejected
        && unpin_unchanged
        && unpin_fixture_released
        && free_frame_count() == baseline
        && mapping_reference_metrics() == Some(reference_metrics_baseline)
        && invariants_hold()
}

pub fn zeroed_release_self_test() -> bool {
    if !crate::paging::paging_is_active() || !invariants_hold() {
        return false;
    }
    let free_before = free_frame_count();
    let Some(address) = allocate_frame() else { return false; };
    if !zeroed_frame_address_valid(address) {
        let _ = free_frame(address);
        return false;
    }

    unsafe { core::ptr::write_bytes(address as *mut u8, 0xA5, PAGE_SIZE as usize); }
    if pin_frame_mapping(address as u64).is_none() {
        let _ = free_frame(address);
        return false;
    }

    let pinned_release_rejected = !free_zeroed_frame(address)
        && allocated_frame_mapping_refs_match(address as u64, 1)
        && (0..PAGE_SIZE as usize).all(|offset| unsafe {
            core::ptr::read_volatile((address as *const u8).add(offset)) == 0xA5
        });
    let unpinned = unpin_frame_mapping(address as u64).is_some();
    let released = unpinned && free_zeroed_frame(address);
    let recycled = if released { allocate_frame() } else { None };
    let same_frame_reused = recycled == Some(address);
    let contents_are_zero = same_frame_reused && (0..PAGE_SIZE as usize).all(|offset| unsafe {
        core::ptr::read_volatile((address as *const u8).add(offset)) == 0
    });
    let recycled_frame_released = recycled.map_or(false, free_frame);
    let batch_reference_transactions_valid = mapping_batch_reference_transaction_self_test();
    pinned_release_rejected
        && unpinned
        && released
        && same_frame_reused
        && contents_are_zero
        && recycled_frame_released
        && batch_reference_transactions_valid
        && free_frame_count() == free_before
        && invariants_hold()
}


/// Release an entire allocator-owned contiguous run as one all-or-nothing operation.
///
/// `address` must be the page-aligned physical start returned by a contiguous
/// allocation, and `count` is its frame count. Every frame must still be
/// allocator-owned and have zero live mapping references. The allocator lock
/// covers validation and publication, so a partially owned, pinned, malformed,
/// or out-of-range run is rejected without releasing any frame.
#[must_use = "check whether the complete contiguous frame run was released"]
pub fn free_contiguous_frames(address: u32, count: usize) -> bool {
    release_contiguous_frames(address, count, false)
}

/// Scrub and release a small contiguous run as one all-or-nothing operation.
///
/// The complete run must be writable through the active identity map, owned by
/// this allocator, and free of mapping references. At most 16 frames (64 KiB)
/// are accepted so volatile scrubbing under the IRQ-safe allocator lock has a
/// bounded critical-section cost. Larger allocations must be retired in
/// bounded chunks. A failed preflight leaves both frame contents and allocator
/// metadata unchanged.
#[must_use = "check whether the complete zeroed contiguous frame run was released"]
pub fn free_zeroed_contiguous_frames(address: u32, count: usize) -> bool {
    if !crate::paging::paging_is_active()
        || !zeroed_contiguous_range_valid(address, count)
    {
        return false;
    }
    release_contiguous_frames(address, count, true)
}

/// Shared contiguous-release transaction. When requested, scrub only after
/// every frame's ownership, pin and accounting preconditions have been checked,
/// but before publishing any frame as free.
fn release_contiguous_frames(address: u32, count: usize, zero_contents: bool) -> bool {
    if count == 0 || count > MAX_FRAMES || address == 0
        || address & (PAGE_SIZE - 1) != 0
    {
        return false;
    }

    let _allocator_guard = ALLOCATOR_LOCK.lock();
    let initialized =
        unsafe { core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) };
    if !initialized {
        return false;
    }

    let first_runtime_frame =
        unsafe { core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME)) };
    let Some(first_frame) = frame_index_for_address(address, first_runtime_frame) else {
        return false;
    };
    let Some(end_frame) = first_frame.checked_add(count) else {
        return false;
    };
    if end_frame > MAX_FRAMES {
        return false;
    }

    let free_frames =
        unsafe { core::ptr::read_volatile(core::ptr::addr_of!(FREE_FRAMES)) };
    let Some(next_free_frames) = free_frames.checked_add(count as u32) else {
        return false;
    };
    if !free_count_within_capacity(next_free_frames, first_runtime_frame) {
        return false;
    }

    // Preflight ownership once per intersecting bitmap word, then inspect
    // mapping pins per frame. This preserves all-or-nothing release while
    // avoiding repeated volatile bitmap loads for every frame in the run.
    let first_word = first_frame / 32;
    let last_word = (end_frame - 1) / 32;
    for word_index in first_word..=last_word {
        let mask = bitmap_range_mask(word_index, first_frame, end_frame);
        let bitmap = unsafe {
            core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[word_index]))
        };
        let allocated = unsafe {
            core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[word_index]))
        };
        if bitmap & mask != mask || allocated & mask != mask {
            return false;
        }
    }
    for frame in first_frame..end_frame {
        let refs = unsafe {
            core::ptr::read_volatile(core::ptr::addr_of!(FRAME_MAPPING_REFS[frame]))
        };
        if refs != 0 {
            return false;
        }
    }

    unsafe {
        if zero_contents {
            // Volatile byte stores keep the scrub observable and complete
            // before any frame is made available to another allocator caller.
            let bytes = address as *mut u8;
            let byte_len = count * PAGE_SIZE as usize;
            for offset in 0..byte_len {
                bytes.add(offset).write_volatile(0);
            }
        }

        // All validation and optional scrubbing have completed while the lock
        // excludes concurrent allocation, release, and mapping-reference edits.
        // Publish each intersecting bitmap word once instead of performing a
        // read/modify/write pair for every frame in a potentially large run.
        let first_word = first_frame / 32;
        let last_word = (end_frame - 1) / 32;
        for word_index in first_word..=last_word {
            let mask = bitmap_range_mask(word_index, first_frame, end_frame);
            let bitmap = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[word_index]));
            let allocated = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[word_index]));
            core::ptr::write_volatile(
                core::ptr::addr_of_mut!(ALLOCATED_BITMAP[word_index]),
                allocated & !mask,
            );
            core::ptr::write_volatile(
                core::ptr::addr_of_mut!(FRAME_BITMAP[word_index]),
                bitmap & !mask,
            );
        }
        core::ptr::write_volatile(
            core::ptr::addr_of_mut!(FREE_FRAMES),
            next_free_frames,
        );
    }
    true
}

/// BSP boot regression for atomic zero-before-release of contiguous runs.
///
/// A live mapping pin on any frame position must reject the entire release
/// without scrubbing any byte. After unpinning, the exact run is recycled with
/// every byte cleared and allocator accounting restored.
pub fn zeroed_contiguous_release_self_test() -> bool {
    if !crate::paging::paging_is_active() || !invariants_hold() {
        return false;
    }
    const FRAME_COUNT: usize = 3;
    let free_before = free_frame_count();
    if free_before < (FRAME_COUNT * 2) as u32 {
        return false;
    }

    // A partially released run must be rejected before the zeroing pass.
    // The still-owned frames and the already-free middle frame must all retain
    // their original bytes; allocator accounting must not change on rejection.
    let Some(partial_address) = allocate_contiguous_frames(FRAME_COUNT, 1) else {
        return false;
    };
    let partial_bytes = FRAME_COUNT * PAGE_SIZE as usize;
    unsafe {
        core::ptr::write_bytes(partial_address as *mut u8, 0x6B, partial_bytes);
    }
    let partial_middle = partial_address + PAGE_SIZE;
    let middle_released = free_frame(partial_middle);
    let partial_free_count = free_frame_count();
    let partial_rejected = middle_released
        && !free_zeroed_contiguous_frames(partial_address, FRAME_COUNT)
        && free_frame_count() == partial_free_count
        && (0..partial_bytes).all(|offset| unsafe {
            core::ptr::read_volatile((partial_address as *const u8).add(offset)) == 0x6B
        });
    let partial_edges_released = free_frame(partial_address)
        && free_frame(partial_address + 2 * PAGE_SIZE);
    let partial_fixture_restored = partial_rejected
        && partial_edges_released
        && free_frame_count() == free_before
        && invariants_hold();
    if !partial_fixture_restored {
        return false;
    }

    // A live mapping reference on any frame must reject the complete run.
    // Sweep every position so edge frames receive the same all-or-nothing
    // protection as interior frames.
    for pinned_index in 0..FRAME_COUNT {
        let Some(address) = allocate_contiguous_frames(FRAME_COUNT, 1) else {
            return false;
        };
        if !zeroed_contiguous_range_valid(address, FRAME_COUNT) {
            let _ = free_contiguous_frames(address, FRAME_COUNT);
            return false;
        }

        let byte_len = FRAME_COUNT * PAGE_SIZE as usize;
        unsafe { core::ptr::write_bytes(address as *mut u8, 0xA5, byte_len); }
        let pinned_frame = address as u64 + (pinned_index * PAGE_SIZE as usize) as u64;
        if pin_frame_mapping(pinned_frame).is_none() {
            let _ = free_contiguous_frames(address, FRAME_COUNT);
            return false;
        }

        let pinned_release_rejected = !free_zeroed_contiguous_frames(address, FRAME_COUNT)
            && free_frame_count() == free_before - FRAME_COUNT as u32
            && allocated_frame_mapping_refs_match(pinned_frame, 1)
            && (0..byte_len).all(|offset| unsafe {
                core::ptr::read_volatile((address as *const u8).add(offset)) == 0xA5
            });
        let unpinned = unpin_frame_mapping(pinned_frame).is_some();
        let released = unpinned && free_zeroed_contiguous_frames(address, FRAME_COUNT);
        let recycled = if released {
            allocate_contiguous_frames(FRAME_COUNT, 1)
        } else {
            None
        };
        let same_run_reused = recycled == Some(address);
        let contents_are_zero = same_run_reused && (0..byte_len).all(|offset| unsafe {
            core::ptr::read_volatile((address as *const u8).add(offset)) == 0
        });
        let recycled_run_released = recycled.map_or(false, |run| {
            free_contiguous_frames(run, FRAME_COUNT)
        });

        if !(pinned_release_rejected
            && unpinned
            && released
            && same_run_reused
            && contents_are_zero
            && recycled_run_released
            && free_frame_count() == free_before
            && invariants_hold())
        {
            return false;
        }
    }

    partial_fixture_restored
        && free_frame_count() == free_before
        && invariants_hold()
}

/// Pin an allocator-owned physical frame/// Pin an allocator-owned physical frame while a kernel mapping exposes it.
/// Free frames are rejected; reserved and out-of-window device frames need no
/// allocator reference. Multiple virtual aliases are reference-counted.
pub(crate) fn pin_frame_mapping(address: u64) -> Option<()> {
    if address == 0 || address & (PAGE_SIZE as u64 - 1) != 0 { return None; }
    if address > u32::MAX as u64 { return Some(()); }
    let _guard = ALLOCATOR_LOCK.lock();
    if !unsafe { core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) } {
        return None;
    }
    let first = unsafe { core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME)) };
    if !runtime_frame_boundary_valid(first) { return None; }
    let frame = (address as u32 / PAGE_SIZE) as usize;
    if frame >= MAX_FRAMES { return Some(()); }
    unsafe {
        let mask = 1u32 << (frame % 32);
        let bitmap = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[frame / 32]));
        let allocated = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[frame / 32]));
        let refs = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_MAPPING_REFS[frame]));
        let is_reserved = bitmap & mask != 0;
        let is_allocated = allocated & mask != 0;
        if frame < first {
            return if reserved_frame_mapping_state_valid(is_reserved, is_allocated, refs) {
                Some(())
            } else {
                None
            };
        }
        let next = mapping_pin_transition(is_reserved, is_allocated, refs)?;
        if is_allocated {
            core::ptr::write_volatile(core::ptr::addr_of_mut!(FRAME_MAPPING_REFS[frame]), next);
        }
    }
    Some(())
}

/// Drop one allocator mapping reference after the PTE and local TLB entry are gone.
/// Reserved/device frames do not participate in allocator ownership.
pub(crate) fn unpin_frame_mapping(address: u64) -> Option<()> {
    if address == 0 || address & (PAGE_SIZE as u64 - 1) != 0 { return None; }
    if address > u32::MAX as u64 { return Some(()); }
    let _guard = ALLOCATOR_LOCK.lock();
    if !unsafe { core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) } {
        return None;
    }
    let first = unsafe { core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME)) };
    if !runtime_frame_boundary_valid(first) { return None; }
    let frame = (address as u32 / PAGE_SIZE) as usize;
    if frame >= MAX_FRAMES { return Some(()); }
    unsafe {
        let mask = 1u32 << (frame % 32);
        let bitmap = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[frame / 32]));
        let allocated = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[frame / 32]));
        let refs = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_MAPPING_REFS[frame]));
        let is_reserved = bitmap & mask != 0;
        let is_allocated = allocated & mask != 0;
        if frame < first {
            return if reserved_frame_mapping_state_valid(is_reserved, is_allocated, refs) {
                Some(())
            } else {
                None
            };
        }
        let next = mapping_unpin_transition(is_reserved, is_allocated, refs)?;
        if is_allocated {
            core::ptr::write_volatile(core::ptr::addr_of_mut!(FRAME_MAPPING_REFS[frame]), next);
        }
    }
    Some(())
}

/// Atomically add mapping references for a bounded contiguous physical run.
///
/// All frame states are validated under one allocator lock before any counter
/// changes. Reserved and unmanaged device pages remain uncounted; allocator
/// owned frames receive exactly one reference each. The operation is bounded
/// to 16 pages and is used by the paging batch-map transaction.
pub(crate) fn pin_contiguous_frame_mappings(address: u64, count: usize) -> bool {
    adjust_contiguous_frame_mappings(address, count, true)
}

/// Atomically drop mapping references after the corresponding PTEs have been
/// cleared and their local TLB entries invalidated.
pub(crate) fn unpin_contiguous_frame_mappings(address: u64, count: usize) -> bool {
    adjust_contiguous_frame_mappings(address, count, false)
}

fn adjust_contiguous_frame_mappings(address: u64, count: usize, pin: bool) -> bool {
    if address == 0
        || address & (PAGE_SIZE as u64 - 1) != 0
        || count == 0
        || count > MAX_MAPPING_BATCH_FRAMES
    {
        return false;
    }
    // Validate the exclusive end of the complete byte range, not only
    // the start address of its final page. A final page at the top of the
    // u64 address space has no representable exclusive end and must be rejected.
    let Some(byte_length) = (count as u64).checked_mul(PAGE_SIZE as u64) else {
        return false;
    };
    if address.checked_add(byte_length).is_none() {
        return false;
    }

    let _guard = ALLOCATOR_LOCK.lock();
    if !unsafe { core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) } {
        return false;
    }
    let first = unsafe { core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME)) };
    if !runtime_frame_boundary_valid(first) {
        return false;
    }

    // Stage every owned-frame update before publishing any counter. The
    // bounded arrays also let the commit phase avoid fresh metadata reads or
    // fallible transition calculations after the first write.
    let mut frames_to_update = [usize::MAX; MAX_MAPPING_BATCH_FRAMES];
    let mut next_references = [0u16; MAX_MAPPING_BATCH_FRAMES];

    for index in 0..count {
        let page_offset = index as u64 * PAGE_SIZE as u64;
        let page_address = address + page_offset;
        if page_address > u32::MAX as u64 {
            continue;
        }
        let frame = (page_address as u32 / PAGE_SIZE) as usize;
        if frame >= MAX_FRAMES {
            continue;
        }

        let mask = 1u32 << (frame % 32);
        let bitmap = unsafe {
            core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[frame / 32]))
        };
        let allocated = unsafe {
            core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[frame / 32]))
        };
        let refs = unsafe {
            core::ptr::read_volatile(core::ptr::addr_of!(FRAME_MAPPING_REFS[frame]))
        };
        let reserved = bitmap & mask != 0;
        let owned = allocated & mask != 0;

        if frame < first {
            if !reserved_frame_mapping_state_valid(reserved, owned, refs) {
                return false;
            }
            continue;
        }

        let Some(next) = (if pin {
            mapping_pin_transition(reserved, owned, refs)
        } else {
            mapping_unpin_transition(reserved, owned, refs)
        }) else {
            return false;
        };

        if owned {
            frames_to_update[index] = frame;
            next_references[index] = next;
        }
    }

    // No operation in this publication phase can fail: every frame index and
    // reference transition was validated while ALLOCATOR_LOCK was held.
    for index in 0..count {
        let frame = frames_to_update[index];
        if frame != usize::MAX {
            unsafe {
                core::ptr::write_volatile(
                    core::ptr::addr_of_mut!(FRAME_MAPPING_REFS[frame]),
                    next_references[index],
                );
            }
        }
    }
    true
}

/// Confirm that a page-table mapping is backed by a valid allocator state.
/// Physical frames outside the allocator's managed window are caller-owned
/// reserved/device memory and intentionally have no allocator reference count.
pub(crate) fn mapping_reference_matches(address: u64) -> bool {
    if address == 0 || address & (PAGE_SIZE as u64 - 1) != 0 { return false; }
    if address > u32::MAX as u64 { return true; }
    let _allocator_guard = ALLOCATOR_LOCK.lock();
    unsafe {
        if !core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) {
            return false;
        }
        let first = core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME));
        if !runtime_frame_boundary_valid(first) { return false; }
        let frame = (address as u32 / PAGE_SIZE) as usize;
        // Frames beyond the tracked array are caller-owned reserved/device memory.
        // The reserved prefix is tracked too, so validate its reservation and zero-pin
        // state instead of bypassing the same consistency check used for runtime frames.
        if frame >= MAX_FRAMES { return true; }
        let mask = 1u32 << (frame % 32);
        let bitmap = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[frame / 32]));
        let allocated = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[frame / 32]));
        let refs = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_MAPPING_REFS[frame]));
        mapping_query_state_valid(bitmap & mask != 0, allocated & mask != 0, refs)
    }
}

/// Check the exact mapping-pin count for a live allocator-owned frame.
/// Reserved and unmanaged pages are intentionally excluded: this diagnostic
/// is used by paging self-tests to verify the complete alias pin lifecycle.
pub(crate) fn allocated_frame_mapping_refs_match(address: u64, expected: u16) -> bool {
    if address == 0 || address > u32::MAX as u64
        || address & (PAGE_SIZE as u64 - 1) != 0
    {
        return false;
    }
    let _allocator_guard = ALLOCATOR_LOCK.lock();
    unsafe {
        if !core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) {
            return false;
        }
        let first = core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME));
        let Some(frame) = frame_index_for_address(address as u32, first) else {
            return false;
        };
        let mask = 1u32 << (frame % 32);
        let bitmap = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[frame / 32]));
        let allocated = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[frame / 32]));
        let refs = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_MAPPING_REFS[frame]));
        bitmap & mask != 0 && allocated & mask != 0 && refs == expected
    }
}

/// Validate the physical-frame bitmap, allocation ownership map and free count.
///
/// This is an O(MAX_FRAMES / 32) diagnostic intended for boot self-tests and
/// fault investigation, not for the allocation fast path.
/// Validate all allocator metadata while the caller holds ALLOCATOR_LOCK.
/// This can run before ALLOCATOR_INITIALIZED is published, so malformed boot
/// maps fail initialization instead of exposing a partially trusted allocator.
unsafe fn allocator_metadata_matches(first_frame: usize, expected_free: u32) -> bool {
    if !runtime_frame_boundary_valid(first_frame)
        || !free_count_within_capacity(expected_free, first_frame)
    {
        return false;
    }

    let first_word = first_frame / 32;
    let first_bit = first_frame % 32;
    let reserved_prefix_mask = if first_bit == 0 {
        0
    } else {
        (1u32 << first_bit) - 1
    };
    let mut counted_free = 0u32;

    for word_index in 0..BITMAP_WORDS {
        let bitmap = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[word_index]));
        let allocated = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[word_index]));

        // Reservation, allocation ownership and mapping pins form one
        // per-frame invariant, including frames that are not currently mapped.
        for bit in 0..32 {
            let frame = word_index * 32 + bit;
            let refs = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_MAPPING_REFS[frame]));
            let mask = 1u32 << bit;
            if !frame_metadata_state_valid(
                bitmap & mask != 0,
                allocated & mask != 0,
                refs,
            ) {
                return false;
            }
        }

        // Every frame below the runtime boundary is permanently reserved.
        if word_index < first_word && (bitmap != u32::MAX || allocated != 0) {
            return false;
        }
        if word_index == first_word && first_bit != 0
            && (bitmap & reserved_prefix_mask != reserved_prefix_mask
                || allocated & reserved_prefix_mask != 0)
        {
            return false;
        }

        let word_free = eligible_free_bits(word_index, first_frame, bitmap, allocated)
            .count_ones();
        let Some(next_counted_free) = checked_free_count_add(counted_free, word_free) else {
            return false;
        };
        counted_free = next_counted_free;
    }

    counted_free == expected_free
}

/// Validate the initialized allocator's complete bitmap, ownership and count.
pub fn invariants_hold() -> bool {
    let _allocator_guard = ALLOCATOR_LOCK.lock();
    unsafe {
        if !core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) {
            return false;
        }
        let first_frame = core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME));
        let free_frames = core::ptr::read_volatile(core::ptr::addr_of!(FREE_FRAMES));
        allocator_metadata_matches(first_frame, free_frames)
    }
}

pub fn free_frame_count() -> u32 {
    let _allocator_guard = ALLOCATOR_LOCK.lock();
    unsafe { core::ptr::read_volatile(core::ptr::addr_of!(FREE_FRAMES)) }
}

/// Return a consistent free/allocated/reserved capacity snapshot after a full invariant audit.
pub fn allocator_metrics() -> Option<AllocatorMetrics> {
    let _allocator_guard = ALLOCATOR_LOCK.lock();
    unsafe {
        if !core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) { return None; }
        let first = core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME));
        let free = core::ptr::read_volatile(core::ptr::addr_of!(FREE_FRAMES));
        if !allocator_metadata_matches(first, free) { return None; }
        let mut allocated = 0u32;
        let first_word = first / 32;
        let mut word = first_word;
        while word < BITMAP_WORDS {
            let mut bits = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[word]));
            if word == first_word && first % 32 != 0 { bits &= u32::MAX << (first % 32); }
            allocated = allocated.checked_add(bits.count_ones())?;
            word += 1;
        }
        let managed = (MAX_FRAMES - first) as u32;
        let reserved = managed.checked_sub(free.checked_add(allocated)?)?;
        Some(AllocatorMetrics { managed_frames: managed, free_frames: free, allocated_frames: allocated, reserved_frames: reserved })
    }
}

/// Audit mapping references across every allocator-managed runtime frame.
///
/// The allocator lock covers metadata validation and the complete scan, so the
/// returned totals describe one consistent allocator state. Reserved boot
/// frames are excluded. `mapped_frames` counts allocated frames with at least
/// one live mapping; `total_references` includes aliases, and
/// `maximum_references` reports the largest per-frame alias count. `None`
/// indicates an uninitialized allocator, inconsistent metadata, or checked
/// accounting overflow. This O(MAX_FRAMES) diagnostic is not an allocation fast path.
pub fn mapping_reference_metrics() -> Option<MappingReferenceMetrics> {
    let _allocator_guard = ALLOCATOR_LOCK.lock();
    unsafe {
        if !core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) {
            return None;
        }
        let first_frame = core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME));
        let free_frames = core::ptr::read_volatile(core::ptr::addr_of!(FREE_FRAMES));
        if !allocator_metadata_matches(first_frame, free_frames) {
            return None;
        }

        let mut metrics = MappingReferenceMetrics {
            mapped_frames: 0,
            total_references: 0,
            maximum_references: 0,
        };
        let mut frame = first_frame;
        while frame < MAX_FRAMES {
            let refs = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_MAPPING_REFS[frame]));
            if refs != 0 {
                let word = frame / 32;
                let mask = 1u32 << (frame % 32);
                let allocated = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[word]));
                if allocated & mask == 0 {
                    return None;
                }
                metrics.mapped_frames = metrics.mapped_frames.checked_add(1)?;
                metrics.total_references = metrics.total_references.checked_add(refs as u32)?;
                if refs > metrics.maximum_references {
                    metrics.maximum_references = refs;
                }
            }
            frame += 1;
        }
        Some(metrics)
    }
}

/// Return a consistent fragmentation snapshot of the initialized frame allocator.
///
/// The allocator lock is held for the complete scan, so concurrent allocations
/// cannot split or merge runs halfway through the snapshot. None means the
/// allocator is uninitialized or its ownership/accounting metadata is invalid.
/// This O(MAX_FRAMES / 32) diagnostic is not an allocation fast path.
pub fn free_run_metrics() -> Option<FreeRunMetrics> {
    let _allocator_guard = ALLOCATOR_LOCK.lock();
    unsafe {
        if !core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATOR_INITIALIZED)) {
            return None;
        }
        let first_frame = core::ptr::read_volatile(core::ptr::addr_of!(FIRST_RUNTIME_FRAME));
        let free_frames = core::ptr::read_volatile(core::ptr::addr_of!(FREE_FRAMES));
        if !allocator_metadata_matches(first_frame, free_frames) {
            return None;
        }

        let mut scan = empty_free_run_scan();
        let first_word = first_frame / 32;
        let mut word_index = first_word;
        while word_index < BITMAP_WORDS {
            let bitmap = core::ptr::read_volatile(core::ptr::addr_of!(FRAME_BITMAP[word_index]));
            let allocated = core::ptr::read_volatile(core::ptr::addr_of!(ALLOCATED_BITMAP[word_index]));
            let available = eligible_free_bits(word_index, first_frame, bitmap, allocated);
            scan = free_run_scan_word(scan, available);
            word_index += 1;
        }

        let metrics = finish_free_run_word_scan(scan);
        if metrics.free_frames == free_frames { Some(metrics) } else { None }
    }
}
