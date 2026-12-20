//! Bounded single-producer/single-consumer queue for legacy PS/2 keyboard scancodes.
//!
//! IRQ1 is the sole producer and kernel code is the sole consumer. The queue
//! does not decode keymaps or initialize the controller; those are separate
//! layers. IRQ1 remains masked until controller initialization is implemented.
use core::arch::asm;
use core::sync::atomic::{AtomicU8, AtomicU32, Ordering};

pub const SCANCODE_QUEUE_CAPACITY: u8 = 64;
const QUEUE_MASK: u8 = SCANCODE_QUEUE_CAPACITY - 1;

static SCANCODES: [AtomicU8; 64] = [
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0)
];
static HEAD: AtomicU8 = AtomicU8::new(0);
static TAIL: AtomicU8 = AtomicU8::new(0);
static DROPPED: AtomicU32 = AtomicU32::new(0);

/// Enqueue one raw set-1-compatible scancode from the IRQ producer.
///
/// Returns false when the bounded queue is full. The oldest queued input is
/// never overwritten. This function is crate-visible for deterministic boot
/// self-tests; device input enters through `handle_irq`.
pub(crate) fn enqueue_scancode(scancode: u8) -> bool {
    let head = HEAD.load(Ordering::Relaxed);
    let tail = TAIL.load(Ordering::Acquire);
    if head.wrapping_sub(tail) >= SCANCODE_QUEUE_CAPACITY {
        DROPPED.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    SCANCODES[(head & QUEUE_MASK) as usize].store(scancode, Ordering::Relaxed);
    HEAD.store(head.wrapping_add(1), Ordering::Release);
    true
}

/// Remove the oldest queued scancode, if one is available.
pub fn try_pop_scancode() -> Option<u8> {
    let tail = TAIL.load(Ordering::Relaxed);
    let head = HEAD.load(Ordering::Acquire);
    if tail == head {
        return None;
    }
    let scancode = SCANCODES[(tail & QUEUE_MASK) as usize].load(Ordering::Relaxed);
    TAIL.store(tail.wrapping_add(1), Ordering::Release);
    Some(scancode)
}

/// Number of queued scancodes, from zero through queue capacity.
pub fn pending_scancodes() -> u8 {
    HEAD.load(Ordering::Acquire).wrapping_sub(TAIL.load(Ordering::Acquire))
}

/// Total scancodes rejected because the bounded queue was full.
pub fn dropped_scancodes() -> u32 {
    DROPPED.load(Ordering::Relaxed)
}

/// Capture one byte from the PS/2 data port when IRQ1 reports output data.
///
/// The controller is not enabled here; callers must initialize it and unmask
/// IRQ1 only after this handler and the IDT are ready.
pub fn handle_irq(irq: u8) {
    if irq != 1 {
        return;
    }
    let status: u8;
    let scancode: u8;
    unsafe {
        asm!("in al, dx", in("dx") 0x64u16, out("al") status,
            options(nomem, nostack, preserves_flags));
        if status & 0x01 == 0 {
            return;
        }
        asm!("in al, dx", in("dx") 0x60u16, out("al") scancode,
            options(nomem, nostack, preserves_flags));
    }
    let _ = enqueue_scancode(scancode);
}
