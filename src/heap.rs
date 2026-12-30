//! Fixed-capacity kernel heap backed by a page-aligned BSS arena.
//!
//! The allocator is available only after explicit initialization, after PAE
//! paging is active. It uses 16-byte bitmap units and checked in-band metadata.
//! The fixed 256 KiB arena does not yet grow by mapping additional frames.
use crate::sync::IrqSpinLock;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr;
use core::sync::atomic::{AtomicBool, Ordering};

const HEAP_BYTES: usize = 256 * 1024;
const UNIT: usize = 16;
const UNITS: usize = HEAP_BYTES / UNIT;
const WORDS: usize = UNITS / 32;
const CHECKSUM_SEED: u32 = 0x4C49_4F4E;

#[repr(align(4096))]
struct HeapStorage([u8; HEAP_BYTES]);
static mut STORAGE: HeapStorage = HeapStorage([0; HEAP_BYTES]);
static READY: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
#[repr(C)]
struct Header {
    checksum: u32,
    start: u32,
    slots: u32,
    offset: u32,
    size: u32,
    alignment: u32,
}
const HEADER_BYTES: usize = core::mem::size_of::<Header>();
const _: [(); 24] = [(); HEADER_BYTES];
const _: [(); UNITS] = [(); WORDS * 32];
const fn bitmap_range_mask(bit_offset: usize, width: usize) -> u32 {
    if width == 32 { u32::MAX } else { ((1u32 << width) - 1) << bit_offset }
}
const _: [(); 1] = [(); (bitmap_range_mask(0, 32) == u32::MAX) as usize];
const _: [(); 1] = [(); (bitmap_range_mask(28, 4) == 0xF000_0000) as usize];
const _: [(); 1] = [(); (bitmap_range_mask(31, 1) == 0x8000_0000) as usize];


fn allocation_header_checksum(
    address: usize,
    start: u32,
    slots: u32,
    offset: u32,
    size: u32,
    alignment: u32,
) -> u32 {
    let mut checksum = CHECKSUM_SEED ^ (address as u32).rotate_left(5);
    for value in [start, slots, offset, size, alignment] {
        checksum = (checksum ^ value).rotate_left(7).wrapping_mul(0x9E37_79B1);
    }
    checksum ^ 0xA5C3_6D27
}

enum ReallocationPlan {
    Complete(*mut u8),
    Move { replacement: *mut u8, copy_bytes: usize },
    Failed,
}

struct State { bitmap: [u32; WORDS] }
impl State {
    const fn new() -> Self { Self { bitmap: [0; WORDS] } }

    fn used(&self, slot: usize) -> bool {
        self.bitmap[slot / 32] & (1 << (slot % 32)) != 0
    }

    /// Find the first occupied slot in a half-open range using word-sized reads.
    fn first_occupied_in_range(&self, mut first: usize, end: usize) -> Option<usize> {
        while first < end {
            let word_index = first / 32;
            let bit_offset = first % 32;
            let word_end = core::cmp::min(end, (word_index + 1) * 32);
            let mask = bitmap_range_mask(bit_offset, word_end - first);
            let occupied = self.bitmap[word_index] & mask;
            if occupied != 0 {
                return Some(word_index * 32 + occupied.trailing_zeros() as usize);
            }
            first = word_end;
        }
        None
    }

    /// Update a half-open slot range a bitmap word at a time.
    /// Callers hold STATE's lock and provide a range within the fixed arena.
    fn set_range(&mut self, mut first: usize, end: usize, value: bool) {
        while first < end {
            let word_index = first / 32;
            let bit_offset = first % 32;
            let word_end = core::cmp::min(end, (word_index + 1) * 32);
            let width = word_end - first;
            let mask = bitmap_range_mask(bit_offset, width);
            if value { self.bitmap[word_index] |= mask; }
            else { self.bitmap[word_index] &= !mask; }
            first = word_end;
        }
    }


    fn occupied_slots(&self) -> usize {
        self.bitmap.iter().map(|word| word.count_ones() as usize).sum()
    }

    fn allocate(&mut self, base: usize, layout: Layout) -> *mut u8 {
        if layout.size() == 0 || layout.size() > u32::MAX as usize || layout.align() > u32::MAX as usize {
            return ptr::null_mut();
        }
        let size = layout.size();
        let Some(heap_end) = base.checked_add(HEAP_BYTES) else { return ptr::null_mut(); };
        let mut start = 0usize;
        while start < UNITS {
            let Some(block_start) = start.checked_mul(UNIT).and_then(|v| base.checked_add(v)) else {
                return ptr::null_mut();
            };
            let Some(minimum) = block_start.checked_add(HEADER_BYTES) else { return ptr::null_mut(); };
            let Some(data) = align_up(minimum, layout.align()) else { return ptr::null_mut(); };
            let Some(end) = data.checked_add(size) else { return ptr::null_mut(); };
            if end > heap_end { return ptr::null_mut(); }
            let Some(span) = end.checked_sub(block_start).and_then(|v| v.checked_add(UNIT - 1)) else {
                return ptr::null_mut();
            };
            let slots = span / UNIT;
            let Some(limit) = start.checked_add(slots) else { return ptr::null_mut(); };
            if slots == 0 || limit > UNITS { return ptr::null_mut(); }

            if let Some(occupied) = self.first_occupied_in_range(start, limit) {
                start = occupied + 1;
                continue;
            }

            let Some(offset) = data.checked_sub(block_start) else { return ptr::null_mut(); };
            if offset > u32::MAX as usize { return ptr::null_mut(); }
            self.set_range(start, limit, true);
            let header_start = start as u32;
            let header_slots = slots as u32;
            let header_offset = offset as u32;
            let header_size = layout.size() as u32;
            let header_alignment = layout.align() as u32;
            let header = Header {
                checksum: allocation_header_checksum(
                    data, header_start, header_slots, header_offset,
                    header_size, header_alignment,
                ),
                start: header_start,
                slots: header_slots,
                offset: header_offset,
                size: header_size,
                alignment: header_alignment,
            };
            // Low-alignment requests can place this private header unaligned.
            unsafe { ptr::write_unaligned((data - HEADER_BYTES) as *mut Header, header); }
            return data as *mut u8;
        }
        ptr::null_mut()
    }

    /// Validate an allocation header and return its owned bitmap span.
    fn allocation_span(&self, base: usize, pointer: *mut u8, layout: Layout) -> Option<(usize, usize)> {
        if pointer.is_null() || layout.size() == 0 || layout.size() > u32::MAX as usize
            || layout.align() > u32::MAX as usize { return None; }
        let address = pointer as usize;
        let heap_end = base.checked_add(HEAP_BYTES)?;
        let minimum = base.checked_add(HEADER_BYTES)?;
        if address < minimum || address >= heap_end || address % layout.align() != 0 {
            return None;
        }
        let header_address = address.checked_sub(HEADER_BYTES)?;
        if header_address < base { return None; }
        let header = unsafe { ptr::read_unaligned(header_address as *const Header) };
        if header.checksum != allocation_header_checksum(
            address, header.start, header.slots, header.offset,
            header.size, header.alignment,
        ) || header.size != layout.size() as u32
            || header.alignment != layout.align() as u32 { return None; }

        let start = header.start as usize;
        let slots = header.slots as usize;
        let offset = header.offset as usize;
        let limit = start.checked_add(slots)?;
        if slots == 0 || limit > UNITS || offset < HEADER_BYTES { return None; }
        let block_start = start.checked_mul(UNIT)?.checked_add(base)?;
        if block_start.checked_add(offset) != Some(address) { return None; }
        let block_end = slots.checked_mul(UNIT)?.checked_add(block_start)?;
        let allocation_end = address.checked_add(layout.size())?;
        let expected_slots = offset.checked_add(layout.size())?.checked_add(UNIT - 1)? / UNIT;
        if allocation_end > block_end || expected_slots != slots { return None; }
        for slot in start..limit { if !self.used(slot) { return None; } }
        Some((start, slots))
    }

    fn deallocate(&mut self, base: usize, pointer: *mut u8, layout: Layout) -> bool {
        let Some((start, slots)) = self.allocation_span(base, pointer, layout) else {
            return false;
        };
        let limit = start + slots;
        self.set_range(start, limit, false);
        let header_address = (pointer as usize) - HEADER_BYTES;
        unsafe { ptr::write_unaligned(header_address as *mut u32, 0); }
        true
    }

    /// Prepare a resize while holding the allocator lock.
    ///
    /// The moving path reserves a replacement but deliberately leaves the old
    /// allocation live. Payload copying and final retirement happen after the
    /// lock is released, so a large copy cannot keep local interrupts disabled.
    fn prepare_reallocation(&mut self, base: usize, pointer: *mut u8, old_layout: Layout, new_layout: Layout) -> ReallocationPlan {
        let Some((start, old_slots)) = self.allocation_span(base, pointer, old_layout) else {
            return ReallocationPlan::Failed;
        };
        let address = pointer as usize;
        let header_address = address - HEADER_BYTES;
        let mut header = unsafe { ptr::read_unaligned(header_address as *const Header) };
        let offset = header.offset as usize;
        let Some(required_bytes) = offset.checked_add(new_layout.size()) else { return ReallocationPlan::Failed; };
        let Some(required_slots) = required_bytes.checked_add(UNIT - 1).map(|v| v / UNIT) else { return ReallocationPlan::Failed; };
        let Some(limit) = start.checked_add(required_slots) else { return ReallocationPlan::Failed; };

        if required_slots <= old_slots {
            self.set_range(start + required_slots, start + old_slots, false);
            header.slots = required_slots as u32;
            header.size = new_layout.size() as u32;
            header.checksum = allocation_header_checksum(address, header.start, header.slots, header.offset, header.size, header.alignment);
            unsafe { ptr::write_unaligned(header_address as *mut Header, header); }
            return ReallocationPlan::Complete(pointer);
        }

        if limit <= UNITS && (start + old_slots..limit).all(|slot| !self.used(slot)) {
            self.set_range(start + old_slots, limit, true);
            header.slots = required_slots as u32;
            header.size = new_layout.size() as u32;
            header.checksum = allocation_header_checksum(address, header.start, header.slots, header.offset, header.size, header.alignment);
            unsafe { ptr::write_unaligned(header_address as *mut Header, header); }
            return ReallocationPlan::Complete(pointer);
        }

        let replacement = self.allocate(base, new_layout);
        if replacement.is_null() {
            ReallocationPlan::Failed
        } else {
            ReallocationPlan::Move { replacement, copy_bytes: core::cmp::min(old_layout.size(), new_layout.size()) }
        }
    }
}

static STATE: IrqSpinLock<State> = IrqSpinLock::new(State::new());
pub struct KernelAllocator;
#[global_allocator]
static ALLOCATOR: KernelAllocator = KernelAllocator;

fn base() -> usize {
    unsafe { core::ptr::addr_of_mut!(STORAGE.0) as *mut u8 as usize }
}
fn align_up(value: usize, alignment: usize) -> Option<usize> {
    let mask = alignment.checked_sub(1)?;
    value.checked_add(mask).map(|v| v & !mask)
}

/// Initialize the heap once, after PAE identity mapping is active.
pub(crate) fn initialize() -> bool {
    let mut state = STATE.lock();
    if READY.load(Ordering::Relaxed) { return false; }
    state.bitmap = [0; WORDS];
    READY.store(true, Ordering::Release);
    true
}

pub fn is_initialized() -> bool { READY.load(Ordering::Acquire) }

/// Occupied arena bytes, including headers and alignment padding.
pub fn allocated_bytes() -> usize {
    if !is_initialized() { return 0; }
    STATE.lock().occupied_slots() * UNIT
}

/// Resize an existing heap allocation while preserving its contents.
///
/// On invalid input or allocation failure, null is returned and the original
/// allocation remains valid and unchanged. A zero new size is rejected.
///
/// # Safety
/// Pointer and old_layout must describe a live allocation from this allocator.
/// No other reference may access the allocation during this call.
pub unsafe fn reallocate(pointer: *mut u8, old_layout: Layout, new_size: usize) -> *mut u8 {
    if !READY.load(Ordering::Acquire) || new_size == 0 {
        return ptr::null_mut();
    }
    let Ok(new_layout) = Layout::from_size_align(new_size, old_layout.align()) else {
        return ptr::null_mut();
    };
    let arena = base();
    let plan = {
        let mut state = STATE.lock();
        state.prepare_reallocation(arena, pointer, old_layout, new_layout)
    };
    match plan {
        ReallocationPlan::Complete(result) => result,
        ReallocationPlan::Failed => ptr::null_mut(),
        ReallocationPlan::Move { replacement, copy_bytes } => {
            // Both blocks remain exclusively owned while the allocator lock is
            // released; the replacement is not exposed until copying finishes.
            unsafe { ptr::copy_nonoverlapping(pointer, replacement, copy_bytes); }
            let mut state = STATE.lock();
            if state.deallocate(arena, pointer, old_layout) {
                replacement
            } else {
                let _ = state.deallocate(arena, replacement, new_layout);
                ptr::null_mut()
            }
        }
    }
}

unsafe impl GlobalAlloc for KernelAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !READY.load(Ordering::Acquire) { return ptr::null_mut(); }
        STATE.lock().allocate(base(), layout)
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        if READY.load(Ordering::Acquire) && !pointer.is_null() {
            let _ = STATE.lock().deallocate(base(), pointer, layout);
        }
    }

    /// Use the kernel heap's checked resize path for standard allocator clients.
    ///
    /// # Safety
    /// The pointer and layout must describe a live allocation from this allocator,
    /// and no other reference may access it during the resize.
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        unsafe { reallocate(pointer, layout, new_size) }
    }
}

/// Compare a live allocator bitmap with a snapshot without lowering the
/// operation to an external libc-style byte-comparison routine.
#[inline(never)]
fn bitmap_matches_snapshot(state: &State, snapshot: &[u32; WORDS]) -> bool {
    let mut index = 0;
    while index < WORDS {
        let current = unsafe { ptr::read_volatile(state.bitmap.as_ptr().add(index)) };
        let expected = unsafe { ptr::read_volatile(snapshot.as_ptr().add(index)) };
        if current != expected { return false; }
        index += 1;
    }
    true
}

/// Reject an invalid deallocation request without changing allocator ownership.
fn deallocation_rejected_without_bitmap_mutation(pointer: *mut u8, layout: Layout) -> bool {
    let mut state = STATE.lock();
    let mut before = [0u32; WORDS];
    for index in 0..WORDS {
        let value = unsafe { ptr::read_volatile(state.bitmap.as_ptr().add(index)) };
        unsafe { ptr::write_volatile(before.as_mut_ptr().add(index), value); }
    }
    let accepted = state.deallocate(base(), pointer, layout);
    !accepted && bitmap_matches_snapshot(&state, &before)
}

/// Corrupt every individual header bit and prove that failed validation
/// leaves the complete allocator bitmap unchanged.
fn header_corruption_self_test(pointer: *mut u8, layout: Layout) -> bool {
    let Some(header_address) = (pointer as usize).checked_sub(HEADER_BYTES) else {
        return false;
    };
    let header_ptr = header_address as *mut Header;
    let original = unsafe { ptr::read_unaligned(header_ptr) };
    let mut valid = true;

    // Exercise every single-bit mutation in every header word. This catches
    // checksum or validation drift that a low-bit-only fixture could miss.
    for field in 0..6 {
        for bit in 0..u32::BITS {
            let mask = 1u32 << bit;
            let mut corrupted = original;
            match field {
                0 => corrupted.checksum ^= mask,
                1 => corrupted.start ^= mask,
                2 => corrupted.slots ^= mask,
                3 => corrupted.offset ^= mask,
                4 => corrupted.size ^= mask,
                5 => corrupted.alignment ^= mask,
                _ => return false,
            }
            unsafe { ptr::write_unaligned(header_ptr, corrupted); }
            let rejected_without_bitmap_mutation =
                deallocation_rejected_without_bitmap_mutation(pointer, layout);
            unsafe { ptr::write_unaligned(header_ptr, original); }
            if !rejected_without_bitmap_mutation {
                valid = false;
                break;
            }
        }
        if !valid {
            break;
        }
    }
    unsafe { ptr::write_unaligned(header_ptr, original); }
    valid
}

/// Exercise structural metadata validation after recomputing the non-cryptographic checksum.
///
/// This ensures deallocation's range and layout checks are independently exercised,
/// rather than relying only on checksum mismatch to reject malformed headers.
fn header_structure_self_test(pointer: *mut u8, layout: Layout) -> bool {
    let Some(header_address) = (pointer as usize).checked_sub(HEADER_BYTES) else {
        return false;
    };
    let header_ptr = header_address as *mut Header;
    let original = unsafe { ptr::read_unaligned(header_ptr) };
    let mut candidates = [original; 7];

    candidates[0].slots = 0;
    candidates[1].start = UNITS as u32;
    candidates[2].offset = (HEADER_BYTES - 1) as u32;
    candidates[3].offset = original.offset + UNIT as u32;
    candidates[4].slots = 1;
    candidates[5].size = original.size + 1;
    candidates[6].alignment = (layout.align() * 2) as u32;

    for candidate in candidates.iter_mut() {
        candidate.checksum = allocation_header_checksum(
            pointer as usize,
            candidate.start,
            candidate.slots,
            candidate.offset,
            candidate.size,
            candidate.alignment,
        );
    }

    let mut valid = true;
    for candidate in candidates.iter() {
        unsafe { ptr::write_unaligned(header_ptr, *candidate); }
        let rejected_without_bitmap_mutation =
            deallocation_rejected_without_bitmap_mutation(pointer, layout);
        unsafe { ptr::write_unaligned(header_ptr, original); }
        if !rejected_without_bitmap_mutation {
            valid = false;
            break;
        }
    }
    unsafe { ptr::write_unaligned(header_ptr, original); }
    valid
}

/// Exercise first-fit reuse across a fragmented set of live allocations.
fn fragmentation_self_test() -> bool {
    const COUNT: usize = 8;
    const SIZES: [usize; COUNT] = [24, 48, 80, 112, 160, 208, 272, 320];
    const ALIGNS: [usize; COUNT] = [16, 32, 64, 16, 32, 64, 16, 32];
    let mut allocations = [ptr::null_mut(); COUNT];
    let mut original_addresses = [0usize; COUNT];
    let mut valid = true;

    for index in 0..COUNT {
        let layout = match Layout::from_size_align(SIZES[index], ALIGNS[index]) {
            Ok(value) => value,
            Err(_) => return false,
        };
        allocations[index] = unsafe { ALLOCATOR.alloc(layout) };
        if allocations[index].is_null() {
            valid = false;
            break;
        }
        original_addresses[index] = allocations[index] as usize;
        unsafe { ptr::write_bytes(allocations[index], 0x30 + index as u8, SIZES[index]); }
    }

    if valid {
        for left in 0..COUNT {
            let left_start = allocations[left] as usize;
            let left_end = left_start + SIZES[left];
            for right in (left + 1)..COUNT {
                let right_start = allocations[right] as usize;
                let right_end = right_start + SIZES[right];
                if left_start < right_end && right_start < left_end {
                    valid = false;
                }
            }
            for offset in 0..SIZES[left] {
                if unsafe { ptr::read_volatile(allocations[left].add(offset)) }
                    != 0x30 + left as u8
                {
                    valid = false;
                    break;
                }
            }
        }
    }

    // Release every other allocation, leaving live objects between free holes.
    if valid {
        for index in (0..COUNT).step_by(2) {
            let layout = match Layout::from_size_align(SIZES[index], ALIGNS[index]) {
                Ok(value) => value,
                Err(_) => { valid = false; break; }
            };
            unsafe { ALLOCATOR.dealloc(allocations[index], layout); }
            allocations[index] = ptr::null_mut();
        }
    }

    // Reallocate the same layouts. First-fit must reuse the corresponding
    // earliest holes without moving or corrupting the still-live odd entries.
    if valid {
        for index in (0..COUNT).step_by(2) {
            let layout = match Layout::from_size_align(SIZES[index], ALIGNS[index]) {
                Ok(value) => value,
                Err(_) => { valid = false; break; }
            };
            allocations[index] = unsafe { ALLOCATOR.alloc(layout) };
            if allocations[index].is_null()
                || allocations[index] as usize != original_addresses[index]
            {
                valid = false;
                break;
            }
            unsafe { ptr::write_bytes(allocations[index], 0xC0 + index as u8, SIZES[index]); }
        }
    }

    // Reused holes must not overlap or alter any allocation that stayed live.
    if valid {
        for index in 0..COUNT {
            let expected = if index % 2 == 0 { 0xC0 + index as u8 } else { 0x30 + index as u8 };
            for offset in 0..SIZES[index] {
                if unsafe { ptr::read_volatile(allocations[index].add(offset)) } != expected {
                    valid = false;
                    break;
                }
            }
        }
    }

    // Always retire every allocation that was successfully created.
    for index in 0..COUNT {
        if !allocations[index].is_null() {
            if let Ok(layout) = Layout::from_size_align(SIZES[index], ALIGNS[index]) {
                unsafe { ALLOCATOR.dealloc(allocations[index], layout); }
            } else {
                valid = false;
            }
            allocations[index] = ptr::null_mut();
        }
    }
    valid && allocated_bytes() == 0
}

/// Verify growth, shrink, data preservation, and failure atomicity.
fn reallocation_self_test() -> bool {
    let old_layout = match Layout::from_size_align(48, 16) {
        Ok(layout) => layout,
        Err(_) => return false,
    };
    let original = unsafe { ALLOCATOR.alloc(old_layout) };
    if original.is_null() { return false; }
    // Reuse one bitmap snapshot across rejection cases to bound boot-test stack use.
    let mut bitmap_snapshot = [0u32; WORDS];
    for index in 0..old_layout.size() {
        unsafe { ptr::write_volatile(original.add(index), (index as u8).wrapping_mul(3) ^ 0xA7); }
    }

    // The checked helper explicitly rejects a zero-sized resize. Verify that
    // rejection does not retire or mutate the caller's existing allocation.
    let occupied_before_zero_resize = allocated_bytes();
    {
        let state = STATE.lock();
        for index in 0..WORDS {
            bitmap_snapshot[index] =
                unsafe { ptr::read_volatile(state.bitmap.as_ptr().add(index)) };
        }
    }
    let zero_resize = unsafe { reallocate(original, old_layout, 0) };
    let bitmap_unchanged = {
        let state = STATE.lock();
        bitmap_matches_snapshot(&state, &bitmap_snapshot)
    };
    let zero_resize_preserved = zero_resize.is_null()
        && allocated_bytes() == occupied_before_zero_resize
        && bitmap_unchanged
        && (0..old_layout.size()).all(|index| unsafe {
            ptr::read_volatile(original.add(index))
                == ((index as u8).wrapping_mul(3) ^ 0xA7)
        });

    // A size whose alignment rounding exceeds isize::MAX cannot form a Layout.
    // The rejection must happen before the original allocation or bitmap changes.
    let occupied_before_overflow_resize = allocated_bytes();
    {
        let state = STATE.lock();
        for index in 0..WORDS {
            bitmap_snapshot[index] =
                unsafe { ptr::read_volatile(state.bitmap.as_ptr().add(index)) };
        }
    }
    let overflow_resize = unsafe { reallocate(original, old_layout, usize::MAX) };
    let overflow_bitmap_unchanged = {
        let state = STATE.lock();
        bitmap_matches_snapshot(&state, &bitmap_snapshot)
    };
    let overflow_resize_preserved = overflow_resize.is_null()
        && allocated_bytes() == occupied_before_overflow_resize
        && overflow_bitmap_unchanged
        && (0..old_layout.size()).all(|index| unsafe {
            ptr::read_volatile(original.add(index))
                == ((index as u8).wrapping_mul(3) ^ 0xA7)
        });

    let grown_layout = match Layout::from_size_align(112, 16) {
        Ok(layout) => layout,
        Err(_) => { unsafe { ALLOCATOR.dealloc(original, old_layout); } return false; }
    };
    // Exercise the standard GlobalAlloc entry point, not only the public helper.
    let grown = unsafe { ALLOCATOR.realloc(original, old_layout, grown_layout.size()) };
    if grown.is_null() {
        unsafe { ALLOCATOR.dealloc(original, old_layout); }
        return false;
    }
    let mut valid = grown == original;
    for index in 0..old_layout.size() {
        if unsafe { ptr::read_volatile(grown.add(index)) } != ((index as u8).wrapping_mul(3) ^ 0xA7) {
            valid = false;
            break;
        }
    }

    let shrunk_layout = match Layout::from_size_align(24, 16) {
        Ok(layout) => layout,
        Err(_) => { unsafe { ALLOCATOR.dealloc(grown, grown_layout); } return false; }
    };
    let shrunk = unsafe { ALLOCATOR.realloc(grown, grown_layout, shrunk_layout.size()) };
    if shrunk.is_null() {
        unsafe { ALLOCATOR.dealloc(grown, grown_layout); }
        return false;
    }
    valid &= shrunk == grown;
    for index in 0..shrunk_layout.size() {
        if unsafe { ptr::read_volatile(shrunk.add(index)) } != ((index as u8).wrapping_mul(3) ^ 0xA7) {
            valid = false;
            break;
        }
    }

    // Exercise the trait entry point's failure-atomic contract as well.
    // Snapshot ownership and accounting before requesting an impossible resize.
    let occupied_before_failure = allocated_bytes();
    {
        let state = STATE.lock();
        for index in 0..WORDS {
            bitmap_snapshot[index] =
                unsafe { ptr::read_volatile(state.bitmap.as_ptr().add(index)) };
        }
    }
    let failed = unsafe { ALLOCATOR.realloc(shrunk, shrunk_layout, HEAP_BYTES) };
    let failure_bitmap_unchanged = {
        let state = STATE.lock();
        bitmap_matches_snapshot(&state, &bitmap_snapshot)
    };
    let failure_preserved = failed.is_null()
        && allocated_bytes() == occupied_before_failure
        && failure_bitmap_unchanged
        && (0..shrunk_layout.size()).all(|index| unsafe {
            ptr::read_volatile(shrunk.add(index))
                == ((index as u8).wrapping_mul(3) ^ 0xA7)
        });
    unsafe { ALLOCATOR.dealloc(shrunk, shrunk_layout); }

    // Occupy the adjacent span to force the moving fallback path.
    let move_layout = match Layout::from_size_align(32, 16) {
        Ok(layout) => layout,
        Err(_) => return false,
    };
    let blocker_layout = move_layout;
    let moving = unsafe { ALLOCATOR.alloc(move_layout) };
    if moving.is_null() { return false; }
    let blocker = unsafe { ALLOCATOR.alloc(blocker_layout) };
    if blocker.is_null() {
        unsafe { ALLOCATOR.dealloc(moving, move_layout); }
        return false;
    }
    unsafe {
        ptr::write_bytes(moving, 0x6D, move_layout.size());
        ptr::write_bytes(blocker, 0xB4, blocker_layout.size());
    }
    let expanded_layout = match Layout::from_size_align(160, 16) {
        Ok(layout) => layout,
        Err(_) => {
            unsafe {
                ALLOCATOR.dealloc(moving, move_layout);
                ALLOCATOR.dealloc(blocker, blocker_layout);
            }
            return false;
        }
    };
    // Exercise the standard trait's moving fallback while the adjacent
    // allocation prevents an in-place extension.
    let moved = unsafe { ALLOCATOR.realloc(moving, move_layout, expanded_layout.size()) };
    let moved_valid = !moved.is_null() && moved != moving
        && (moved as usize) % expanded_layout.align() == 0
        && (0..move_layout.size()).all(|i| unsafe { ptr::read_volatile(moved.add(i)) == 0x6D })
        && (0..blocker_layout.size()).all(|i| unsafe { ptr::read_volatile(blocker.add(i)) == 0xB4 });
    if !moved.is_null() {
        unsafe { ALLOCATOR.dealloc(moved, expanded_layout); }
    } else {
        // A failed resize must leave the original allocation owned and valid.
        unsafe { ALLOCATOR.dealloc(moving, move_layout); }
    }
    unsafe { ALLOCATOR.dealloc(blocker, blocker_layout); }
    zero_resize_preserved && overflow_resize_preserved && failure_preserved && valid && moved_valid
}

/// Differentially verify every half-open range across two adjacent bitmap words.
fn bitmap_range_self_test() -> bool {
    const INITIAL: [u32; 2] = [0xA55A_3CC3, 0x96E1_5A0F];

    for first in 0..=64 {
        for end in first..=64 {
            let mut expected_set = INITIAL;
            let mut expected_clear = INITIAL;
            for bit in first..end {
                let mask = 1u32 << (bit % 32);
                expected_set[bit / 32] |= mask;
                expected_clear[bit / 32] &= !mask;
            }

            let expected_first_occupied = (first..end)
                .find(|bit| INITIAL[bit / 32] & (1u32 << (bit % 32)) != 0);
            let mut scan_state = State::new();
            scan_state.bitmap[0] = INITIAL[0];
            scan_state.bitmap[1] = INITIAL[1];
            if scan_state.first_occupied_in_range(first, end) != expected_first_occupied {
                return false;
            }

            let mut state = State::new();
            state.bitmap[0] = INITIAL[0];
            state.bitmap[1] = INITIAL[1];
            state.set_range(first, end, true);
            if state.bitmap[0] != expected_set[0]
                || state.bitmap[1] != expected_set[1]
            {
                return false;
            }

            let mut state = State::new();
            state.bitmap[0] = INITIAL[0];
            state.bitmap[1] = INITIAL[1];
            state.set_range(first, end, false);
            if state.bitmap[0] != expected_clear[0]
                || state.bitmap[1] != expected_clear[1]
            {
                return false;
            }
        }
    }
    true
}

/// Exercise allocation alignment from sub-page sizes through large arena-aligned requests.
fn large_alignment_self_test() -> bool {
    const ALIGNMENTS: [usize; 11] = [
        128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536, 131072,
    ];
    const REQUEST_SIZE: usize = 73;
    let arena_start = base();
    let Some(arena_end) = arena_start.checked_add(HEAP_BYTES) else {
        return false;
    };

    for alignment in ALIGNMENTS {
        let layout = match Layout::from_size_align(REQUEST_SIZE, alignment) {
            Ok(layout) => layout,
            Err(_) => return false,
        };
        let occupied_before = allocated_bytes();
        let allocation = unsafe { ALLOCATOR.alloc(layout) };
        if allocation.is_null() {
            return false;
        }

        let address = allocation as usize;
        let aligned = address % alignment == 0;
        let inside_arena = address >= arena_start
            && address.checked_add(REQUEST_SIZE)
                .map(|end| end <= arena_end)
                .unwrap_or(false);
        unsafe { ptr::write_bytes(allocation, 0xD3, REQUEST_SIZE); }
        let contents_intact = (0..REQUEST_SIZE).all(|index| unsafe {
            ptr::read_volatile(allocation.add(index)) == 0xD3
        });

        unsafe { ALLOCATOR.dealloc(allocation, layout); }
        if !aligned || !inside_arena || !contents_intact
            || allocated_bytes() != occupied_before
        {
            return false;
        }
    }
    true
}

/// Validate alignment, isolation, metadata checks, reuse and exhaustion.
///
/// This test temporarily mutates live allocation headers and allocator state.
/// Keep it in the single-CPU boot phase with local maskable interrupts disabled.
pub(crate) fn self_test() -> bool {
    let eflags: u32;
    unsafe {
        core::arch::asm!(
            "pushfd",
            "pop {0:e}",
            out(reg) eflags,
            options(preserves_flags),
        );
    }
    if eflags & (1 << 9) != 0 || !is_initialized() || allocated_bytes() != 0 {
        return false;
    }
    if !bitmap_range_self_test() {
        return false;
    }
    let a_layout = match Layout::from_size_align(37, 16) { Ok(v) => v, Err(_) => return false };
    let b_layout = match Layout::from_size_align(129, 64) { Ok(v) => v, Err(_) => return false };
    let a = unsafe { ALLOCATOR.alloc(a_layout) };
    if a.is_null() { return false; }
    let b = unsafe { ALLOCATOR.alloc(b_layout) };
    if b.is_null() { unsafe { ALLOCATOR.dealloc(a, a_layout); } return false; }

    let aa = a as usize;
    let ba = b as usize;
    let aligned = aa % a_layout.align() == 0 && ba % b_layout.align() == 0;
    let separate = aa + a_layout.size() <= ba || ba + b_layout.size() <= aa;
    unsafe {
        ptr::write_bytes(a, 0xA5, a_layout.size());
        ptr::write_bytes(b, 0x5A, b_layout.size());
    }
    let intact = unsafe {
        ptr::read_volatile(a) == 0xA5
            && ptr::read_volatile(a.add(a_layout.size() - 1)) == 0xA5
            && ptr::read_volatile(b) == 0x5A
            && ptr::read_volatile(b.add(b_layout.size() - 1)) == 0x5A
    };
    let header_integrity = header_corruption_self_test(a, a_layout);
    let header_structure_integrity = header_structure_self_test(a, a_layout);
    let before_mismatch = allocated_bytes();
    let wrong = match Layout::from_size_align(38, 16) { Ok(v) => v, Err(_) => return false };
    let mismatch_rejected =
        deallocation_rejected_without_bitmap_mutation(a, wrong);
    let weaker_alignment = match Layout::from_size_align(a_layout.size(), 8) {
        Ok(v) => v,
        Err(_) => return false,
    };
    let alignment_mismatch_rejected =
        deallocation_rejected_without_bitmap_mutation(a, weaker_alignment);
    let interior_pointer_rejected = unsafe {
        deallocation_rejected_without_bitmap_mutation(a.add(16), a_layout)
    };
    let null_pointer_rejected =
        deallocation_rejected_without_bitmap_mutation(ptr::null_mut(), a_layout);
    // This address is aligned for the request but lies too close to the
    // arena base to contain the complete in-band header. It must be rejected
    // before the allocator attempts any metadata read.
    let lower_arena_boundary_rejected = {
        let below_header = (base() + 16) as *mut u8;
        deallocation_rejected_without_bitmap_mutation(below_header, a_layout)
    };
    let outside_arena_rejected = {
        let outside = (base() + HEAP_BYTES) as *mut u8;
        deallocation_rejected_without_bitmap_mutation(outside, a_layout)
    };
    let invalid_requests_rejected = mismatch_rejected
        && alignment_mismatch_rejected
        && interior_pointer_rejected
        && null_pointer_rejected
        && lower_arena_boundary_rejected
        && outside_arena_rejected
        && allocated_bytes() == before_mismatch;

    unsafe { ALLOCATOR.dealloc(a, a_layout); }
    let released_a = allocated_bytes() < before_mismatch;
    let c = unsafe { ALLOCATOR.alloc(a_layout) };
    let reused = c == a;
    if !c.is_null() { unsafe { ALLOCATOR.dealloc(c, a_layout); } }
    // Repeated-release rejection is tested through the internal validator;
    // GlobalAlloc callers must never deallocate an allocation twice.
    let double_free_rejected = {
        let mut state = STATE.lock();
        !state.deallocate(base(), c, a_layout)
    };
    unsafe { ALLOCATOR.dealloc(b, b_layout); }

    let fragmentation = fragmentation_self_test();
    let full = match Layout::from_size_align(HEAP_BYTES, 16) { Ok(v) => v, Err(_) => return false };
    let exhaustion = unsafe { ALLOCATOR.alloc(full).is_null() };
    aligned && separate && intact && header_integrity && header_structure_integrity
        && invalid_requests_rejected && released_a
        && reused && double_free_rejected && reallocation_self_test() && fragmentation
        && large_alignment_self_test() && exhaustion && allocated_bytes() == 0
}
