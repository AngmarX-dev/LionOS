//! 256-entry IDT with normalized exception and hardware-IRQ frames.
use core::arch::asm;
use core::mem::size_of;
use core::sync::atomic::{AtomicU32, Ordering};

static LEGACY_IRQ_COUNTS: [AtomicU32; 16] = [
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
];

/// Number of acknowledged, non-spurious legacy PIC interrupts for an IRQ line.
/// Counts wrap at u32::MAX; invalid IRQ numbers return None.
pub fn legacy_irq_count(irq: u8) -> Option<u32> {
    LEGACY_IRQ_COUNTS.get(irq as usize).map(|count| count.load(Ordering::Relaxed))
}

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

/// Saved 32-bit ring-0 interrupt context produced by the NASM IRQ stubs.
///
/// The IRQ common path executes PUSHAD, then the CPU frame follows the
/// vector/error-code words. The resulting memory layout is:
/// EDI, ESI, EBP, saved ESP, EBX, EDX, ECX, EAX, vector, error, EIP, CS,
/// EFLAGS. The frame is exactly 13 dwords (52 bytes), matching the existing
/// POPAD / discard-vector-and-error / IRETD epilogue.
///
/// This ring-0 return image is the ABI foundation for a future IRQ-originated
/// context handoff. The current IRQ handler only borrows it and returns; it
/// does not switch stacks. Segment selectors and privilege-transition ESP/SS
/// are not part of this kernel-only ABI, and user-mode return is unsupported.
/// It is not interchangeable with the 24-byte cooperative context-switch frame.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct InterruptContextFrame {
    pub edi: u32,
    pub esi: u32,
    pub ebp: u32,
    pub saved_esp: u32,
    pub ebx: u32,
    pub edx: u32,
    pub ecx: u32,
    pub eax: u32,
    pub vector: u32,
    pub error_code: u32,
    pub eip: u32,
    pub cs: u32,
    pub eflags: u32,
}

/// EFLAGS bits that must not be set when returning to the current ring-0 ABI.
///
/// This rejects architecturally reserved bits plus NT (task return) and VM
/// (virtual-8086 mode), neither of which is supported by this kernel return path.
pub const EFLAGS_FORBIDDEN_KERNEL_RETURN: u32 = 0xFFC2_C028;

/// Number of bytes in the saved ring-0 interrupt return context.
pub const INTERRUPT_CONTEXT_FRAME_BYTES: usize = 13 * core::mem::size_of::<u32>();

/// Backward-compatible name for the normalized IRQ frame size.
pub const INTERRUPT_FRAME_BYTES: usize = INTERRUPT_CONTEXT_FRAME_BYTES;

/// Legacy type name retained while IRQ call sites migrate to the explicit
/// interrupt-context terminology.
pub type InterruptFrame = InterruptContextFrame;

// Keep every field offset and the base alignment synchronized with PUSHAD
// and the NASM IRQ epilogue. These assertions are the ABI contract used
// before introducing any IRQ-frame save/restore or preemptive context switch.
const _: [(); INTERRUPT_FRAME_BYTES] = [(); size_of::<InterruptContextFrame>()];
const _: [(); 4] = [(); core::mem::align_of::<InterruptContextFrame>()];
const _: [(); 0] = [(); core::mem::offset_of!(InterruptContextFrame, edi)];
const _: [(); 4] = [(); core::mem::offset_of!(InterruptContextFrame, esi)];
const _: [(); 8] = [(); core::mem::offset_of!(InterruptContextFrame, ebp)];
const _: [(); 12] = [(); core::mem::offset_of!(InterruptContextFrame, saved_esp)];
const _: [(); 16] = [(); core::mem::offset_of!(InterruptContextFrame, ebx)];
const _: [(); 20] = [(); core::mem::offset_of!(InterruptContextFrame, edx)];
const _: [(); 24] = [(); core::mem::offset_of!(InterruptContextFrame, ecx)];
const _: [(); 28] = [(); core::mem::offset_of!(InterruptContextFrame, eax)];
const _: [(); 32] = [(); core::mem::offset_of!(InterruptContextFrame, vector)];
const _: [(); 36] = [(); core::mem::offset_of!(InterruptContextFrame, error_code)];
const _: [(); 40] = [(); core::mem::offset_of!(InterruptContextFrame, eip)];
const _: [(); 44] = [(); core::mem::offset_of!(InterruptContextFrame, cs)];
const _: [(); 48] = [(); core::mem::offset_of!(InterruptContextFrame, eflags)];

impl InterruptContextFrame {
    /// Validate the privilege and flags portion of a ring-0 IRETD image.
    ///
    /// The current kernel uses one shared code selector for all kernel tasks.
    /// User-mode return frames and privilege-transition stack tails are not
    /// supported by this ABI.
    pub fn is_valid_kernel_return(&self) -> bool {
        self.cs == 0x08
            && self.eflags & 0x2 != 0
            // Reserved EFLAGS bits must remain clear in a ring-0 return frame.
            && self.eflags & EFLAGS_FORBIDDEN_KERNEL_RETURN == 0
    }

    /// Validate the normalized frame for the expected legacy PIC IRQ line.
    pub fn is_valid_kernel_irq(&self, irq: u8) -> bool {
        irq < 16
            && self.vector == 32 + irq as u32
            && self.error_code == 0
            && self.is_valid_kernel_return()
    }
}

/// Borrowed view of an IRQ frame after its ring-0 ABI has been validated.
///
/// This does not own or move the interrupt stack frame. The borrow is valid
/// only while the assembly IRQ entry frame remains on the interrupted task's
/// stack; callers must not retain this view beyond the current dispatch.
#[derive(Clone, Copy)]
pub struct KernelIrqFrame<'a> {
    frame: &'a InterruptContextFrame,
    irq: u8,
}

impl<'a> KernelIrqFrame<'a> {
    /// Create a validated borrowed view for the expected legacy IRQ line.
    pub fn validate(frame: &'a InterruptContextFrame, irq: u8) -> Option<Self> {
        if frame.is_valid_kernel_irq(irq) {
            Some(Self { frame, irq })
        } else {
            None
        }
    }

    /// Legacy PIC IRQ line represented by this frame.
    pub fn irq(&self) -> u8 {
        self.irq
    }

    /// Original normalized CPU/assembly frame, borrowed without taking ownership.
    pub fn frame(&self) -> &'a InterruptContextFrame {
        self.frame
    }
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
pub extern "C" fn lionos_exception_handler(frame: *const InterruptContextFrame) -> ! {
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
pub extern "C" fn lionos_irq_handler(frame: *const InterruptContextFrame) {
    if frame.is_null() {
        crate::halt_forever();
    }
    let frame = unsafe { &*frame };
    let irq = match frame.vector {
        32..48 => (frame.vector - 32) as u8,
        _ => crate::halt_forever(),
    };
    let validated = match KernelIrqFrame::validate(frame, irq) {
        Some(frame) => frame,
        None => {
            crate::serial_write("[IRQ] malformed normalized kernel interrupt frame\n");
            crate::halt_forever();
        }
    };
    match unsafe { super::pic::acknowledge_irq(validated.irq()) } {
        Some(true) => {
            LEGACY_IRQ_COUNTS[irq as usize].fetch_add(1, Ordering::Relaxed);
            super::pit::handle_irq(irq);
            super::keyboard::handle_irq(irq);
        }
        Some(false) => return,
        None => crate::halt_forever(),
    }
}
