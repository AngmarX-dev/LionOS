//! Fail-closed 256-entry IDT. Dedicated exception/IRQ dispatch is a later stage.
use core::arch::asm;
use core::mem::size_of;

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct IdtEntry {
    offset_low: u16,
    selector: u16,
    zero: u8,
    attributes: u8,
    offset_high: u16,
}

impl IdtEntry {
    const EMPTY: Self = Self { offset_low:0, selector:0, zero:0, attributes:0, offset_high:0 };
    fn interrupt_gate(handler: u32) -> Self {
        Self {
            offset_low: handler as u16,
            selector: 0x08,
            zero: 0,
            attributes: 0x8E,
            offset_high: (handler >> 16) as u16,
        }
    }
}

#[repr(C, packed)]
struct Idtr { limit: u16, base: u32 }

static mut IDT: [IdtEntry; 256] = [IdtEntry::EMPTY; 256];
extern "C" { fn lionos_fatal_interrupt() -> !; }

pub unsafe fn init() {
    let fatal = lionos_fatal_interrupt as *const () as usize as u32;
    let gate = IdtEntry::interrupt_gate(fatal);
    for index in 0..256 {
        core::ptr::write_volatile(core::ptr::addr_of_mut!(IDT).cast::<IdtEntry>().add(index), gate);
    }
    let pointer = Idtr {
        limit: (size_of::<[IdtEntry; 256]>() - 1) as u16,
        base: core::ptr::addr_of!(IDT) as u32,
    };
    asm!("lidt [{0}]", in(reg) &pointer, options(readonly, nostack, preserves_flags));
}
