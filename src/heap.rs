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
const MAGIC: u32 = 0x4C49_4F4E;

#[repr(align(4096))]
struct HeapStorage([u8; HEAP_BYTES]);
static mut STORAGE: HeapStorage = HeapStorage([0; HEAP_BYTES]);
static READY: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
#[repr(C)]
struct Header {
    magic: u32,
    start: u32,
    slots: u32,
    offset: u32,
    size: u32,
    alignment: u32,
}
const HEADER_BYTES: usize = core::mem::size_of::<Header>();
const _: [(); 24] = [(); HEADER_BYTES];
const _: [(); UNITS] = [(); WORDS * 32];

struct State { bitmap: [u32; WORDS] }
impl State {
    const fn new() -> Self { Self { bitmap: [0; WORDS] } }

    fn used(&self, slot: usize) -> bool {
        self.bitmap[slot / 32] & (1 << (slot % 32)) != 0
    }

    fn mark(&mut self, slot: usize, value: bool) {
        let mask = 1u32 << (slot % 32);
        if value { self.bitmap[slot / 32] |= mask; }
        else { self.bitmap[slot / 32] &= !mask; }
    }

    fn occupied_slots(&self) -> usize {
        self.bitmap.iter().map(|word| word.count_ones() as usize).sum()
    }

    fn allocate(&mut self, base: usize, layout: Layout) -> *mut u8 {
        if layout.size() > u32::MAX as usize || layout.align() > u32::MAX as usize {
            return ptr::null_mut();
        }
        let size = layout.size().max(1);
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

            let mut collision = None;
            let mut slot = start;
            while slot < limit {
                if self.used(slot) { collision = Some(slot); break; }
                slot += 1;
            }
            if let Some(occupied) = collision {
                start = occupied + 1;
                continue;
            }

            let Some(offset) = data.checked_sub(block_start) else { return ptr::null_mut(); };
            if offset > u32::MAX as usize { return ptr::null_mut(); }
            for slot in start..limit { self.mark(slot, true); }
            let header = Header {
                magic: MAGIC, start: start as u32, slots: slots as u32,
                offset: offset as u32, size: layout.size() as u32,
                alignment: layout.align() as u32,
            };
            // Low-alignment requests can place this private header unaligned.
            unsafe { ptr::write_unaligned((data - HEADER_BYTES) as *mut Header, header); }
            return data as *mut u8;
        }
        ptr::null_mut()
    }

    fn deallocate(&mut self, base: usize, pointer: *mut u8, layout: Layout) -> bool {
        if pointer.is_null() || layout.size() > u32::MAX as usize
            || layout.align() > u32::MAX as usize { return false; }
        let address = pointer as usize;
        let Some(heap_end) = base.checked_add(HEAP_BYTES) else { return false; };
        let Some(minimum) = base.checked_add(HEADER_BYTES) else { return false; };
        if address < minimum || address >= heap_end || address % layout.align() != 0 {
            return false;
        }
        let Some(header_address) = address.checked_sub(HEADER_BYTES) else { return false; };
        if header_address < base { return false; }
        // The pointer range check above bounds the complete in-arena header read.
        let header = unsafe { ptr::read_unaligned(header_address as *const Header) };
        if header.magic != MAGIC || header.size != layout.size() as u32
            || header.alignment != layout.align() as u32 { return false; }

        let start = header.start as usize;
        let slots = header.slots as usize;
        let offset = header.offset as usize;
        let Some(limit) = start.checked_add(slots) else { return false; };
        if slots == 0 || limit > UNITS || offset < HEADER_BYTES { return false; }
        let Some(block_start) = start.checked_mul(UNIT).and_then(|v| base.checked_add(v)) else {
            return false;
        };
        if block_start.checked_add(offset) != Some(address) { return false; }
        let Some(block_end) = slots.checked_mul(UNIT).and_then(|v| block_start.checked_add(v)) else {
            return false;
        };
        let size = layout.size().max(1);
        let Some(allocation_end) = address.checked_add(size) else { return false; };
        let Some(expected_slots) = offset.checked_add(size)
            .and_then(|v| v.checked_add(UNIT - 1)).map(|v| v / UNIT) else { return false; };
        if allocation_end > block_end || expected_slots != slots { return false; }
        for slot in start..limit { if !self.used(slot) { return false; } }
        for slot in start..limit { self.mark(slot, false); }
        unsafe { ptr::write_unaligned(header_address as *mut u32, 0); }
        true
    }
}

static STATE: IrqSpinLock<State> = IrqSpinLock::new(State::new());
pub struct KernelAllocator;
#[global_allocator]
static ALLOCATOR: KernelAllocator = KernelAllocator;

fn base() -> usize {
    core::ptr::addr_of_mut!(STORAGE.0) as *mut u8 as usize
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
}

/// Validate alignment, isolation, metadata checks, reuse and exhaustion.
pub(crate) fn self_test() -> bool {
    if !is_initialized() || allocated_bytes() != 0 { return false; }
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
    let before_mismatch = allocated_bytes();
    let wrong = match Layout::from_size_align(38, 16) { Ok(v) => v, Err(_) => return false };
    let mismatch_rejected = {
        let mut state = STATE.lock();
        !state.deallocate(base(), a, wrong)
    } && allocated_bytes() == before_mismatch;

    unsafe { ALLOCATOR.dealloc(a, a_layout); }
    let released_a = allocated_bytes() < before_mismatch;
    let c = unsafe { ALLOCATOR.alloc(a_layout) };
    let reused = c == a;
    if !c.is_null() { unsafe { ALLOCATOR.dealloc(c, a_layout); } }
    // A second release is rejected because the header and bitmap no longer agree.
    unsafe { ALLOCATOR.dealloc(c, a_layout); }
    unsafe { ALLOCATOR.dealloc(b, b_layout); }

    let zero_layout = match Layout::from_size_align(0, 8) { Ok(v) => v, Err(_) => return false };
    let zero = unsafe { ALLOCATOR.alloc(zero_layout) };
    let zero_ok = !zero.is_null() && (zero as usize) % zero_layout.align() == 0;
    if zero_ok { unsafe { ALLOCATOR.dealloc(zero, zero_layout); } }

    let full = match Layout::from_size_align(HEAP_BYTES, 16) { Ok(v) => v, Err(_) => return false };
    let exhaustion = unsafe { ALLOCATOR.alloc(full).is_null() };
    aligned && separate && intact && mismatch_rejected && released_a
        && reused && zero_ok && exhaustion && allocated_bytes() == 0
}
