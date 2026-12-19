//! 256-entry IDT with normalized CPU-exception frames and fail-closed IRQ fallback.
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

#[repr(C)]
struct ExceptionFrame {
    edi: u32,
    esi: u32,
    ebp: u32,
    saved_esp: u32,
    ebx: u32,
    edx: u32,
    ecx: u32,
    eax: u32,
    vector: u32,
    error_code: u32,
    eip: u32,
    cs: u32,
    eflags: u32,
}

#[repr(C, packed)]
struct Idtr { limit: u16, base: u32 }

static mut IDT: [IdtEntry; 256] = [IdtEntry::EMPTY; 256];
extern "C" {
    fn lionos_fatal_interrupt() -> !;
    static lionos_exception_stub_table: [u32; 32];
}

/// Install exception-specific gates. All other vectors remain fail-closed until
/// their IRQ routing, acknowledgement, and return paths are implemented.
pub unsafe fn init() {
    let fallback = lionos_fatal_interrupt as *const () as usize as u32;
    let fallback_gate = IdtEntry::interrupt_gate(fallback);
    for index in 0..256 {
        core::ptr::write_volatile(core::ptr::addr_of_mut!(IDT).cast::<IdtEntry>().add(index), fallback_gate);
    }

    for vector in 0..32 {
        let handler = core::ptr::read_volatile(
            core::ptr::addr_of!(lionos_exception_stub_table).cast::<u32>().add(vector)
        );
        let gate = IdtEntry::interrupt_gate(handler);
        core::ptr::write_volatile(core::ptr::addr_of_mut!(IDT).cast::<IdtEntry>().add(vector), gate);
    }

    let pointer = Idtr {
        limit: (size_of::<[IdtEntry; 256]>() - 1) as u16,
        base: core::ptr::addr_of!(IDT) as u32,
    };
    asm!("lidt [{0}]", in(reg) &pointer, options(readonly, nostack, preserves_flags));
}

/// Called by the assembly common entry after it normalizes the CPU error-code
/// layout and saves general-purpose registers. Exceptions are diagnostic and fatal.
#[no_mangle]
pub extern "C" fn lionos_exception_handler(frame: *const ExceptionFrame) -> ! {
    if frame.is_null() {
        crate::serial_write("[EXCEPTION] invalid exception-frame pointer\n");
        crate::halt_forever();
    }
    let frame = unsafe { &*frame };
    crate::serial_write("[EXCEPTION] vector=");
    crate::serial_hex(frame.vector);
    crate::serial_write(" error=");
    crate::serial_hex(frame.error_code);
    crate::serial_write(" eip=");
    crate::serial_hex(frame.eip);
    crate::serial_write(" cs=");
    crate::serial_hex(frame.cs);
    crate::serial_write(" eflags=");
    crate::serial_hex(frame.eflags);
    crate::serial_write("\n");

    if frame.vector == 14 {
        let fault_address: u32;
        unsafe {
            asm!("mov {0:e}, cr2", out(reg) fault_address, options(nomem, nostack, preserves_flags));
        }
        crate::serial_write("[PAGE FAULT] cr2=");
        crate::serial_hex(fault_address);
        crate::serial_write(" access=");
        crate::serial_hex(frame.error_code);
        crate::serial_write("\n");

        // QEMU deliberately writes to the first unmapped MMIO page.
        if fault_address == 0xF000_0000 && frame.error_code & 1 == 0 {
            crate::serial_write("[ OK ] Page-fault CR2 and not-present error-code self-test passed\n");
        }
    }
    crate::halt_forever()
}
