//! 256-entry IDT with normalized exception and hardware-IRQ frames.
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
struct InterruptFrame {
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

extern "C" {
    fn lionos_load_idt(pointer: *const Idtr);
}

static mut IDT: [IdtEntry; 256] = [IdtEntry::EMPTY; 256];
extern "C" {
    fn lionos_fatal_interrupt() -> !;
    static lionos_exception_stub_table: [u32; 32];
    static lionos_irq_stub_table: [u32; 16];
}

/// Install exception and IRQ gates. Other vectors remain fail-closed.
///
/// Keep this routine in the kernel-entry frame: current QEMU diagnostics show
/// the IDTR load and the final instruction in this routine complete, but the
/// separate function epilogue does not return to its caller in the bootstrap
/// environment. Inlining removes that extra return boundary while the entry
/// path is being stabilized.
#[inline(always)]
pub unsafe fn init() {
    crate::serial_write("[TRACE] IDT: begin initialization\n");
    let fallback = lionos_fatal_interrupt as *const () as usize as u32;
    let fallback_gate = IdtEntry::interrupt_gate(fallback);
    for index in 0..256 {
        core::ptr::write_volatile(core::ptr::addr_of_mut!(IDT).cast::<IdtEntry>().add(index), fallback_gate);
    }
    crate::serial_write("[TRACE] IDT: fallback gates installed\n");

    for vector in 0..32 {
        let handler = core::ptr::read_volatile(
            core::ptr::addr_of!(lionos_exception_stub_table).cast::<u32>().add(vector)
        );
        let gate = IdtEntry::interrupt_gate(handler);
        core::ptr::write_volatile(core::ptr::addr_of_mut!(IDT).cast::<IdtEntry>().add(vector), gate);
    }

    crate::serial_write("[TRACE] IDT: exception gates installed\n");

    for irq in 0..16 {
        let handler = core::ptr::read_volatile(
            core::ptr::addr_of!(lionos_irq_stub_table).cast::<u32>().add(irq)
        );
        let gate = IdtEntry::interrupt_gate(handler);
        core::ptr::write_volatile(
            core::ptr::addr_of_mut!(IDT).cast::<IdtEntry>().add(32 + irq),
            gate,
        );
    }

    crate::serial_write("[TRACE] IDT: IRQ gates installed\n");
    let pointer = Idtr {
        limit: (size_of::<[IdtEntry; 256]>() - 1) as u16,
        base: core::ptr::addr_of!(IDT) as u32,
    };
    crate::serial_write("[TRACE] IDT: loading IDTR through assembly ABI\n");
    lionos_load_idt(core::ptr::addr_of!(pointer));
    crate::serial_write("[TRACE] IDT: IDTR loaded\n");
}

/// CPU exceptions are diagnostic and fatal.
#[no_mangle]
pub extern "C" fn lionos_exception_handler(frame: *const InterruptFrame) -> ! {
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

        if fault_address == 0xF000_0000 && frame.error_code & 1 == 0 {
            crate::serial_write("[ OK ] Page-fault CR2 and not-present error-code self-test passed\n");
        }
    }
    crate::halt_forever()
}

/// Acknowledge a remapped legacy IRQ. The PIC remains masked during this stage.
#[no_mangle]
pub extern "C" fn lionos_irq_handler(frame: *const InterruptFrame) {
    if frame.is_null() {
        crate::halt_forever();
    }
    let frame = unsafe { &*frame };
    if !(32..48).contains(&frame.vector) {
        crate::halt_forever();
    }
    let irq = (frame.vector - 32) as u8;
    match unsafe { super::pic::acknowledge_irq(irq) } {
        Some(true) => super::pit::handle_irq(irq),
        Some(false) => return,
        None => crate::halt_forever(),
    }
}
