//! 256-entry IDT with normalized exception and hardware-IRQ frames.
use core::arch::asm;
use core::cell::Cell;
use core::mem::size_of;
use core::sync::atomic::{AtomicU32, Ordering};
use crate::task_stack::StackHandle;

extern "C" {
    static stack_bottom: u8;
    static stack_top: u8;
}

/// Resolve the linker-owned bootstrap stack interval before scheduler startup.
pub(crate) fn bootstrap_stack_bounds() -> Option<(u32, u32)> {
    let bottom = core::ptr::addr_of!(stack_bottom) as usize;
    let top = core::ptr::addr_of!(stack_top) as usize;
    if bottom > u32::MAX as usize || top > u32::MAX as usize || bottom >= top {
        return None;
    }
    Some((bottom as u32, top as u32))
}

/// Architectural IDT geometry for the 32-bit protected-mode kernel.
const IDT_ENTRY_COUNT: usize = 256;
const IDT_TABLE_BYTES: usize = IDT_ENTRY_COUNT * size_of::<IdtEntry>();
const IDT_LIMIT: u16 = (IDT_TABLE_BYTES - 1) as u16;
const EXCEPTION_VECTOR_COUNT: usize = 32;
const LEGACY_PIC_IRQ_COUNT: usize = 16;
const LEGACY_PIC_VECTOR_BASE: u32 = 32;
const EFLAGS_INTERRUPT_ENABLE: u32 = 1 << 9;

/// IDT descriptors may only be rewritten while maskable interrupts are disabled.
const fn idt_mutation_allowed(eflags: u32) -> bool {
    eflags & EFLAGS_INTERRUPT_ENABLE == 0
}

const _: [(); 1] = [(); idt_mutation_allowed(0x0000_0002) as usize];
const _: [(); 0] = [(); idt_mutation_allowed(0x0000_0202) as usize];
const _: [(); 0] = [(); idt_mutation_allowed(0x0000_0000 | EFLAGS_INTERRUPT_ENABLE) as usize];

/// Return the architectural name for an exception vector in protected mode.
fn exception_vector_name(vector: u32) -> &'static str {
    match vector {
        0 => "Divide Error",
        1 => "Debug",
        2 => "Non-Maskable Interrupt",
        3 => "Breakpoint",
        4 => "Overflow",
        5 => "BOUND Range Exceeded",
        6 => "Invalid Opcode",
        7 => "Device Not Available",
        8 => "Double Fault",
        9 => "Coprocessor Segment Overrun (legacy)",
        10 => "Invalid TSS",
        11 => "Segment Not Present",
        12 => "Stack-Segment Fault",
        13 => "General Protection",
        14 => "Page Fault",
        15 => "Reserved Exception",
        16 => "x87 Floating-Point Error",
        17 => "Alignment Check",
        18 => "Machine Check",
        19 => "SIMD Floating-Point",
        20 => "Virtualization",
        21 => "Control Protection",
        22..=27 => "Reserved Exception",
        28 => "Hypervisor Injection",
        29 => "VMM Communication",
        30 => "Security Exception",
        31 => "Reserved Exception",
        _ => "Unknown Exception",
    }
}

/// Compare static diagnostic strings without emitting a libc memcmp/bcmp call.
///
/// This is used by boot-time self-tests in the freestanding kernel, where no
/// hosted C string-comparison runtime is available.
fn exception_names_equal(left: &str, right: &str) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let left = left.as_bytes();
    let right = right.as_bytes();
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Validate the complete architectural exception-name table and its bounds.
fn exception_vector_names_self_test() -> bool {
    let expected = [
        "Divide Error", "Debug", "Non-Maskable Interrupt", "Breakpoint",
        "Overflow", "BOUND Range Exceeded", "Invalid Opcode", "Device Not Available",
        "Double Fault", "Coprocessor Segment Overrun (legacy)", "Invalid TSS",
        "Segment Not Present", "Stack-Segment Fault", "General Protection",
        "Page Fault", "Reserved Exception", "x87 Floating-Point Error",
        "Alignment Check", "Machine Check", "SIMD Floating-Point", "Virtualization",
        "Control Protection", "Reserved Exception", "Reserved Exception",
        "Reserved Exception", "Reserved Exception", "Reserved Exception",
        "Reserved Exception", "Hypervisor Injection", "VMM Communication",
        "Security Exception", "Reserved Exception",
    ];
    let mut vector = 0;
    while vector < EXCEPTION_VECTOR_COUNT {
        if !exception_names_equal(exception_vector_name(vector as u32), expected[vector]) {
            return false;
        }
        vector += 1;
    }
    exception_names_equal(exception_vector_name(32), "Unknown Exception")
        && exception_names_equal(exception_vector_name(u32::MAX), "Unknown Exception")
}

/// Device class serviced by the legacy IRQ dispatcher.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LegacyIrqRoute {
    Pit,
    Keyboard,
    Cascade,
    Unhandled,
}

/// Keep device ownership explicit: only IRQ0 advances PIT time and only IRQ1
/// touches the PS/2 controller. Other valid PIC lines are acknowledged but
/// have no registered device handler yet.
const fn legacy_irq_route(irq: u8) -> Option<LegacyIrqRoute> {
    if irq >= LEGACY_PIC_IRQ_COUNT as u8 {
        None
    } else {
        Some(match irq {
            0 => LegacyIrqRoute::Pit,
            1 => LegacyIrqRoute::Keyboard,
            2 => LegacyIrqRoute::Cascade,
            _ => LegacyIrqRoute::Unhandled,
        })
    }
}

const _: [(); 1] = [(); matches!(legacy_irq_route(0), Some(LegacyIrqRoute::Pit)) as usize];
const _: [(); 1] = [(); matches!(legacy_irq_route(1), Some(LegacyIrqRoute::Keyboard)) as usize];
const _: [(); 1] = [(); matches!(legacy_irq_route(2), Some(LegacyIrqRoute::Cascade)) as usize];
const _: [(); 1] = [(); matches!(legacy_irq_route(7), Some(LegacyIrqRoute::Unhandled)) as usize];
const _: [(); 1] = [(); matches!(legacy_irq_route(8), Some(LegacyIrqRoute::Unhandled)) as usize];
const _: [(); 1] = [(); matches!(legacy_irq_route(15), Some(LegacyIrqRoute::Unhandled)) as usize];
const _: [(); 1] = [(); matches!(legacy_irq_route(16), None) as usize];

/// Exhaustively pin the legacy PIC routing policy at compile time. Every
/// hardware line must have exactly one route, and values outside the 16-line
/// PIC domain must remain rejected rather than being truncated into a valid IRQ.
const fn legacy_irq_routes_are_total() -> bool {
    let mut irq = 0u8;
    while irq < LEGACY_PIC_IRQ_COUNT as u8 {
        let expected = match irq {
            0 => LegacyIrqRoute::Pit,
            1 => LegacyIrqRoute::Keyboard,
            2 => LegacyIrqRoute::Cascade,
            _ => LegacyIrqRoute::Unhandled,
        };
        match legacy_irq_route(irq) {
            Some(actual) if actual as u8 == expected as u8 => {}
            _ => return false,
        }
        irq += 1;
    }
    legacy_irq_route(LEGACY_PIC_IRQ_COUNT as u8).is_none()
        && legacy_irq_route(u8::MAX).is_none()
}

const _: [(); 1] = [(); legacy_irq_routes_are_total() as usize];

#[derive(Clone, Copy, PartialEq, Eq)]
enum UnhandledIrqOutcome {
    Completed,
    MaskFailed,
    CompletionFailed,
}

/// Quarantine an unregistered source before completing its PIC transaction.
///
/// Completion is attempted even when mask readback fails: leaving the PIC line
/// in service would block further controller progress and is a separate failure
/// from the inability to prove the line is masked.
fn quarantine_unhandled_irq_with<M, F>(
    irq: u8,
    mut mask: M,
    mut finish: F,
) -> UnhandledIrqOutcome
where
    M: FnMut(u8) -> bool,
    F: FnMut() -> bool,
{
    let masked = mask(irq);
    let completed = finish();
    if !completed {
        UnhandledIrqOutcome::CompletionFailed
    } else if !masked {
        UnhandledIrqOutcome::MaskFailed
    } else {
        UnhandledIrqOutcome::Completed
    }
}

/// Prove unhandled IRQs are masked before EOI and always attempt completion.
fn unhandled_irq_transaction_self_test() -> bool {
    // Successful quarantine: mask callback must precede the completion callback.
    let events = Cell::new([0u8; 2]);
    let count = Cell::new(0usize);
    let result = quarantine_unhandled_irq_with(
        10,
        |irq| {
            let index = count.get();
            if index < 2 {
                let mut values = events.get();
                values[index] = if irq == 10 { 1 } else { 0xFF };
                events.set(values);
            }
            count.set(index + 1);
            true
        },
        || {
            let index = count.get();
            if index < 2 {
                let mut values = events.get();
                values[index] = 2;
                events.set(values);
            }
            count.set(index + 1);
            true
        },
    );
    if result != UnhandledIrqOutcome::Completed
        || count.get() != 2
        || events.get() != [1, 2]
    {
        return false;
    }

    // Failed mask readback must not suppress the EOI attempt.
    let events = Cell::new([0u8; 2]);
    let count = Cell::new(0usize);
    let result = quarantine_unhandled_irq_with(
        12,
        |_| {
            events.set([1, 0]);
            count.set(count.get() + 1);
            false
        },
        || {
            events.set([1, 2]);
            count.set(count.get() + 1);
            true
        },
    );
    if result != UnhandledIrqOutcome::MaskFailed
        || count.get() != 2
        || events.get() != [1, 2]
    {
        return false;
    }

    // An EOI failure remains the dominant terminal error after a mask attempt.
    let events = Cell::new([0u8; 2]);
    let count = Cell::new(0usize);
    let result = quarantine_unhandled_irq_with(
        14,
        |_| {
            events.set([1, 0]);
            count.set(count.get() + 1);
            true
        },
        || {
            events.set([1, 2]);
            count.set(count.get() + 1);
            false
        },
    );
    result == UnhandledIrqOutcome::CompletionFailed
        && count.get() == 2
        && events.get() == [1, 2]
}

// Compile-time checks tie the IDTR limit to the exact table extent and ensure
// all exception and remapped PIC vectors fit in the installed IDT.
const _: [(); 256] = [(); IDT_ENTRY_COUNT];
const _: [(); 2048] = [(); IDT_TABLE_BYTES];
const _: [(); 2047] = [(); IDT_LIMIT as usize];
const _: [(); 1] = [(); (EXCEPTION_VECTOR_COUNT <= IDT_ENTRY_COUNT) as usize];
const _: [(); 1] = [(); (LEGACY_PIC_VECTOR_BASE as usize + LEGACY_PIC_IRQ_COUNT <= IDT_ENTRY_COUNT) as usize];

static LEGACY_IRQ_COUNTS: [AtomicU32; LEGACY_PIC_IRQ_COUNT] = [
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

/// Translate a remapped legacy PIC vector into its IRQ line.
const fn legacy_irq_from_vector(vector: u32) -> Option<u8> {
    if vector >= LEGACY_PIC_VECTOR_BASE && vector < LEGACY_PIC_VECTOR_BASE + LEGACY_PIC_IRQ_COUNT as u32 {
        Some((vector - LEGACY_PIC_VECTOR_BASE) as u8)
    } else {
        None
    }
}

// Keep the exception/PIC vector boundary explicit and regression-tested.
const _: [(); 0] = [(); legacy_irq_from_vector(31).is_some() as usize];
const _: [(); 1] = [(); legacy_irq_from_vector(32).is_some() as usize];
const _: [(); 0] = [(); match legacy_irq_from_vector(32) { Some(value) => value, None => 255 } as usize];
const _: [(); 1] = [(); match legacy_irq_from_vector(33) { Some(value) => value, None => 255 } as usize];
const _: [(); 14] = [(); match legacy_irq_from_vector(46) { Some(value) => value, None => 255 } as usize];
const _: [(); 15] = [(); match legacy_irq_from_vector(47) { Some(value) => value, None => 255 } as usize];
const _: [(); 0] = [(); legacy_irq_from_vector(48).is_some() as usize];
// Values beyond the IDT's byte-sized vector range must never wrap into a PIC IRQ.
const _: [(); 0] = [(); legacy_irq_from_vector(255).is_some() as usize];
const _: [(); 0] = [(); legacy_irq_from_vector(256).is_some() as usize];
const _: [(); 0] = [(); legacy_irq_from_vector(u32::MAX).is_some() as usize];
const _: [(); 1] = [(); match legacy_irq_from_vector(47) {
    Some(value) => value == (LEGACY_PIC_IRQ_COUNT - 1) as u8,
    None => false,
} as usize];

/// Validate a raw IRQ frame only after proving it belongs to a trusted stack.
///
/// # Safety
/// The caller must guarantee that the selected stack interval is mapped kernel
/// memory and that the IRQ entry frame is initialized and readable whenever
/// its complete byte range is contained by that interval. The function checks
/// numeric containment before creating a reference to the frame.
pub(crate) unsafe fn validate_stack_frame_ptr_in_bounds(
    frame: *const InterruptContextFrame,
    owner_stack_start: u32,
    owner_stack_end: u32,
) -> Option<u8> {
    if frame.is_null() {
        return None;
    }
    let frame_address = frame as usize;
    if frame_address > u32::MAX as usize
        || !interrupt_frame_address_is_within_stack(
            frame_address as u32,
            owner_stack_start,
            owner_stack_end,
        )
    {
        return None;
    }
    let expected_saved_esp = validated_interrupt_frame_saved_esp(frame_address)?;
    // SAFETY: the caller guarantees readable initialized memory for a frame
    // whose complete range passed the trusted owning-stack containment check.
    let frame_ref = unsafe { &*frame };
    if frame_ref.saved_esp != expected_saved_esp {
        return None;
    }
    let irq = legacy_irq_from_vector(frame_ref.vector)?;
    KernelIrqFrame::validate_stack_frame_in_bounds(
        frame_ref,
        irq,
        owner_stack_start,
        owner_stack_end,
    ).map(|validated| validated.irq())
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
    const fn interrupt_gate(handler: u32) -> Self {
        Self {
            offset_low: handler as u16,
            selector: 0x08,
            zero: 0,
            attributes: 0x8E,
            offset_high: (handler >> 16) as u16,
        }
    }
}

/// Verify the exact processor-visible shape and target of an installed gate.
const fn idt_gate_matches(entry: IdtEntry, handler: u32) -> bool {
    // A descriptor that faithfully encodes a null target is still unusable:
    // reject it before LIDT rather than allowing a later fault through vector 0.
    handler != 0
        && entry.offset_low == handler as u16
        && entry.selector == 0x08
        && entry.zero == 0
        && entry.attributes == 0x8E
        && entry.offset_high == (handler >> 16) as u16
}

const _: [(); 1] = [(); idt_gate_matches(
    IdtEntry::interrupt_gate(0x1234_5678), 0x1234_5678,
) as usize];
const _: [(); 0] = [(); idt_gate_matches(
    IdtEntry::interrupt_gate(0x1234_5678), 0x1234_5679,
) as usize];
const _: [(); 0] = [(); idt_gate_matches(IdtEntry::EMPTY, 0x1234_5678) as usize];
// A correctly encoded gate must still reject a null handler address.
const _: [(); 0] = [(); idt_gate_matches(IdtEntry::interrupt_gate(0), 0) as usize];

// Exercise the actual descriptor constructor at compile time. This catches
// regressions in selector, present/type attributes, reserved byte, and the
// split 32-bit handler address without requiring a boot-time IDT inspection.
const IDT_GATE_LAYOUT_TEST: IdtEntry = IdtEntry::interrupt_gate(0x1234_5678);
const _: [(); 0x5678] = [(); IDT_GATE_LAYOUT_TEST.offset_low as usize];
const _: [(); 0x0008] = [(); IDT_GATE_LAYOUT_TEST.selector as usize];
const _: [(); 0x00] = [(); IDT_GATE_LAYOUT_TEST.zero as usize];
const _: [(); 0x8E] = [(); IDT_GATE_LAYOUT_TEST.attributes as usize];
const _: [(); 0x1234] = [(); IDT_GATE_LAYOUT_TEST.offset_high as usize];

// The IDT is consumed directly by the processor: each gate must remain the
// architectural 8-byte descriptor with the documented field offsets.
const _: [(); 8] = [(); size_of::<IdtEntry>()];
const _: [(); 0] = [(); core::mem::offset_of!(IdtEntry, offset_low)];
const _: [(); 2] = [(); core::mem::offset_of!(IdtEntry, selector)];
const _: [(); 4] = [(); core::mem::offset_of!(IdtEntry, zero)];
const _: [(); 5] = [(); core::mem::offset_of!(IdtEntry, attributes)];
const _: [(); 6] = [(); core::mem::offset_of!(IdtEntry, offset_high)];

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
#[derive(Clone, Copy, PartialEq, Eq)]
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
/// This rejects architecturally reserved bits, NT, VM, and nonzero IOPL.
/// The current kernel returns only with ring-0 I/O privilege level zero.
pub const EFLAGS_FORBIDDEN_KERNEL_RETURN: u32 = 0xFFC2_F028;

/// Number of bytes in the saved ring-0 interrupt return context.
pub const INTERRUPT_CONTEXT_FRAME_BYTES: usize = 13 * core::mem::size_of::<u32>();

/// Backward-compatible name for the normalized IRQ frame size.
pub const INTERRUPT_FRAME_BYTES: usize = INTERRUPT_CONTEXT_FRAME_BYTES;

/// Byte offsets in the normalized ring-0 IRQ frame shared with NASM PUSHAD.
pub const IRQ_FRAME_EDI_OFFSET: usize = 0;
pub const IRQ_FRAME_ESI_OFFSET: usize = 4;
pub const IRQ_FRAME_EBP_OFFSET: usize = 8;
pub const IRQ_FRAME_SAVED_ESP_OFFSET: usize = 12;
pub const IRQ_FRAME_EBX_OFFSET: usize = 16;
pub const IRQ_FRAME_EDX_OFFSET: usize = 20;
pub const IRQ_FRAME_ECX_OFFSET: usize = 24;
pub const IRQ_FRAME_EAX_OFFSET: usize = 28;
pub const IRQ_FRAME_VECTOR_OFFSET: usize = 32;
pub const IRQ_FRAME_ERROR_CODE_OFFSET: usize = 36;
pub const IRQ_FRAME_EIP_OFFSET: usize = 40;
pub const IRQ_FRAME_CS_OFFSET: usize = 44;
pub const IRQ_FRAME_EFLAGS_OFFSET: usize = 48;

/// Bytes consumed by POPAD before the IRQ stub metadata is discarded.
pub const IRQ_RESTORE_POPAD_BYTES: usize = 8 * core::mem::size_of::<u32>();
/// Bytes skipped for the normalized vector and error-code words.
pub const IRQ_RESTORE_METADATA_BYTES: usize = 2 * core::mem::size_of::<u32>();
/// Offset from the restore stack base to the CPU's EIP word consumed by IRETD.
pub const IRQ_RESTORE_EIP_OFFSET: usize = IRQ_RESTORE_POPAD_BYTES + IRQ_RESTORE_METADATA_BYTES;

/// Legacy type name retained while IRQ call sites migrate to the explicit
/// interrupt-context terminology.
pub type InterruptFrame = InterruptContextFrame;

// Keep every field offset and the base alignment synchronized with PUSHAD
// and the NASM IRQ epilogue. These assertions are the ABI contract used
// before introducing any IRQ-frame save/restore or preemptive context switch.
const _: [(); INTERRUPT_FRAME_BYTES] = [(); size_of::<InterruptContextFrame>()];
// IRQ return frames and cooperative switch frames have different assembly
// consumers and must never become layout-compatible by accident.
const _: [(); 1] = [(); (
    size_of::<InterruptContextFrame>()
        != size_of::<crate::arch::context::InitialStackFrame>()
) as usize];
const _: [(); 4] = [(); core::mem::align_of::<InterruptContextFrame>()];
const _: [(); IRQ_FRAME_EDI_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, edi)];
const _: [(); IRQ_FRAME_ESI_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, esi)];
const _: [(); IRQ_FRAME_EBP_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, ebp)];
const _: [(); IRQ_FRAME_SAVED_ESP_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, saved_esp)];
const _: [(); IRQ_FRAME_EBX_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, ebx)];
const _: [(); IRQ_FRAME_EDX_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, edx)];
const _: [(); IRQ_FRAME_ECX_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, ecx)];
const _: [(); IRQ_FRAME_EAX_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, eax)];
const _: [(); IRQ_FRAME_VECTOR_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, vector)];
const _: [(); IRQ_FRAME_ERROR_CODE_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, error_code)];
const _: [(); IRQ_FRAME_EIP_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, eip)];
const _: [(); IRQ_FRAME_CS_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, cs)];
const _: [(); IRQ_FRAME_EFLAGS_OFFSET] = [(); core::mem::offset_of!(InterruptContextFrame, eflags)];
// The NASM epilogue starts at EDI, POPAD consumes eight words, skips the
// vector/error pair, and IRETD then consumes EIP/CS/EFLAGS.
const _: [(); IRQ_FRAME_EIP_OFFSET] = [(); IRQ_RESTORE_EIP_OFFSET];
const _: [(); INTERRUPT_CONTEXT_FRAME_BYTES] = [(); IRQ_RESTORE_EIP_OFFSET + 3 * core::mem::size_of::<u32>()];

/// Validate the privilege-sensitive EFLAGS portion of a ring-0 IRETD image.
///
/// DF is deliberately not forbidden here: IRQ entry executes CLD before
/// calling Rust, while IRETD must restore the interrupted instruction's
/// original flags. Cooperative task contexts use a stricter policy because
/// they resume only at Rust ABI-safe switch points.
pub const fn kernel_return_eflags_valid(eflags: u32) -> bool {
    eflags & 0x2 != 0 && eflags & EFLAGS_FORBIDDEN_KERNEL_RETURN == 0
}

/// The current ring-0 interrupt ABI supports only the kernel code segment.
pub const fn kernel_code_selector_valid(selector: u32) -> bool {
    selector == 0x08
}

/// Exhaust the selector word and ensure upper bits cannot alias the kernel CS.
fn kernel_code_selector_domain_is_exhaustive() -> bool {
    let mut raw = 0u32;
    while raw <= u16::MAX as u32 {
        if kernel_code_selector_valid(raw) != (raw == 0x08) {
            return false;
        }
        let with_upper_bits = raw | 0xFFFF_0000;
        if kernel_code_selector_valid(with_upper_bits) {
            return false;
        }
        raw += 1;
    }
    true
}


// The initial task frame and idle frame use these supported return states.
// Reject a missing architectural bit 1, IOPL, NT, VM, and reserved bits.
const _: [(); 1] = [(); kernel_return_eflags_valid(0x0000_0002) as usize];
const _: [(); 1] = [(); kernel_return_eflags_valid(0x0000_0202) as usize];
// IRETD preserves DF even though IRQ entry clears it for the Rust handler.
const _: [(); 1] = [(); kernel_return_eflags_valid(0x0000_0602) as usize];
const _: [(); 0] = [(); kernel_return_eflags_valid(0x0000_0000) as usize];
const _: [(); 0] = [(); kernel_return_eflags_valid(0x0000_3002) as usize];
const _: [(); 0] = [(); kernel_return_eflags_valid(0x0000_4002) as usize];
const _: [(); 0] = [(); kernel_return_eflags_valid(0x0002_0002) as usize];
const _: [(); 0] = [(); kernel_return_eflags_valid(0x0000_002A) as usize];
const _: [(); 0] = [(); kernel_return_eflags_valid(0x8000_0002) as usize];

/// Exhaust the low 16-bit EFLAGS domain and cross-check high-word combinations.
///
/// The independent predicate models the kernel return policy directly: the
/// architectural bit 1 must be set and no bit in the forbidden mask may be
/// present. Each low-word value is checked both alone and with the upper
/// 16 bits set, covering interactions between ordinary flags and reserved
/// or privilege-sensitive high bits without const-evaluation cost.
// Keep the test oracle independent from the production mask. If the
// architectural forbidden-bit set changes accidentally, the exhaustive
// domain check must fail instead of reproducing the same mistake.
const KERNEL_RETURN_EFLAGS_FORBIDDEN_ORACLE: u32 = 0xFFC2_F028;

fn kernel_return_eflags_domain_is_exhaustive() -> bool {
    if EFLAGS_FORBIDDEN_KERNEL_RETURN != KERNEL_RETURN_EFLAGS_FORBIDDEN_ORACLE {
        return false;
    }
    let mut raw = 0u32;
    while raw <= u16::MAX as u32 {
        let expected =
            raw & 0x2 != 0 && raw & KERNEL_RETURN_EFLAGS_FORBIDDEN_ORACLE == 0;
        if kernel_return_eflags_valid(raw) != expected {
            return false;
        }
        let with_high_word = raw | 0xFFFF_0000;
        let high_expected =
            with_high_word & 0x2 != 0
                && with_high_word & KERNEL_RETURN_EFLAGS_FORBIDDEN_ORACLE == 0;
        if kernel_return_eflags_valid(with_high_word) != high_expected {
            return false;
        }
        raw += 1;
    }
    true
}


impl InterruptContextFrame {
    /// Validate the privilege and flags portion of a ring-0 IRETD image.
    ///
    /// The current kernel uses one shared code selector for all kernel tasks.
    /// User-mode return frames and privilege-transition stack tails are not
    /// supported by this ABI.
    pub fn is_valid_kernel_return(&self) -> bool {
        // A zero instruction pointer can never identify a valid kernel return
        // target: page zero is deliberately absent from the identity map.
        self.eip != 0 && kernel_code_selector_valid(self.cs) && kernel_return_eflags_valid(self.eflags)
    }

    /// Validate the normalized frame for the expected legacy PIC IRQ line.
    pub fn is_valid_kernel_irq(&self, irq: u8) -> bool {
        (irq as usize) < LEGACY_PIC_IRQ_COUNT
            && self.vector == LEGACY_PIC_VECTOR_BASE + irq as u32
            && self.error_code == 0
            && self.is_valid_kernel_return()
    }
}

/// Check that a complete normalized IRQ frame fits inside a task stack.
///
/// The range is half-open: `[frame_address, frame_address + 52)`.
/// This is a numeric bounds check only; it does not prove that the memory is
/// mapped or readable. The stack bounds must come from trusted scheduler
/// metadata for the currently interrupted task.
pub const fn interrupt_frame_address_is_within_stack(
    frame_address: u32,
    owner_stack_start: u32,
    owner_stack_end: u32,
) -> bool {
    // Null cannot identify a valid kernel stack or an actual IRQ frame.
    if owner_stack_start == 0
        || frame_address == 0
        || owner_stack_start >= owner_stack_end
        || frame_address & 0x3 != 0
    {
        return false;
    }
    let Some(frame_end) = frame_address.checked_add(INTERRUPT_CONTEXT_FRAME_BYTES as u32) else {
        return false;
    };
    frame_address >= owner_stack_start && frame_end <= owner_stack_end
}

// Compile-time boundary checks keep the frame-range arithmetic independently
// testable even in the freestanding build, which does not run Rust unit tests.
const _: [(); 0] = [(); interrupt_frame_address_is_within_stack(
    0, 0, 0x2000,
) as usize];
const _: [(); 0] = [(); interrupt_frame_address_is_within_stack(
    0x1000, 0, 0x2000,
) as usize];
const _: [(); 1] = [(); interrupt_frame_address_is_within_stack(
    0x1000, 0x1000, 0x2000,
) as usize];
const _: [(); 1] = [(); interrupt_frame_address_is_within_stack(
    0x1FCC, 0x1000, 0x2000,
) as usize];
const _: [(); 0] = [(); interrupt_frame_address_is_within_stack(
    0x1FD0, 0x1000, 0x2000,
) as usize];
const _: [(); 0] = [(); interrupt_frame_address_is_within_stack(
    0x0FFC, 0x1000, 0x2000,
) as usize];
const _: [(); 0] = [(); interrupt_frame_address_is_within_stack(
    0xFFFF_FFFC, 0xFFFF_F000, 0xFFFF_FFFF,
) as usize];

const _: [(); 1] = [(); interrupt_frame_address_is_within_stack(
    0xFFFF_FFC8, 0xFFFF_F000, 0xFFFF_FFFF,
) as usize];
const _: [(); 0] = [(); interrupt_frame_address_is_within_stack(
    0xFFFF_FFCC, 0xFFFF_F000, 0xFFFF_FFFF,
) as usize];
const _: [(); 0] = [(); interrupt_frame_address_is_within_stack(
    0x1001, 0x1000, 0x2000,
) as usize];

/// Borrowed view of an IRQ frame after its ring-0 ABI has been validated.
///
/// This does not own or move the interrupt stack frame. The borrow is valid
/// only while the assembly IRQ entry frame remains on the interrupted task's
/// stack; callers must not retain this view beyond the current dispatch.
/// Owned copy of a validated ring-0 interrupt register image.
///
/// This is a staging snapshot, not a resumable context. It retains the source
/// frame address so a restore image cannot be relocated independently of the
/// live stack data and original interrupted ESP.
#[derive(Clone, Copy)]
pub struct InterruptContextSnapshot {
    frame: InterruptContextFrame,
    source_frame_address: usize,
    source_stack_handle: Option<StackHandle>,
    irq: u8,
}

/// An IRQ return image materialized at its original interrupted-stack slot.
///
/// This wrapper is deliberately distinct from both the source snapshot and the
/// cooperative context-switch frame. Its 13-word layout matches the IRQ
/// epilogue (POPAD; discard vector/error; IRETD); it does not migrate live stack
/// data to another allocation.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct InterruptContextRestoreFrame {
    frame: InterruptContextFrame,
}

impl InterruptContextRestoreFrame {
    /// Materialized ring-0 return image at its destination-stack address.
    pub fn frame(&self) -> &InterruptContextFrame { &self.frame }
}

/// Proof-carrying borrow of a restore frame validated against its owning stack.
///
/// The private fields prevent callers from constructing this token without
/// passing through destination-stack validation. Its borrow keeps the frame
/// immutably borrowed for the token's lifetime, preventing safe mutation
/// between validation and a future restore consumer.
pub struct ValidatedInterruptContextRestoreFrame<'a> {
    restore: &'a InterruptContextRestoreFrame,
    irq: u8,
    owner_stack_start: u32,
    owner_stack_end: u32,
}

impl<'a> ValidatedInterruptContextRestoreFrame<'a> {
    /// Validated interrupt return image.
    pub fn frame(&self) -> &InterruptContextFrame { self.restore.frame() }

    /// Legacy PIC IRQ line associated with this restore image.
    pub fn irq(&self) -> u8 { self.irq }

    /// Trusted half-open interval used to validate the restore image.
    pub fn owner_stack_bounds(&self) -> (u32, u32) {
        (self.owner_stack_start, self.owner_stack_end)
    }

    /// Stack-base pointer expected by the IRQ epilogue's POPAD instruction.
    ///
    /// The pointer addresses the first saved register (EDI), not the EIP word.
    /// It is valid only while this token is alive. A future assembly restore
    /// consumer must still establish exclusive CPU ownership and preserve the
    /// scheduler/interrupt-lock protocol before loading ESP from this value.
    pub fn stack_pointer(&self) -> *const u32 {
        core::ptr::addr_of!(self.restore.frame.edi)
    }
}

impl InterruptContextSnapshot {
    /// Original register and return-state image copied from the validated IRQ.
    pub fn frame(&self) -> &InterruptContextFrame { &self.frame }

    /// Legacy PIC IRQ line associated with this snapshot.
    pub fn irq(&self) -> u8 { self.irq }

    /// Materialize this snapshot at its original interrupted-stack position.
    ///
    /// The destination must be the exact source frame slot and its saved-ESP
    /// value must still match that address. Copying only the 52-byte image to
    /// another stack position would strand surrounding live stack data and is
    /// rejected. This does not perform a stack switch, execute IRETD, or
    /// authorize IRQ scheduling.
    ///
    /// # Safety
    /// The caller must prove that the stack allocation containing the original
    /// source frame remains live, mapped and unreused for the entire lifetime
    /// of the returned validation token. Numeric bounds and source-address
    /// equality cannot detect allocator reuse at the same virtual address.
    /// Pool-backed snapshots carry their original StackHandle generation. The
    /// caller must pass that same handle; this method revalidates it against the
    /// live pool before writing. The caller must still prevent reaping or
    /// switching out the owning stack while the returned token is used.
    pub unsafe fn materialize_on_stack<'a>(
        &self,
        destination: &'a mut InterruptContextRestoreFrame,
        owner_stack_start: u32,
        owner_stack_end: u32,
        owner_stack_handle: Option<StackHandle>,
    ) -> Option<ValidatedInterruptContextRestoreFrame<'a>> {
        if !self.frame.is_valid_kernel_irq(self.irq)
            || self.source_stack_handle != owner_stack_handle
            || owner_stack_handle.map_or(false, |handle| {
                !crate::task_stack::owns_task_stack(handle, owner_stack_start, owner_stack_end)
            })
        {
            return None;
        }
        let destination_address = destination as *mut InterruptContextRestoreFrame as usize;
        let destination_saved_esp =
            validated_interrupt_frame_saved_esp(destination_address)?;
        let source_saved_esp =
            validated_interrupt_frame_saved_esp(self.source_frame_address)?;
        // A 52-byte IRQ image cannot be moved to another stack slot by itself:
        // locals and other live data remain at their original addresses.
        // Require the exact source slot and its original PUSHAD saved-ESP value.
        if destination_address != self.source_frame_address
            || self.frame.saved_esp != source_saved_esp
            || destination_address > u32::MAX as usize
            || !interrupt_frame_address_is_within_stack(
                destination_address as u32,
                owner_stack_start,
                owner_stack_end,
            )
        {
            return None;
        }

        let mut frame = self.frame;
        frame.saved_esp = destination_saved_esp;
        // Validate the complete candidate while it is still local. A failed
        // validation must never leave a partially materialized destination.
        // The candidate is a local value, not yet stored at the destination
        // address. Validate its IRQ/return fields independently; its saved-ESP
        // relationship was checked against the real destination slot above.
        let irq = KernelIrqFrame::validate(&frame, self.irq)?.irq();
        destination.frame = frame;

        Some(ValidatedInterruptContextRestoreFrame {
            restore: destination,
            irq,
            owner_stack_start,
            owner_stack_end,
        })
    }
}

#[derive(Clone, Copy)]
pub struct KernelIrqFrame<'a> {
    frame: &'a InterruptContextFrame,
    irq: u8,
}

/// Check that every byte of a normalized interrupt frame has a 32-bit address.
///
/// The final byte may be exactly 0xFFFF_FFFF; the exclusive end of that
/// half-open range is then 0x1_0000_0000 and is not itself a memory address.
const fn interrupt_frame_pointer_is_representable(frame_address: usize) -> bool {
    let Some(last_byte) = frame_address.checked_add(INTERRUPT_CONTEXT_FRAME_BYTES - 1) else {
        return false;
    };
    frame_address != 0
        && frame_address <= u32::MAX as usize
        && last_byte <= u32::MAX as usize
        && frame_address & 0x3 == 0
}

// The complete 52-byte frame may end at the final byte of the 32-bit address
// space, but must reject a one-byte overrun and misaligned starting addresses.
const _: [(); 1] = [(); interrupt_frame_pointer_is_representable(
    0xFFFF_FFCCusize,
) as usize];
const _: [(); 0] = [(); interrupt_frame_pointer_is_representable(
    0xFFFF_FFD0usize,
) as usize];
const _: [(); 0] = [(); interrupt_frame_pointer_is_representable(
    0xFFFF_FFCDusize,
) as usize];

fn validated_interrupt_frame_saved_esp(frame_address: usize) -> Option<u32> {
    let expected_saved_esp = frame_address.checked_add(IRQ_FRAME_VECTOR_OFFSET)?;
    if !interrupt_frame_pointer_is_representable(frame_address)
        || expected_saved_esp > u32::MAX as usize
    {
        return None;
    }
    Some(expected_saved_esp as u32)
}

/// Whether the architectural exception stub receives a CPU-pushed error code.
///
/// Keep this list synchronized with ISR_ERROR declarations in boot/boot.asm.
const fn exception_vector_has_error_code(vector: u32) -> bool {
    match vector {
        8 | 10 | 11 | 12 | 13 | 14 | 17 | 21 | 29 | 30 => true,
        _ => false,
    }
}

/// Selector exceptions define only bits 0..15 in their CPU-pushed error code.
const fn exception_vector_has_selector_error_code(vector: u32) -> bool {
    matches!(vector, 10 | 11 | 12 | 13)
}

/// Double Fault and Alignment Check push an architecturally fixed zero error code.
const fn exception_vector_has_fixed_zero_error_code(vector: u32) -> bool {
    matches!(vector, 8 | 17)
}

/// Ensure the exception error-code classifiers form a consistent ABI partition.
///
/// Selector and fixed-zero classifications must be subsets of the CPU-pushed
/// domain and must never overlap. Out-of-range vectors must not inherit any
/// architectural error-code classification.
const fn exception_error_code_classifiers_are_consistent() -> bool {
    let mut vector = 0;
    while vector < EXCEPTION_VECTOR_COUNT as u32 {
        let has_cpu_error_code = exception_vector_has_error_code(vector);
        let selector_error_code = exception_vector_has_selector_error_code(vector);
        let fixed_zero_error_code = exception_vector_has_fixed_zero_error_code(vector);
        if (selector_error_code || fixed_zero_error_code) && !has_cpu_error_code {
            return false;
        }
        if selector_error_code && fixed_zero_error_code {
            return false;
        }
        vector += 1;
    }

    !exception_vector_has_error_code(EXCEPTION_VECTOR_COUNT as u32)
        && !exception_vector_has_selector_error_code(EXCEPTION_VECTOR_COUNT as u32)
        && !exception_vector_has_fixed_zero_error_code(EXCEPTION_VECTOR_COUNT as u32)
        && !exception_vector_has_error_code(u32::MAX)
        && !exception_vector_has_selector_error_code(u32::MAX)
        && !exception_vector_has_fixed_zero_error_code(u32::MAX)
}

const _: [(); 1] = [(); exception_error_code_classifiers_are_consistent() as usize];

/// Validate CPU-pushed error-code fields; synthetic and fixed-zero codes must be zero.
const fn exception_error_code_layout_valid(vector: u32, error_code: u32) -> bool {
    if exception_vector_has_selector_error_code(vector) {
        error_code & 0xFFFF_0000 == 0
    } else if exception_vector_has_fixed_zero_error_code(vector) {
        error_code == 0
    } else {
        exception_vector_has_error_code(vector) || error_code == 0
    }
}

// The assembly ABI distinguishes CPU-pushed error codes from synthetic zeros.
const _: [(); 1] = [(); exception_error_code_layout_valid(0, 0) as usize];
const _: [(); 0] = [(); exception_error_code_layout_valid(0, 1) as usize];
const _: [(); 1] = [(); exception_error_code_layout_valid(8, 0) as usize];
const _: [(); 0] = [(); exception_error_code_layout_valid(8, 1) as usize];
const _: [(); 1] = [(); exception_error_code_layout_valid(10, 0xFFFF) as usize];
const _: [(); 0] = [(); exception_error_code_layout_valid(10, 0x1_0000) as usize];
const _: [(); 1] = [(); exception_error_code_layout_valid(11, 0xFFFF) as usize];
const _: [(); 0] = [(); exception_error_code_layout_valid(11, 0x1_0000) as usize];
const _: [(); 1] = [(); exception_error_code_layout_valid(12, 0xFFFF) as usize];
const _: [(); 0] = [(); exception_error_code_layout_valid(12, 0x1_0000) as usize];
const _: [(); 1] = [(); exception_error_code_layout_valid(13, 0xFFFF) as usize];
const _: [(); 0] = [(); exception_error_code_layout_valid(13, 0x1_0000) as usize];
const _: [(); 1] = [(); exception_error_code_layout_valid(14, u32::MAX) as usize];
const _: [(); 1] = [(); exception_error_code_layout_valid(17, 0) as usize];
const _: [(); 0] = [(); exception_error_code_layout_valid(17, 1) as usize];
const _: [(); 1] = [(); exception_error_code_layout_valid(21, 1) as usize];
const _: [(); 1] = [(); exception_error_code_layout_valid(29, 1) as usize];
const _: [(); 1] = [(); exception_error_code_layout_valid(30, 1) as usize];
const _: [(); 0] = [(); exception_error_code_layout_valid(31, 1) as usize];

/// Exhaustively verify the selector-code domain once, then check every
/// exception vector against representative low/high words. Keeping the full
/// 16-bit sweep outside the vector loop avoids exceeding rustc's const-eval
/// operation budget while retaining complete selector-domain coverage.
const fn exception_error_code_layout_is_exhaustive() -> bool {
    let mut selector_raw = 0u32;
    while selector_raw <= u16::MAX as u32 {
        if !exception_error_code_layout_valid(10, selector_raw) {
            return false;
        }
        selector_raw += 1;
    }

    let probes = [0, 1, 0xFFFF, 0x1_0000, 0x8000_0000, u32::MAX];
    let mut vector = 0;
    while vector < EXCEPTION_VECTOR_COUNT as u32 {
        let has_cpu_error_code = exception_vector_has_error_code(vector);
        let selector_error_code = exception_vector_has_selector_error_code(vector);
        let fixed_zero_error_code = exception_vector_has_fixed_zero_error_code(vector);
        let mut index = 0;
        while index < probes.len() {
            let raw = probes[index];
            let expected = if selector_error_code {
                raw & 0xFFFF_0000 == 0
            } else {
                (has_cpu_error_code && !fixed_zero_error_code) || raw == 0
            };
            if exception_error_code_layout_valid(vector, raw) != expected {
                return false;
            }
            index += 1;
        }
        vector += 1;
    }
    true
}

const _: [(); 1] = [(); exception_error_code_layout_is_exhaustive() as usize];

/// Decoded architectural page-fault error-code fields (Intel SDM, #PF).
///
/// Unknown/reserved bits are deliberately preserved in the raw frame and do
/// not invalidate decoding: newer processors may define additional bits.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PageFaultErrorCode {
    protection_violation: bool,
    write_access: bool,
    user_access: bool,
    reserved_bit_violation: bool,
    instruction_fetch: bool,
    protection_key_violation: bool,
    shadow_stack_access: bool,
    sgx_violation: bool,
}

/// The final boot probe performs a supervisor write to an unmapped page.
/// Its architectural #PF error code must therefore be exactly W/R=1 with P=0;
/// accepting any other bit would hide a privilege, reserved-bit, or protection fault.
const CONTROLLED_PAGE_FAULT_ADDRESS: u32 = 0xF000_0000;
const CONTROLLED_PAGE_FAULT_ERROR_CODE: u32 = 1 << 1;

const fn controlled_page_fault_matches(address: u32, error_code: u32) -> bool {
    address == CONTROLLED_PAGE_FAULT_ADDRESS
        && error_code == CONTROLLED_PAGE_FAULT_ERROR_CODE
}

const _: [(); 1] = [(); controlled_page_fault_matches(0xF000_0000, 0x2) as usize];
const _: [(); 0] = [(); controlled_page_fault_matches(0xF000_0000, 0x0) as usize];
const _: [(); 0] = [(); controlled_page_fault_matches(0xF000_0000, 0x3) as usize];
const _: [(); 0] = [(); controlled_page_fault_matches(0xF000_0000, 0x6) as usize];
const _: [(); 0] = [(); controlled_page_fault_matches(0xF000_0000, 0xA) as usize];
const _: [(); 0] = [(); controlled_page_fault_matches(0xF000_1000, 0x2) as usize];

const fn decode_page_fault_error_code(error_code: u32) -> PageFaultErrorCode {
    PageFaultErrorCode {
        protection_violation: error_code & (1 << 0) != 0,
        write_access: error_code & (1 << 1) != 0,
        user_access: error_code & (1 << 2) != 0,
        reserved_bit_violation: error_code & (1 << 3) != 0,
        instruction_fetch: error_code & (1 << 4) != 0,
        protection_key_violation: error_code & (1 << 5) != 0,
        shadow_stack_access: error_code & (1 << 6) != 0,
        sgx_violation: error_code & (1 << 15) != 0,
    }
}

/// Keep every currently architected page-fault flag independently testable.
fn page_fault_error_code_self_test() -> bool {
    let zero = decode_page_fault_error_code(0);
    if zero.protection_violation || zero.write_access || zero.user_access
        || zero.reserved_bit_violation || zero.instruction_fetch
        || zero.protection_key_violation || zero.shadow_stack_access || zero.sgx_violation
    { return false; }
    let bits = [(1 << 0, 0), (1 << 1, 1), (1 << 2, 2), (1 << 3, 3),
        (1 << 4, 4), (1 << 5, 5), (1 << 6, 6), (1 << 15, 7)];
    let mut index = 0;
    while index < bits.len() {
        let d = decode_page_fault_error_code(bits[index].0);
        let flags = [d.protection_violation, d.write_access, d.user_access,
            d.reserved_bit_violation, d.instruction_fetch, d.protection_key_violation,
            d.shadow_stack_access, d.sgx_violation];
        let mut flag_index = 0;
        while flag_index < flags.len() {
            if flags[flag_index] != (flag_index == bits[index].1) { return false; }
            flag_index += 1;
        }
        index += 1;
    }
    let combined = decode_page_fault_error_code(0x0000_007F);
    combined.protection_violation && combined.write_access && combined.user_access
        && combined.reserved_bit_violation && combined.instruction_fetch
        && combined.protection_key_violation && combined.shadow_stack_access
        && !combined.sgx_violation
        && decode_page_fault_error_code(0x0000_8000).sgx_violation
        && !decode_page_fault_error_code(0x0000_0080).sgx_violation
}

/// Decoded selector-related exception error code used by #TS, #NP, #SS and #GP.
#[derive(Clone, Copy, PartialEq, Eq)]
struct SegmentSelectorErrorCode {
    external_event: bool,
    idt_reference: bool,
    ldt_reference: bool,
    selector_index: u16,
}

const fn decode_segment_selector_error_code(error_code: u32) -> SegmentSelectorErrorCode {
    SegmentSelectorErrorCode {
        external_event: error_code & 1 != 0,
        idt_reference: error_code & 2 != 0,
        ldt_reference: error_code & 4 != 0,
        selector_index: ((error_code >> 3) & 0x1FFF) as u16,
    }
}

/// #TS, #NP, #SS and #GP share the architectural selector-error-code layout.
/// Exhaust the complete 16-bit selector-error-code domain and verify that
/// reserved upper bits do not alter the architectural selector fields.
fn segment_selector_error_code_domain_is_exhaustive() -> bool {
    let mut raw = 0u32;
    while raw <= u16::MAX as u32 {
        let decoded = decode_segment_selector_error_code(raw);
        if decoded.external_event != (raw & 1 != 0)
            || decoded.idt_reference != (raw & 2 != 0)
            || decoded.ldt_reference != (raw & 4 != 0)
            || decoded.selector_index != ((raw >> 3) & 0x1FFF) as u16
        {
            return false;
        }
        let with_reserved_high_bits = decode_segment_selector_error_code(raw | 0xFFFF_0000);
        if with_reserved_high_bits != decoded {
            return false;
        }
        raw += 1;
    }
    true
}

fn segment_selector_error_code_self_test() -> bool {
    if !segment_selector_error_code_domain_is_exhaustive() {
        return false;
    }
    let zero = decode_segment_selector_error_code(0);
    if zero.external_event || zero.idt_reference || zero.ldt_reference
        || zero.selector_index != 0
    {
        return false;
    }
    let external = decode_segment_selector_error_code(1);
    let idt = decode_segment_selector_error_code(2);
    let ldt = decode_segment_selector_error_code(4);
    let selector = decode_segment_selector_error_code(0x1234 << 3);
    let combined = decode_segment_selector_error_code((0x1FFF << 3) | 7);
    external.external_event && !external.idt_reference && !external.ldt_reference
        && idt.idt_reference && !idt.external_event && !idt.ldt_reference
        && ldt.ldt_reference && !ldt.external_event && !ldt.idt_reference
        && selector.selector_index == 0x1234
        && !selector.external_event && !selector.idt_reference && !selector.ldt_reference
        && combined.external_event && combined.idt_reference && combined.ldt_reference
        && combined.selector_index == 0x1FFF
        && decode_segment_selector_error_code(u32::MAX).selector_index == 0x1FFF
}

/// Validate the numeric shape of a raw exception frame before borrowing it.
///
/// This rejects null, misaligned, wrapping, and out-of-range addresses, then
/// verifies that the vector is one of the architecturally installed exception
/// vectors. It cannot prove that the stack memory is mapped or readable.
///
/// # Safety
/// The caller must guarantee that the complete frame is mapped, initialized,
/// readable, and not mutably aliased for the returned borrow's lifetime. The
/// exception assembly entry path supplies the frame on the interrupted stack.
pub(crate) unsafe fn validate_exception_frame_ptr<'a>(
    frame: *const InterruptContextFrame,
) -> Option<&'a InterruptContextFrame> {
    if frame.is_null() {
        return None;
    }
    let expected_saved_esp =
        validated_interrupt_frame_saved_esp(frame as usize)?;
    // The safety contract guarantees readability after numeric validation.
    let frame_ref = unsafe { &*frame };
    if frame_ref.saved_esp != expected_saved_esp
        || frame_ref.vector as usize >= EXCEPTION_VECTOR_COUNT
        || !exception_error_code_layout_valid(frame_ref.vector, frame_ref.error_code)
        || !frame_ref.is_valid_kernel_return()
    {
        return None;
    }
    Some(frame_ref)
}

/// Validate an exception frame against the trusted half-open interval of the
/// stack that owns it before reading any frame field.
///
/// This is the bounds-aware counterpart to `validate_exception_frame_ptr`.
/// The latter validates frame shape only and relies on its caller's memory
/// safety precondition; callers that have scheduler or boot-stack metadata
/// should use this function to reject frames outside that owner interval.
///
/// # Safety
/// The supplied interval must describe mapped kernel memory, and any frame
/// fully contained by it must be initialized and readable for the returned
/// borrow's lifetime. The caller must also prevent mutable aliasing.
pub(crate) unsafe fn validate_exception_frame_ptr_in_bounds<'a>(
    frame: *const InterruptContextFrame,
    owner_stack_start: u32,
    owner_stack_end: u32,
) -> Option<&'a InterruptContextFrame> {
    if frame.is_null() {
        return None;
    }
    let address = frame as usize;
    if address > u32::MAX as usize
        || !interrupt_frame_address_is_within_stack(
            address as u32,
            owner_stack_start,
            owner_stack_end,
        )
    {
        return None;
    }
    // SAFETY: the owner interval and frame readability are caller guarantees;
    // numeric containment is established before delegating to field checks.
    unsafe { validate_exception_frame_ptr(frame) }
}
impl<'a> KernelIrqFrame<'a> {
    /// Create a validated borrowed view for the expected legacy IRQ line.
    ///
    /// This validates the frame fields but does not establish where the frame
    /// resides in memory. IRQ entry code should prefer `validate_stack_frame`.
    pub fn validate(frame: &'a InterruptContextFrame, irq: u8) -> Option<Self> {
        if frame.is_valid_kernel_irq(irq) {
            Some(Self { frame, irq })
        } else {
            None
        }
    }

    /// Validate both the IRQ fields and the PUSHAD saved-ESP relationship.
    ///
    /// In the normalized frame, PUSHAD's saved ESP points to the vector word,
    /// exactly 32 bytes after the frame base. This rejects a structurally
    /// valid register snapshot that was not produced at the expected stack
    /// location. It does not prove that the stack is owned or mapped.
    pub fn validate_stack_frame(
        frame: &'a InterruptContextFrame,
        irq: u8,
    ) -> Option<Self> {
        let expected_saved_esp = validated_interrupt_frame_saved_esp(
            frame as *const InterruptContextFrame as usize,
        )?;
        if frame.saved_esp != expected_saved_esp {
            return None;
        }
        Self::validate(frame, irq)
    }

    /// Validate an IRQ frame against the trusted bounds of its owning stack.
    ///
    /// The caller must obtain the half-open stack interval from scheduler or
    /// boot-stack metadata for the context interrupted by this IRQ. This
    /// rejects structurally valid frames that belong to a different stack.
    pub fn validate_stack_frame_in_bounds(
        frame: &'a InterruptContextFrame,
        irq: u8,
        owner_stack_start: u32,
        owner_stack_end: u32,
    ) -> Option<Self> {
        let address = frame as *const InterruptContextFrame as usize;
        if address > u32::MAX as usize
            || !interrupt_frame_address_is_within_stack(
                address as u32,
                owner_stack_start,
                owner_stack_end,
            )
        {
            return None;
        }
        Self::validate_stack_frame(frame, irq)
    }


    /// Legacy PIC IRQ line represented by this frame.
    pub fn irq(&self) -> u8 {
        self.irq
    }

    /// Original normalized CPU/assembly frame, borrowed without taking ownership.
    pub fn frame(&self) -> &'a InterruptContextFrame {
        self.frame
    }

    /// Copy the validated register image into an owned staging snapshot.
    ///
    /// The copied `saved_esp` remains tied to the source stack; this does not
    /// create a resumable task context or authorize switching in the IRQ handler.
    pub fn snapshot(&self) -> InterruptContextSnapshot {
        InterruptContextSnapshot {
            frame: *self.frame,
            source_frame_address: self.frame as *const InterruptContextFrame as usize,
            source_stack_handle: None,
            irq: self.irq,
        }
    }


    /// Bind a snapshot to the generation-bearing identity of a task stack.
    /// Materialization must provide this handle and revalidate the live pool.
    pub fn snapshot_for_task_stack(&self, handle: StackHandle) -> InterruptContextSnapshot {
        InterruptContextSnapshot {
            frame: *self.frame,
            source_frame_address: self.frame as *const InterruptContextFrame as usize,
            source_stack_handle: Some(handle),
            irq: self.irq,
        }
    }
}


/// Exercise the raw IRQ-frame validator against live stack-backed frames.
///
/// This covers every remapped PIC vector and rejects malformed frame fields
/// before the IDT is published. The local frame is valid, aligned kernel
/// memory for the duration of each validation call.
fn frame_validation_self_test() -> bool {
    let mut restore = InterruptContextRestoreFrame {
        frame: InterruptContextFrame {
        edi: 0,
        esi: 0,
        ebp: 0,
        saved_esp: 0,
        ebx: 0,
        edx: 0,
        ecx: 0,
        eax: 0,
        vector: LEGACY_PIC_VECTOR_BASE,
        error_code: 0,
        eip: 0x0010_0000,
        cs: 0x08,
        eflags: 0x0000_0202,
        },
    };
    let frame_ptr = &mut restore.frame as *mut InterruptContextFrame;
    let Some(expected_saved_esp) =
        validated_interrupt_frame_saved_esp(frame_ptr as usize)
    else {
        return false;
    };
    restore.frame.saved_esp = expected_saved_esp;

    // A validated IRQ can be copied into an owned staging value. The
    // snapshot must remain independent if the live interrupt frame changes.
    let snapshot = {
        let Some(validated) = KernelIrqFrame::validate_stack_frame(&restore.frame, 0) else {
            return false;
        };
        validated.snapshot()
    };

    // Bind task snapshots to the exact pool generation, not just an address.
    let Some(first_owner) = crate::task_stack::allocate_task_stack() else { return false; };
    let owner_bound_snapshot = {
        let Some(validated) = KernelIrqFrame::validate_stack_frame(&restore.frame, 0) else {
            unsafe { crate::task_stack::release_reaped_task_stack(first_owner.handle); }
            return false;
        };
        validated.snapshot_for_task_stack(first_owner.handle)
    };

    // A different simultaneously-live pool slot must not be accepted as the
    // owner of a snapshot, even though its generation and bounds are valid.
    let Some(other_owner) = crate::task_stack::allocate_task_stack() else {
        unsafe { crate::task_stack::release_reaped_task_stack(first_owner.handle); }
        return false;
    };
    let before_cross_slot_materialization = restore.frame;
    let cross_slot_materialization_rejected = unsafe {
        owner_bound_snapshot.materialize_on_stack(
            &mut restore,
            other_owner.bottom,
            other_owner.top,
            Some(other_owner.handle),
        )
    }.is_none() && restore.frame == before_cross_slot_materialization;
    let other_owner_released = unsafe {
        crate::task_stack::release_reaped_task_stack(other_owner.handle)
    };
    let released_owner = unsafe { crate::task_stack::release_reaped_task_stack(first_owner.handle) };
    let Some(replacement_owner) = crate::task_stack::allocate_task_stack() else { return false; };
    let same_slot_address_reused = first_owner.bottom == replacement_owner.bottom
        && first_owner.top == replacement_owner.top
        && first_owner.handle != replacement_owner.handle;
    let stale_snapshot_rejected = owner_bound_snapshot.source_stack_handle
        != Some(replacement_owner.handle)
        && !crate::task_stack::owns_task_stack(
            first_owner.handle, replacement_owner.bottom, replacement_owner.top,
        );
    // Exercise the public materialization gate itself: a stale snapshot must
    // reject the replacement generation before inspecting or writing a frame.
    let before_stale_materialization = restore.frame;
    let stale_materialization_rejected = unsafe {
        owner_bound_snapshot.materialize_on_stack(
            &mut restore,
            replacement_owner.bottom,
            replacement_owner.top,
            Some(replacement_owner.handle),
        )
    }.is_none() && restore.frame == before_stale_materialization;
    let replacement_released = unsafe {
        crate::task_stack::release_reaped_task_stack(replacement_owner.handle)
    };
    if !other_owner_released || !cross_slot_materialization_rejected
        || !released_owner || !same_slot_address_reused || !stale_snapshot_rejected
        || !stale_materialization_rejected || !replacement_released {
        return false;
    }

    if snapshot.irq() != 0 || snapshot.frame().saved_esp != expected_saved_esp
        || snapshot.frame().eip != restore.frame.eip || snapshot.frame().eflags != restore.frame.eflags
    {
        return false;
    }

    // Materialization preserves the source frame address and all register
    // fields; it cannot relocate the live stack image.
    let restore_address = &mut restore as *mut InterruptContextRestoreFrame as usize;
    if restore_address > u32::MAX as usize {
        return false;
    }
    let restore_bottom = restore_address as u32;
    let Some(restore_top) = restore_bottom.checked_add(INTERRUPT_CONTEXT_FRAME_BYTES as u32) else {
        return false;
    };
    // The snapshot is materialized in place: the post-IRETD ESP must
    // remain the original interrupted ESP so existing stack locals stay valid.
    let materialized_ok = {
        let Some(materialized) = (unsafe { snapshot.materialize_on_stack(
            &mut restore,
            restore_bottom,
            restore_top,
            None,
        ) }) else {
            return false;
        };
        let restore_frame = materialized.frame();
        materialized.irq() == snapshot.irq()
            && materialized.owner_stack_bounds() == (restore_bottom, restore_top)
            && materialized.stack_pointer() as u32 == restore_bottom
            && (materialized.stack_pointer() as usize).checked_add(IRQ_RESTORE_EIP_OFFSET)
                == Some(restore_bottom as usize + IRQ_FRAME_EIP_OFFSET)
            && restore_frame.saved_esp == restore_bottom + IRQ_FRAME_VECTOR_OFFSET as u32
            && restore_frame.edi == snapshot.frame().edi
            && restore_frame.esi == snapshot.frame().esi
            && restore_frame.ebp == snapshot.frame().ebp
            && restore_frame.ebx == snapshot.frame().ebx
            && restore_frame.edx == snapshot.frame().edx
            && restore_frame.ecx == snapshot.frame().ecx
            && restore_frame.eax == snapshot.frame().eax
            && restore_frame.vector == snapshot.frame().vector
            && restore_frame.error_code == snapshot.frame().error_code
            && restore_frame.eip == snapshot.frame().eip
            && restore_frame.cs == snapshot.frame().cs
            && restore_frame.eflags == snapshot.frame().eflags
    };
    if !materialized_ok {
        return false;
    }

    // A separate but otherwise valid stack allocation must be rejected:
    // copying only the IRQ frame would not move the interrupted stack locals.
    let mut relocated = restore;
    let relocated_bottom = &mut relocated as *mut InterruptContextRestoreFrame as usize;
    let Some(relocated_top) = relocated_bottom.checked_add(INTERRUPT_CONTEXT_FRAME_BYTES) else {
        return false;
    };
    if relocated_bottom > u32::MAX as usize || relocated_top > u32::MAX as usize
        || unsafe { snapshot.materialize_on_stack(
            &mut relocated,
            relocated_bottom as u32,
            relocated_top as u32,
            None,
        ) }.is_some()
    {
        return false;
    }

    // A snapshot with corrupted private source identity must not be accepted
    // at the real destination address. Rejection must leave the destination
    // frame unchanged.
    let mut forged_source = snapshot;
    forged_source.source_frame_address = restore_address.wrapping_add(4);
    let before_forged_attempt = restore;
    if unsafe { forged_source.materialize_on_stack(&mut restore, restore_bottom, restore_top, None) }.is_some()
        || restore.frame != before_forged_attempt.frame
    {
        return false;
    }

    // Invalid return-state data must be rejected before the destination is
    // written. Compare the complete architectural image, not selected fields.
    let before_invalid_return = restore.frame;
    let mut invalid_return = snapshot;
    invalid_return.frame.eflags |= 0x3000; // non-zero IOPL is unsupported
    if unsafe { invalid_return.materialize_on_stack(&mut restore, restore_bottom, restore_top, None) }.is_some()
        || restore.frame != before_invalid_return
    {
        return false;
    }

    // A null EIP is not a valid kernel return target; reject it before the
    // restore image is written, just like unsupported privilege flags.
    let mut null_eip_return = snapshot;
    null_eip_return.frame.eip = 0;
    if unsafe { null_eip_return.materialize_on_stack(&mut restore, restore_bottom, restore_top, None) }.is_some()
        || restore.frame != before_invalid_return
    {
        return false;
    }

    // A valid but different PIC vector must not be accepted under this
    // snapshot's original IRQ identity, and rejection must remain atomic.
    let mut mismatched_irq = snapshot;
    mismatched_irq.frame.vector = LEGACY_PIC_VECTOR_BASE + 1;
    if unsafe { mismatched_irq.materialize_on_stack(&mut restore, restore_bottom, restore_top, None) }.is_some()
        || restore.frame != before_invalid_return
    {
        return false;
    }
    // A structurally valid snapshot with a forged PUSHAD saved-ESP value
    // must not become a restore image merely because its fields look valid.
    let mut malformed_source = restore;
    malformed_source.frame.saved_esp = expected_saved_esp.wrapping_add(4);
    let malformed_snapshot = {
        let Some(validated) = KernelIrqFrame::validate(&malformed_source.frame, 0) else {
            return false;
        };
        validated.snapshot()
    };
    let malformed_bottom = &malformed_source as *const InterruptContextRestoreFrame as usize;
    let Some(malformed_top) = malformed_bottom.checked_add(INTERRUPT_CONTEXT_FRAME_BYTES) else {
        return false;
    };
    if malformed_bottom > u32::MAX as usize || malformed_top > u32::MAX as usize
        || unsafe { malformed_snapshot.materialize_on_stack(
            &mut malformed_source,
            malformed_bottom as u32,
            malformed_top as u32,
            None,
        ) }.is_some()
    {
        return false;
    }

    // Reject shifted, truncated and reversed destination ranges.
    if unsafe { snapshot.materialize_on_stack(&mut restore, restore_bottom + 4, restore_top, None) }.is_some()
        || unsafe { snapshot.materialize_on_stack(&mut restore, restore_bottom, restore_top - 1, None) }.is_some()
        || unsafe { snapshot.materialize_on_stack(&mut restore, restore_top, restore_bottom, None) }.is_some()
    {
        return false;
    }

    let original_eax = restore.frame.eax;
    restore.frame.eax = 0xA55A_3CC3;
    let snapshot_is_independent = snapshot.frame().eax == original_eax;
    restore.frame.eax = original_eax;
    if !snapshot_is_independent { return false; }

    // A structurally valid frame is accepted only when the complete 52-byte
    // image is contained by the caller-supplied owning-stack interval.
    let frame_address = frame_ptr as usize;
    if frame_address > u32::MAX as usize {
        return false;
    }
    let frame_bottom = frame_address as u32;
    let Some(frame_top) = frame_bottom.checked_add(INTERRUPT_CONTEXT_FRAME_BYTES as u32) else {
        return false;
    };
    if KernelIrqFrame::validate_stack_frame_in_bounds(&restore.frame, 0, frame_bottom, frame_top).is_none()
        || KernelIrqFrame::validate_stack_frame_in_bounds(
            &restore.frame, 0, frame_bottom + 4, frame_top,
        ).is_some()
        || KernelIrqFrame::validate_stack_frame_in_bounds(
            &restore.frame, 0, frame_bottom, frame_top - 1,
        ).is_some()
        || KernelIrqFrame::validate_stack_frame_in_bounds(
            &restore.frame, 0, frame_top, frame_bottom,
        ).is_some()
    {
        return false;
    }

    // The raw IRQ entry validator must reject frames outside the supplied
    // owner interval before it reads any frame field.
    if unsafe {
        validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_top)
    } != Some(0)
        || unsafe {
            validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom + 4, frame_top)
        }.is_some()
        || unsafe {
            validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_top - 1)
        }.is_some()
        || unsafe {
            validate_stack_frame_ptr_in_bounds(frame_ptr, frame_top, frame_bottom)
        }.is_some()
    {
        return false;
    }

    // All sixteen remapped PIC vectors must resolve to their exact IRQ line.
    for irq in 0..LEGACY_PIC_IRQ_COUNT as u8 {
        restore.frame.vector = LEGACY_PIC_VECTOR_BASE + irq as u32;
        if unsafe { validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_top) } != Some(irq) {
            return false;
        }
    }

    restore.frame.vector = LEGACY_PIC_VECTOR_BASE;
    restore.frame.saved_esp = expected_saved_esp.wrapping_add(4);
    if unsafe { validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_top) }.is_some() {
        return false;
    }

    restore.frame.saved_esp = expected_saved_esp;
    restore.frame.error_code = 1;
    if unsafe { validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_top) }.is_some() {
        return false;
    }

    restore.frame.error_code = 0;
    restore.frame.vector = LEGACY_PIC_VECTOR_BASE + LEGACY_PIC_IRQ_COUNT as u32;
    if unsafe { validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_top) }.is_some() {
        return false;
    }

    restore.frame.vector = LEGACY_PIC_VECTOR_BASE;
    // Reject non-ring-0 selectors, including common user code selectors
    // and arbitrary invalid values, before accepting an IRQ restore.frame.
    for selector in [0x0000, 0x0010, 0x001B, 0x0023, 0xFFFF].iter().copied() {
        restore.frame.cs = selector;
        if unsafe { validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_top) }.is_some() {
            return false;
        }
    }
    restore.frame.cs = 0x08;

    // The IRQ stub clears DF before Rust but IRETD must restore the
    // interrupted instruction's DF state. Do not apply the stricter
    // cooperative-task EFLAGS policy to this live interrupt restore.frame.
    restore.frame.eflags = 0x0000_0602;
    if unsafe { validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_top) }.is_none() {
        return false;
    }
    restore.frame.eflags = 0x0000_0202;

    // Exercise every bit in the forbidden EFLAGS mask independently. A
    // combined test can miss an accidentally omitted individual mask bit.
    let mut forbidden_bit = 0;
    while forbidden_bit < 32 {
        let flag = 1u32 << forbidden_bit;
        if EFLAGS_FORBIDDEN_KERNEL_RETURN & flag != 0 {
            restore.frame.eflags = 0x0000_0202 | flag;
            if unsafe { validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_top) }.is_some() {
                return false;
            }
        }
        forbidden_bit += 1;
    }
    restore.frame.eflags = 0x0000_0202;

    // Every non-zero byte offset must be rejected before the packed frame
    // can be interpreted. The ABI guarantees only four-byte frame alignment.
    let misaligned_one = (frame_ptr as *const u8)
        .wrapping_add(1)
        .cast::<InterruptContextFrame>();
    let misaligned_two = (frame_ptr as *const u8)
        .wrapping_add(2)
        .cast::<InterruptContextFrame>();
    let misaligned_three = (frame_ptr as *const u8)
        .wrapping_add(3)
        .cast::<InterruptContextFrame>();
    // A frame whose final byte falls outside the owner interval must fail for
    // every truncated tail, not merely the one-byte-short boundary.
    let short_by_two = frame_top - 2;
    let short_by_three = frame_top - 3;
    // This aligned address can represent a frame start in 32-bit mode, but
    // its complete 52-byte span would wrap past the final addressable byte.
    let wrapping_span = 0xFFFF_FFD0u32 as usize as *const InterruptContextFrame;
    unsafe { validate_stack_frame_ptr_in_bounds(core::ptr::null(), frame_bottom, frame_top) }.is_none()
        && unsafe { validate_stack_frame_ptr_in_bounds(misaligned_one, frame_bottom, frame_top) }.is_none()
        && unsafe { validate_stack_frame_ptr_in_bounds(misaligned_two, frame_bottom, frame_top) }.is_none()
        && unsafe { validate_stack_frame_ptr_in_bounds(misaligned_three, frame_bottom, frame_top) }.is_none()
        && unsafe { validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_bottom) }.is_none()
        && unsafe { validate_stack_frame_ptr_in_bounds(frame_ptr, 0, frame_top) }.is_none()
        && unsafe { validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, short_by_two) }.is_none()
        && unsafe { validate_stack_frame_ptr_in_bounds(frame_ptr, frame_bottom, short_by_three) }.is_none()
        && unsafe { validate_stack_frame_ptr_in_bounds(wrapping_span, 0xFFFF_F000, 0xFFFF_FFFF) }.is_none()
}

/// Verify every installed exception vector and reject a frame whose
/// PUSHAD saved-ESP field does not point at the normalized vector word.
fn exception_frame_validation_self_test() -> bool {
    if !kernel_return_eflags_domain_is_exhaustive()
        || !kernel_code_selector_domain_is_exhaustive()
    {
        return false;
    }
    let mut frame = InterruptContextFrame {
        edi: 0,
        esi: 0,
        ebp: 0,
        saved_esp: 0,
        ebx: 0,
        edx: 0,
        ecx: 0,
        eax: 0,
        vector: 0,
        error_code: 0,
        eip: 0x0010_0000,
        cs: 0x08,
        eflags: 0x0000_0202,
    };
    let frame_ptr = &mut frame as *mut InterruptContextFrame;
    let Some(expected_saved_esp) =
        validated_interrupt_frame_saved_esp(frame_ptr as usize)
    else {
        return false;
    };
    frame.saved_esp = expected_saved_esp;

    for vector in 0..EXCEPTION_VECTOR_COUNT as u32 {
        frame.vector = vector;
        frame.error_code = 0;
        if unsafe { validate_exception_frame_ptr(frame_ptr) }
            .map_or(true, |validated| validated.vector != vector)
        {
            return false;
        }

        // A nonzero word is valid exactly when the CPU pushes an error code
        // for this vector; synthetic-error stubs must keep their zero word.
        frame.error_code = 1;
        let accepted = unsafe { validate_exception_frame_ptr(frame_ptr) }.is_some();
        let nonzero_error_code_is_architecturally_valid =
            exception_vector_has_error_code(vector)
                && !exception_vector_has_fixed_zero_error_code(vector);
        if accepted != nonzero_error_code_is_architecturally_valid {
            return false;
        }

        // Selector-error vectors accept low-bit payloads, but their reserved
        // upper half must be rejected by the same runtime frame validator.
        frame.error_code = 0x0001_0000;
        let reserved_selector_bits_accepted =
            unsafe { validate_exception_frame_ptr(frame_ptr) }.is_some();
        let reserved_selector_bits_are_valid =
            exception_vector_has_error_code(vector)
                && !exception_vector_has_selector_error_code(vector)
                && !exception_vector_has_fixed_zero_error_code(vector);
        if reserved_selector_bits_accepted != reserved_selector_bits_are_valid {
            return false;
        }
    }
    frame.error_code = 0;

    // Exception frames are diagnostic-only in this kernel and must describe
    // a supported ring-0 return image, just like IRQ frames. Reject a user
    // code selector and privileged/reserved EFLAGS before accepting the frame.
    frame.cs = 0x10;
    if unsafe { validate_exception_frame_ptr(frame_ptr) }.is_some() {
        return false;
    }
    frame.cs = 0x08;
    frame.eflags = 0x0000_3002;
    if unsafe { validate_exception_frame_ptr(frame_ptr) }.is_some() {
        return false;
    }
    frame.eflags = 0x0000_0202;

    // Page zero is intentionally unmapped, so a null EIP must never be
    // accepted as a resumable ring-0 exception return address.
    frame.eip = 0;
    if unsafe { validate_exception_frame_ptr(frame_ptr) }.is_some() {
        return false;
    }
    frame.eip = 0x0010_0000;

    frame.vector = EXCEPTION_VECTOR_COUNT as u32;
    if unsafe { validate_exception_frame_ptr(frame_ptr) }.is_some() {
        return false;
    }

    frame.vector = 14;
    frame.saved_esp = expected_saved_esp.wrapping_add(4);
    if unsafe { validate_exception_frame_ptr(frame_ptr) }.is_some() {
        return false;
    }
    frame.saved_esp = expected_saved_esp;

    let misaligned = (frame_ptr as *const u8)
        .wrapping_add(1)
        .cast::<InterruptContextFrame>();
    let wrapping_span = 0xFFFF_FFD0u32 as usize as *const InterruptContextFrame;
    let frame_bottom = frame_ptr as usize as u32;
    let Some(frame_top) = frame_bottom.checked_add(INTERRUPT_CONTEXT_FRAME_BYTES as u32) else {
        return false;
    };
    let valid_owner_bounds_accept = unsafe {
        validate_exception_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_top).is_some()
    };
    let wrong_owner_start = frame_bottom.checked_add(4).unwrap_or(frame_bottom);
    let short_owner_end = frame_top - 1;
    let invalid_owner_bounds_reject = unsafe {
        validate_exception_frame_ptr_in_bounds(frame_ptr, wrong_owner_start, frame_top).is_none()
            && validate_exception_frame_ptr_in_bounds(frame_ptr, frame_bottom, short_owner_end).is_none()
            && validate_exception_frame_ptr_in_bounds(frame_ptr, frame_bottom, frame_bottom).is_none()
            && validate_exception_frame_ptr_in_bounds(frame_ptr, 0, frame_top).is_none()
            && validate_exception_frame_ptr_in_bounds(wrapping_span, 0xFFFF_F000, 0xFFFF_FFFF).is_none()
    };
    let malformed_frame_rejected = unsafe {
        validate_exception_frame_ptr(core::ptr::null()).is_none()
            && validate_exception_frame_ptr(misaligned).is_none()
            && validate_exception_frame_ptr(wrapping_span).is_none()
    };
    malformed_frame_rejected && valid_owner_bounds_accept && invalid_owner_bounds_reject
}

#[repr(C, packed)]
struct Idtr { limit: u16, base: u32 }

// LIDT reads a six-byte pseudo-descriptor: a 16-bit limit followed by a
// 32-bit linear base. Keep this packed ABI explicit at compile time.
const _: [(); 6] = [(); size_of::<Idtr>()];
const _: [(); 0] = [(); core::mem::offset_of!(Idtr, limit)];
const _: [(); 2] = [(); core::mem::offset_of!(Idtr, base)];

extern "C" {
    fn lionos_load_idt(pointer: *const Idtr);
}

static mut IDT: [IdtEntry; IDT_ENTRY_COUNT] = [IdtEntry::EMPTY; IDT_ENTRY_COUNT];
extern "C" {
    fn lionos_fatal_interrupt() -> !;
    static lionos_exception_stub_table: [u32; EXCEPTION_VECTOR_COUNT];
    static lionos_irq_stub_table: [u32; LEGACY_PIC_IRQ_COUNT];
}

/// Install exception and IRQ gates. Other vectors remain fail-closed.
///
/// Keep this routine in the kernel-entry frame: current QEMU diagnostics show
/// the IDTR load and the final instruction in this routine complete, but the
/// separate function epilogue does not return to its caller in the bootstrap
/// environment. Inlining removes that extra return boundary while the entry
/// path is being stabilized.
#[inline(always)]
pub(crate) unsafe fn init() {
    // Rewriting the live descriptor table with IF set could expose a partially
    // installed gate to a maskable interrupt. Preserve flags and fail closed
    // before touching the table if the caller did not enter a critical section.
    let current_eflags: u32;
    unsafe {
        asm!("pushfd", "pop {0:e}", out(reg) current_eflags, options(preserves_flags));
    }
    if !idt_mutation_allowed(current_eflags) {
        crate::serial_write("[FAIL] IDT initialization requires maskable interrupts disabled\n");
        crate::halt_forever();
    }
    if !frame_validation_self_test() {
        crate::serial_write("[FAIL] IDT raw IRQ-frame validation self-test failed\n");
        crate::halt_forever();
    }
    if !unhandled_irq_transaction_self_test() {
        crate::serial_write("[FAIL] Unhandled legacy IRQ quarantine/EOI ordering self-test failed\n");
        crate::halt_forever();
    }
    crate::serial_write("[ OK ] Unhandled legacy IRQs are quarantined before EOI, with completion attempted even after mask failure\n");
    crate::serial_write("[ OK ] IDT raw IRQ-frame validation covers all PIC vectors and malformed frames\n");
    crate::serial_write("[ OK ] IDT IRQ snapshots validate complete restore images before atomic in-place materialization\n");
    crate::serial_write("[ OK ] IDT validated IRQ frames can be copied into independent owned snapshots\n");
    crate::serial_write("[ OK ] IDT IRQ-frame validation enforces complete owning-stack bounds\n");
    crate::serial_write("[ OK ] IRQ-frame raw-pointer validator checks trusted stack bounds before dereference\n");
    crate::serial_write("[ OK ] IRQ-frame bounds reject all unaligned offsets and degenerate owner ranges\n");
    if !exception_frame_validation_self_test() {
        crate::serial_write("[FAIL] IDT raw exception-frame validation self-test failed\n");
        crate::halt_forever();
    }
    crate::serial_write("[ OK ] IDT exception-frame validation checks all vectors, error-code layouts, exhaustive 16-bit EFLAGS and CS selector domains, and malformed frames\n");
    crate::serial_write("[ OK ] IDT exception-frame bounds validation rejects frames outside trusted owner intervals before dereference\n");
    crate::serial_write("[ OK ] IDT return-frame validation rejects null EIP targets for IRQ and exception frames\n");
    if !page_fault_error_code_self_test() {
        crate::serial_write("[FAIL] Page-fault error-code decoder self-test failed\n");
        crate::halt_forever();
    }
    crate::serial_write("[ OK ] Page-fault error-code decoder covers protection, access, privilege, reserved, fetch, key, shadow-stack and SGX flags\n");
    if !segment_selector_error_code_self_test() {
        crate::serial_write("[FAIL] Segment-selector exception error-code self-test failed\n");
        crate::halt_forever();
    }
    crate::serial_write("[ OK ] #TS/#NP/#SS/#GP selector decoder exhausts all 16-bit values and ignores reserved upper bits\n");
    if !exception_vector_names_self_test() {
        crate::serial_write("[FAIL] Architectural exception-vector name table self-test failed\n");
        crate::halt_forever();
    }
    crate::serial_write("[ OK ] Architectural exception-vector names cover all 32 CPU vectors and reject out-of-range values\n");
    crate::serial_write("[ OK ] IDT IRQ-frame validation rejects every forbidden EFLAGS bit and unsupported CS selector\n");
    crate::serial_write("[ OK ] IDT IRQ-frame validation preserves interrupted DF across CLD and IRETD\n");
    crate::serial_write("[TRACE] IDT: begin initialization\n");
    let fallback = lionos_fatal_interrupt as *const () as usize as u32;
    let fallback_gate = IdtEntry::interrupt_gate(fallback);
    for index in 0..IDT_ENTRY_COUNT {
        core::ptr::write_volatile(core::ptr::addr_of_mut!(IDT).cast::<IdtEntry>().add(index), fallback_gate);
    }
    crate::serial_write("[TRACE] IDT: fallback gates installed\n");

    for vector in 0..EXCEPTION_VECTOR_COUNT {
        let handler = core::ptr::read_volatile(
            core::ptr::addr_of!(lionos_exception_stub_table).cast::<u32>().add(vector)
        );
        let gate = IdtEntry::interrupt_gate(handler);
        core::ptr::write_volatile(core::ptr::addr_of_mut!(IDT).cast::<IdtEntry>().add(vector), gate);
    }

    crate::serial_write("[TRACE] IDT: exception gates installed\n");

    for irq in 0..LEGACY_PIC_IRQ_COUNT {
        let handler = core::ptr::read_volatile(
            core::ptr::addr_of!(lionos_irq_stub_table).cast::<u32>().add(irq)
        );
        let gate = IdtEntry::interrupt_gate(handler);
        core::ptr::write_volatile(
            core::ptr::addr_of_mut!(IDT).cast::<IdtEntry>().add(LEGACY_PIC_VECTOR_BASE as usize + irq),
            gate,
        );
    }

    crate::serial_write("[TRACE] IDT: IRQ gates installed\n");
 
    // Audit the complete table before LIDT: every vector must resolve to its
    // intended stub, use the kernel code selector and be a present 32-bit
    // interrupt gate. Unused vectors remain bound to the fatal fallback.
    for vector in 0..IDT_ENTRY_COUNT {
        let expected_handler = if vector < EXCEPTION_VECTOR_COUNT {
            core::ptr::read_volatile(
                core::ptr::addr_of!(lionos_exception_stub_table).cast::<u32>().add(vector)
            )
        } else if vector >= LEGACY_PIC_VECTOR_BASE as usize
            && vector < LEGACY_PIC_VECTOR_BASE as usize + LEGACY_PIC_IRQ_COUNT
        {
            core::ptr::read_volatile(
                core::ptr::addr_of!(lionos_irq_stub_table).cast::<u32>()
                    .add(vector - LEGACY_PIC_VECTOR_BASE as usize)
            )
        } else {
            fallback
        };
        let installed = core::ptr::read_volatile(
            core::ptr::addr_of!(IDT).cast::<IdtEntry>().add(vector)
        );
        if !idt_gate_matches(installed, expected_handler) {
            crate::serial_write("[FAIL] IDT descriptor audit rejected vector ");
            crate::serial_hex(vector as u32);
            crate::serial_write("\n");
            crate::halt_forever();
        }
    }
    crate::serial_write("[ OK ] IDT audit verified all 256 installed gates before LIDT\n");
    let pointer = Idtr {
        limit: IDT_LIMIT,
        base: core::ptr::addr_of!(IDT) as u32,
    };
    crate::serial_write("[TRACE] IDT: loading IDTR through assembly ABI\n");
    lionos_load_idt(core::ptr::addr_of!(pointer));
    crate::serial_write("[TRACE] IDT: IDTR loaded\n");
}

/// CPU exceptions are diagnostic and fatal.
#[no_mangle]
pub extern "C" fn lionos_exception_handler(frame: *const InterruptContextFrame) -> ! {
    let _interrupt_guard = crate::arch::context::InterruptHandlerGuard::try_enter()
        .unwrap_or_else(|| crate::halt_forever());
    let frame = match unsafe { validate_exception_frame_ptr(frame) } {
        Some(frame) => frame,
        None => {
            crate::serial_write("[EXCEPTION] malformed exception-frame pointer or vector\n");
            crate::halt_forever();
        }
    };
    crate::serial_write("[EXCEPTION] vector=");
    crate::serial_hex(frame.vector);
    crate::serial_write(" name=");
    crate::serial_write(exception_vector_name(frame.vector));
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
        let decoded = decode_page_fault_error_code(frame.error_code);
        crate::serial_write(" cause=");
        crate::serial_write(if decoded.protection_violation { "protection" } else { "not-present" });
        crate::serial_write(" write=");
        crate::serial_hex(decoded.write_access as u32);
        crate::serial_write(" user=");
        crate::serial_hex(decoded.user_access as u32);
        crate::serial_write(" reserved=");
        crate::serial_hex(decoded.reserved_bit_violation as u32);
        crate::serial_write(" instruction-fetch=");
        crate::serial_hex(decoded.instruction_fetch as u32);
        crate::serial_write(" protection-key=");
        crate::serial_hex(decoded.protection_key_violation as u32);
        crate::serial_write(" shadow-stack=");
        crate::serial_hex(decoded.shadow_stack_access as u32);
        crate::serial_write(" sgx=");
        crate::serial_hex(decoded.sgx_violation as u32);
        crate::serial_write("\n");

        if controlled_page_fault_matches(fault_address, frame.error_code) {
            crate::serial_write("[ OK ] Page-fault CR2 and exact supervisor write/not-present error-code self-test passed\n");
        } else {
            crate::serial_write("[FAIL] Controlled page-fault address or exact supervisor write/not-present error code mismatch\n");
        }
    } else if matches!(frame.vector, 10 | 11 | 12 | 13) {
        let decoded = decode_segment_selector_error_code(frame.error_code);
        crate::serial_write("[SELECTOR FAULT] external=");
        crate::serial_hex(decoded.external_event as u32);
        crate::serial_write(" table=");
        crate::serial_write(if decoded.idt_reference { "IDT" } else if decoded.ldt_reference { "LDT" } else { "GDT-or-null" });
        crate::serial_write(" index=");
        crate::serial_hex(decoded.selector_index as u32);
        crate::serial_write("\n");
    }
    crate::halt_forever()
}

/// Acknowledge a remapped legacy IRQ. The PIC remains masked during this stage.
#[no_mangle]
pub extern "C" fn lionos_irq_handler(frame: *const InterruptContextFrame) {
    let _interrupt_guard = crate::arch::context::InterruptHandlerGuard::try_enter()
        .unwrap_or_else(|| crate::halt_forever());
    // Resolve owner identity and bounds from one scheduler-locked snapshot.
    // Pool-backed tasks additionally revalidate the generation-bearing handle
    // at IRQ entry, so address reuse alone cannot authenticate an old owner.
    let scheduler_owner = match crate::scheduler_runtime::active_irq_stack_owner() {
        Ok(owner) => owner,
        Err(()) => {
            crate::serial_write("[IRQ] active scheduler context has invalid stack ownership metadata\n");
            crate::halt_forever();
        }
    };
    let bounds = match scheduler_owner {
        Some((owner, bounds)) => {
            if !crate::scheduler_runtime::active_irq_stack_owner_is_live(&owner, bounds) {
                crate::serial_write("[IRQ] active stack owner identity is no longer live\n");
                crate::halt_forever();
            }
            Some(bounds)
        }
        None => bootstrap_stack_bounds(),
    };
    let (owner_stack_start, owner_stack_end) = match bounds {
        Some(bounds) => bounds,
        None => {
            crate::serial_write("[IRQ] no trusted stack bounds for interrupt frame\n");
            crate::halt_forever();
        }
    };
    let validated_irq = match unsafe {
        validate_stack_frame_ptr_in_bounds(frame, owner_stack_start, owner_stack_end)
    } {
        Some(validated_irq) => validated_irq,
        None => {
            crate::serial_write("[IRQ] malformed normalized kernel interrupt frame\n");
            crate::halt_forever();
        }
    };
    let completion = match unsafe { super::pic::begin_irq(validated_irq) } {
        Some(completion) => completion,
        None => crate::halt_forever(),
    };
    if !completion.requires_eoi() {
        // Spurious IRQ7/15 was already handled according to the 8259 rules.
        return;
    }

    // Route only to the device owned by this line while the PIC still marks
    // the IRQ in service. Unregistered lines are acknowledged without touching
    // unrelated device controllers.
    match legacy_irq_route(validated_irq) {
        Some(LegacyIrqRoute::Pit) => super::pit::handle_irq(validated_irq),
        Some(LegacyIrqRoute::Keyboard) => super::keyboard::handle_irq(validated_irq),
        Some(LegacyIrqRoute::Cascade) => {
            // IRQ2 is the 8259 master-to-slave cascade input, not an
            // independently routable device. Never quarantine it: masking
            // this line would suppress every enabled slave IRQ (8..=15).
        }
        Some(LegacyIrqRoute::Unhandled) => {
            // A valid but unregistered source must not be allowed to generate
            // an unbounded stream of interrupts. Quarantine its line first,
            // then complete the PIC transaction before optional serial output.
            // Even a failed mask readback must not leave the IRQ in service.
            let outcome = quarantine_unhandled_irq_with(
                validated_irq,
                |irq| unsafe { super::pic::mask_irq(irq) },
                || unsafe { super::pic::finish_irq(completion) },
            );
            match outcome {
                UnhandledIrqOutcome::CompletionFailed => {
                    crate::serial_write("[IRQ] failed to complete PIC acknowledgement\n");
                    crate::halt_forever();
                }
                UnhandledIrqOutcome::MaskFailed => {
                    LEGACY_IRQ_COUNTS[validated_irq as usize].fetch_add(1, Ordering::Relaxed);
                    crate::serial_write("[IRQ] failed to quarantine unhandled legacy line\n");
                    crate::halt_forever();
                }
                UnhandledIrqOutcome::Completed => {
                    LEGACY_IRQ_COUNTS[validated_irq as usize].fetch_add(1, Ordering::Relaxed);
                    crate::serial_write("[IRQ] quarantined unhandled legacy line ");
                    crate::serial_hex(validated_irq as u32);
                    crate::serial_write("\n");
                    return;
                }
            }
        },
        None => {
            crate::serial_write("[IRQ] validated line has no legacy route\n");
            crate::halt_forever();
        }
    }
    if !unsafe { super::pic::finish_irq(completion) } {
        crate::serial_write("[IRQ] failed to complete PIC acknowledgement\n");
        crate::halt_forever();
    }
    LEGACY_IRQ_COUNTS[validated_irq as usize].fetch_add(1, Ordering::Relaxed);
}
