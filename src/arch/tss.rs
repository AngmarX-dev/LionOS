//! 32-bit x86 Task State Segment for future privilege transitions.
use core::arch::asm;
use core::mem::size_of;
use core::sync::atomic::{AtomicU8, Ordering};

#[repr(C)]
struct TaskStateSegment {
    previous_task: u16, reserved0: u16,
    esp0: u32, ss0: u16, reserved1: u16,
    esp1: u32, ss1: u16, reserved2: u16,
    esp2: u32, ss2: u16, reserved3: u16,
    cr3: u32, eip: u32, eflags: u32,
    eax: u32, ecx: u32, edx: u32, ebx: u32,
    esp: u32, ebp: u32, esi: u32, edi: u32,
    es: u16, reserved4: u16, cs: u16, reserved5: u16,
    ss: u16, reserved6: u16, ds: u16, reserved7: u16,
    fs: u16, reserved8: u16, gs: u16, reserved9: u16,
    ldt_selector: u16, reserved10: u16, trap: u16, io_map_base: u16,
}

// The 32-bit architectural TSS layout is consumed directly by the CPU.
// Pin every architectural field offset so edits cannot silently corrupt the
// descriptor layout used by privilege transitions and hardware task state.
const TSS_DESCRIPTOR_LIMIT: u32 = (size_of::<TaskStateSegment>() - 1) as u32;
const TSS_IO_MAP_BASE: u16 = size_of::<TaskStateSegment>() as u16;
const TSS_KERNEL_DATA_SELECTOR: u16 = 0x10;
const EFLAGS_INTERRUPT_ENABLE: u32 = 1 << 9;

/// TSS hardware state may only be published or changed with local IRQs masked.
const fn tss_mutation_allowed(eflags: u32) -> bool {
    eflags & EFLAGS_INTERRUPT_ENABLE == 0
}

const _: [(); 1] = [(); tss_mutation_allowed(0x2) as usize];
const _: [(); 1] = [(); tss_mutation_allowed(0x202) as usize ^ 1];

#[inline]
fn local_tss_mutation_allowed() -> bool {
    let eflags: u32;
    unsafe {
        asm!("pushfd", "pop {0:e}", out(reg) eflags, options(nomem));
    }
    tss_mutation_allowed(eflags)
}

/// A bitmap base beyond the descriptor limit means no I/O bitmap is present;
/// the processor therefore denies port-I/O instructions at CPL3.
const fn tss_io_bitmap_denies_user_io(io_map_base: u16, descriptor_limit: u32) -> bool {
    io_map_base as u32 > descriptor_limit
}

const _: [(); 1] = [(); tss_io_bitmap_denies_user_io(TSS_IO_MAP_BASE, TSS_DESCRIPTOR_LIMIT) as usize];
const _: [(); 0] = [(); tss_io_bitmap_denies_user_io(103, 103) as usize];
const _: [(); 0] = [(); tss_io_bitmap_denies_user_io(104, 104) as usize];
const _: [(); 0] = [(); tss_io_bitmap_denies_user_io(0, TSS_DESCRIPTOR_LIMIT) as usize];
const _: [(); 104] = [(); size_of::<TaskStateSegment>()];
const _: [(); 0] = [(); core::mem::offset_of!(TaskStateSegment, previous_task)];
const _: [(); 4] = [(); core::mem::offset_of!(TaskStateSegment, esp0)];
const _: [(); 8] = [(); core::mem::offset_of!(TaskStateSegment, ss0)];
const _: [(); 12] = [(); core::mem::offset_of!(TaskStateSegment, esp1)];
const _: [(); 16] = [(); core::mem::offset_of!(TaskStateSegment, ss1)];
const _: [(); 20] = [(); core::mem::offset_of!(TaskStateSegment, esp2)];
const _: [(); 24] = [(); core::mem::offset_of!(TaskStateSegment, ss2)];
const _: [(); 28] = [(); core::mem::offset_of!(TaskStateSegment, cr3)];
const _: [(); 32] = [(); core::mem::offset_of!(TaskStateSegment, eip)];
const _: [(); 36] = [(); core::mem::offset_of!(TaskStateSegment, eflags)];
const _: [(); 40] = [(); core::mem::offset_of!(TaskStateSegment, eax)];
const _: [(); 44] = [(); core::mem::offset_of!(TaskStateSegment, ecx)];
const _: [(); 48] = [(); core::mem::offset_of!(TaskStateSegment, edx)];
const _: [(); 52] = [(); core::mem::offset_of!(TaskStateSegment, ebx)];
const _: [(); 56] = [(); core::mem::offset_of!(TaskStateSegment, esp)];
const _: [(); 60] = [(); core::mem::offset_of!(TaskStateSegment, ebp)];
const _: [(); 64] = [(); core::mem::offset_of!(TaskStateSegment, esi)];
const _: [(); 68] = [(); core::mem::offset_of!(TaskStateSegment, edi)];
const _: [(); 72] = [(); core::mem::offset_of!(TaskStateSegment, es)];
const _: [(); 76] = [(); core::mem::offset_of!(TaskStateSegment, cs)];
const _: [(); 80] = [(); core::mem::offset_of!(TaskStateSegment, ss)];
const _: [(); 84] = [(); core::mem::offset_of!(TaskStateSegment, ds)];
const _: [(); 88] = [(); core::mem::offset_of!(TaskStateSegment, fs)];
const _: [(); 92] = [(); core::mem::offset_of!(TaskStateSegment, gs)];
const _: [(); 96] = [(); core::mem::offset_of!(TaskStateSegment, ldt_selector)];
const _: [(); 100] = [(); core::mem::offset_of!(TaskStateSegment, trap)];
const _: [(); 102] = [(); core::mem::offset_of!(TaskStateSegment, io_map_base)];

impl TaskStateSegment {
    const fn new() -> Self {
        Self {
            previous_task:0,reserved0:0,esp0:0,ss0:TSS_KERNEL_DATA_SELECTOR,reserved1:0,
            esp1:0,ss1:0,reserved2:0,esp2:0,ss2:0,reserved3:0,
            cr3:0,eip:0,eflags:0,eax:0,ecx:0,edx:0,ebx:0,
            esp:0,ebp:0,esi:0,edi:0,
            es:0,reserved4:0,cs:0,reserved5:0,ss:0,reserved6:0,
            ds:0,reserved7:0,fs:0,reserved8:0,gs:0,reserved9:0,
            ldt_selector:0,reserved10:0,trap:0,
            io_map_base:TSS_IO_MAP_BASE,
        }
    }
}

static mut TSS: TaskStateSegment = TaskStateSegment::new();
const TSS_UNINITIALIZED: u8 = 0;
const TSS_INITIALIZING: u8 = 1;
const TSS_ACTIVE: u8 = 2;
static TSS_STATE: AtomicU8 = AtomicU8::new(TSS_UNINITIALIZED);
// Immutable after publication of TSS_ACTIVE; only the BSP owns this TSS.
static mut TSS_STACK_BOTTOM: u32 = 0;
static mut TSS_STACK_LIMIT: u32 = 0;
pub(crate) use super::gdt::TSS_SELECTOR;

/// Validate the one-way TSS initialization state transition.
const fn tss_initialization_can_start(state: u8) -> bool {
    state == TSS_UNINITIALIZED
}

const _: [(); 1] = [(); tss_initialization_can_start(TSS_UNINITIALIZED) as usize];
const _: [(); 0] = [(); tss_initialization_can_start(TSS_INITIALIZING) as usize];
const _: [(); 0] = [(); tss_initialization_can_start(TSS_ACTIVE) as usize];

/// The CPU pushes five dwords on a privilege transition and some exception
/// vectors push a sixth error-code dword. Reserve the larger architectural frame.
const TSS_PRIVILEGE_FRAME_BYTES: u32 = 24;

/// Validate a complete, aligned stack interval with room for the CPU frame.
const fn kernel_stack_bounds_valid(stack_bottom: u32, stack_top: u32) -> bool {
    stack_bottom != 0
        && stack_bottom & 0xF == 0
        && stack_top & 0xF == 0
        && stack_top > stack_bottom
        && match stack_bottom.checked_add(TSS_PRIVILEGE_FRAME_BYTES) {
            Some(minimum_top) => stack_top >= minimum_top,
            None => false,
        }
}

/// ESP0 must be aligned and leave the architectural privilege frame inside
/// the exact stack interval registered during TSS initialization.
const fn kernel_stack_pointer_valid(
    stack_top: u32,
    stack_bottom: u32,
    stack_limit: u32,
) -> bool {
    kernel_stack_bounds_valid(stack_bottom, stack_limit)
        && stack_top & 0xF == 0
        && stack_top >= stack_bottom + TSS_PRIVILEGE_FRAME_BYTES
        && stack_top <= stack_limit
}

/// Runtime stack updates are accepted only after TR has been loaded and only
/// within the bootstrap stack interval registered before LTR.
const fn tss_stack_update_allowed(
    state: u8,
    stack_top: u32,
    stack_bottom: u32,
    stack_limit: u32,
) -> bool {
    state == TSS_ACTIVE
        && kernel_stack_pointer_valid(stack_top, stack_bottom, stack_limit)
}

const _: [(); 1] = [(); kernel_stack_bounds_valid(0x0010_0000, 0x0011_0000) as usize];
// With 16-byte alignment, 32 bytes is the first representable interval >= 24.
const _: [(); 1] = [(); kernel_stack_bounds_valid(0x0010_0000, 0x0010_0020) as usize];
const _: [(); 0] = [(); kernel_stack_bounds_valid(0x0010_0000, 0x0010_0010) as usize];
const _: [(); 0] = [(); kernel_stack_bounds_valid(0, 0x0011_0000) as usize];
const _: [(); 0] = [(); kernel_stack_bounds_valid(0x0010_0001, 0x0011_0000) as usize];
const _: [(); 0] = [(); kernel_stack_bounds_valid(0x0010_0000, 0x000F_FFF0) as usize];
const _: [(); 0] = [(); kernel_stack_bounds_valid(0xFFFF_FFF0, 0x0000_0000) as usize];
const _: [(); 1] = [(); kernel_stack_pointer_valid(0x0011_0000, 0x0010_0000, 0x0011_0000) as usize];
const _: [(); 1] = [(); kernel_stack_pointer_valid(0x0010_0020, 0x0010_0000, 0x0011_0000) as usize];
const _: [(); 0] = [(); kernel_stack_pointer_valid(0x0010_0010, 0x0010_0000, 0x0011_0000) as usize];
const _: [(); 0] = [(); kernel_stack_pointer_valid(0x000F_FFF0, 0x0010_0000, 0x0011_0000) as usize];
const _: [(); 0] = [(); kernel_stack_pointer_valid(0x0011_0010, 0x0010_0000, 0x0011_0000) as usize];
const _: [(); 0] = [(); kernel_stack_pointer_valid(0x0010_0021, 0x0010_0000, 0x0011_0000) as usize];
const _: [(); 1] = [(); tss_stack_update_allowed(TSS_ACTIVE, 0x0011_0000, 0x0010_0000, 0x0011_0000) as usize];
const _: [(); 0] = [(); tss_stack_update_allowed(TSS_UNINITIALIZED, 0x0011_0000, 0x0010_0000, 0x0011_0000) as usize];
const _: [(); 0] = [(); tss_stack_update_allowed(TSS_INITIALIZING, 0x0011_0000, 0x0010_0000, 0x0011_0000) as usize];
const _: [(); 0] = [(); tss_stack_update_allowed(TSS_ACTIVE, 0x000F_FFF0, 0x0010_0000, 0x0011_0000) as usize];

/// Validate the published TSS metadata before trusting its privilege stack.
const fn tss_runtime_metadata_valid(
    state: u8,
    stack_top: u32,
    stack_bottom: u32,
    stack_limit: u32,
    ss0: u16,
    io_map_base: u16,
    descriptor_busy: bool,
) -> bool {
    descriptor_busy
        && ss0 == TSS_KERNEL_DATA_SELECTOR
        && tss_stack_update_allowed(state, stack_top, stack_bottom, stack_limit)
        && tss_io_bitmap_denies_user_io(io_map_base, TSS_DESCRIPTOR_LIMIT)
}

const _: [(); 1] = [(); tss_runtime_metadata_valid(
    TSS_ACTIVE, 0x0011_0000, 0x0010_0000, 0x0011_0000, TSS_KERNEL_DATA_SELECTOR, TSS_IO_MAP_BASE, true,
) as usize];
const _: [(); 0] = [(); tss_runtime_metadata_valid(
    TSS_INITIALIZING, 0x0011_0000, 0x0010_0000, 0x0011_0000, TSS_KERNEL_DATA_SELECTOR, TSS_IO_MAP_BASE, true,
) as usize];
const _: [(); 0] = [(); tss_runtime_metadata_valid(
    TSS_ACTIVE, 0x0011_0010, 0x0010_0000, 0x0011_0000, TSS_KERNEL_DATA_SELECTOR, TSS_IO_MAP_BASE, true,
) as usize];
const _: [(); 0] = [(); tss_runtime_metadata_valid(
    TSS_ACTIVE, 0x0011_0000, 0x0010_0000, 0x0011_0000, TSS_KERNEL_DATA_SELECTOR, 0, true,
) as usize];
const _: [(); 0] = [(); tss_runtime_metadata_valid(
    TSS_ACTIVE, 0x0011_0000, 0x0010_0000, 0x0011_0000, TSS_KERNEL_DATA_SELECTOR, TSS_IO_MAP_BASE, false,
) as usize];
const _: [(); 0] = [(); tss_runtime_metadata_valid(
    TSS_ACTIVE, 0x0011_0000, 0x0010_0000, 0x0011_0000, 0x18, TSS_IO_MAP_BASE, true,
) as usize];

/// Install the TSS descriptor and load TR with an explicitly bounded bootstrap stack.
///
/// The interval is retained for subsequent ESP0 updates; a candidate pointer
/// must remain inside it and leave room for the CPU's privilege frame. The
/// operation is crate-private and performs the one-time transition to active.
#[must_use = "TSS initialization must succeed before privilege transitions can rely on ESP0"]
pub(crate) unsafe fn init(stack_bottom: u32, stack_top: u32) -> bool {
    // Do not partially publish processor-visible TSS state while a local IRQ
    // could observe the initialization transition or its descriptor handoff.
    if !local_tss_mutation_allowed() {
        return false;
    }
    if !kernel_stack_bounds_valid(stack_bottom, stack_top)
        || !kernel_stack_pointer_valid(stack_top, stack_bottom, stack_top)
        || !tss_io_bitmap_denies_user_io(TSS_IO_MAP_BASE, TSS_DESCRIPTOR_LIMIT)
    {
        return false;
    }
    if TSS_STATE.compare_exchange(
        TSS_UNINITIALIZED,
        TSS_INITIALIZING,
        Ordering::Acquire,
        Ordering::Relaxed,
    ).is_err() {
        // LTR marks the descriptor busy. Never rewrite it or reload TR after
        // the one-time bootstrap installation has completed.
        return false;
    }

    let tss_ptr = core::ptr::addr_of_mut!(TSS);
    core::ptr::write_volatile(core::ptr::addr_of_mut!((*tss_ptr).esp0), stack_top);
    core::ptr::write_volatile(core::ptr::addr_of_mut!((*tss_ptr).ss0), TSS_KERNEL_DATA_SELECTOR);
    core::ptr::write_volatile(core::ptr::addr_of_mut!(TSS_STACK_BOTTOM), stack_bottom);
    core::ptr::write_volatile(core::ptr::addr_of_mut!(TSS_STACK_LIMIT), stack_top);
    core::ptr::write_volatile(
        core::ptr::addr_of_mut!((*tss_ptr).io_map_base),
        TSS_IO_MAP_BASE,
    );
    if !crate::arch::gdt::install_tss_descriptor(
        tss_ptr as u32,
        TSS_DESCRIPTOR_LIMIT,
    ) {
        core::ptr::write_volatile(core::ptr::addr_of_mut!(TSS_STACK_BOTTOM), 0);
        core::ptr::write_volatile(core::ptr::addr_of_mut!(TSS_STACK_LIMIT), 0);
        TSS_STATE.store(TSS_UNINITIALIZED, Ordering::Release);
        return false;
    }
    let installed_io_map_base = core::ptr::read_volatile(
        core::ptr::addr_of!((*tss_ptr).io_map_base),
    );
    if !tss_io_bitmap_denies_user_io(installed_io_map_base, TSS_DESCRIPTOR_LIMIT) {
        core::ptr::write_volatile(core::ptr::addr_of_mut!(TSS_STACK_BOTTOM), 0);
        core::ptr::write_volatile(core::ptr::addr_of_mut!(TSS_STACK_LIMIT), 0);
        TSS_STATE.store(TSS_UNINITIALIZED, Ordering::Release);
        return false;
    }
    asm!("ltr ax", in("ax") TSS_SELECTOR, options(nostack, preserves_flags));
    // LTR must convert the GDT entry from available (type 0x9) to busy
    // (type 0xB). If the descriptor no longer matches this exact TSS base and
    // limit, fail closed: the task register may already be loaded, so leave
    // the one-way lifecycle in INITIALIZING rather than permitting a retry.
    if !crate::arch::gdt::tss_descriptor_is_busy(tss_ptr as u32, TSS_DESCRIPTOR_LIMIT) {
        return false;
    }
    TSS_STATE.store(TSS_ACTIVE, Ordering::Release);
    true
}

/// Revalidate the published TSS contents and descriptor before relying on TR.
fn runtime_tss_metadata_is_valid() -> bool {
    let state = TSS_STATE.load(Ordering::Acquire);
    let stack_top = unsafe {
        core::ptr::read_volatile(core::ptr::addr_of!(TSS.esp0))
    };
    let stack_bottom = unsafe {
        core::ptr::read_volatile(core::ptr::addr_of!(TSS_STACK_BOTTOM))
    };
    let stack_limit = unsafe {
        core::ptr::read_volatile(core::ptr::addr_of!(TSS_STACK_LIMIT))
    };
    let ss0 = unsafe {
        core::ptr::read_volatile(core::ptr::addr_of!(TSS.ss0))
    };
    let io_map_base = unsafe {
        core::ptr::read_volatile(core::ptr::addr_of!(TSS.io_map_base))
    };
    let descriptor_busy = crate::arch::gdt::tss_descriptor_is_busy(
        core::ptr::addr_of!(TSS) as u32,
        TSS_DESCRIPTOR_LIMIT,
    );
    tss_runtime_metadata_valid(
        state, stack_top, stack_bottom, stack_limit, ss0, io_map_base, descriptor_busy,
    )
}

/// Update ESP0 for the next privilege transition on the bootstrap CPU.
///
/// The candidate must remain within the stack interval registered by init and
/// leave room for the CPU-pushed privilege frame. Before changing it, revalidate
/// the currently published stack, I/O-map denial boundary, and exact busy GDT
/// descriptor. This global TSS is BSP-only; SMP requires one TSS per CPU.
#[must_use = "the privilege-transition stack update must be validated before continuing"]
pub(crate) fn set_kernel_stack(kernel_stack_top: u32) -> bool {
    // ESP0 belongs to the privilege-transition contract; update it only from
    // an IRQ-masked scheduler/boot critical section on this CPU.
    if !local_tss_mutation_allowed() || !runtime_tss_metadata_is_valid() {
        return false;
    }
    let stack_bottom = unsafe {
        core::ptr::read_volatile(core::ptr::addr_of!(TSS_STACK_BOTTOM))
    };
    let stack_limit = unsafe {
        core::ptr::read_volatile(core::ptr::addr_of!(TSS_STACK_LIMIT))
    };
    if !kernel_stack_pointer_valid(kernel_stack_top, stack_bottom, stack_limit) {
        return false;
    }
    unsafe {
        core::ptr::write_volatile(core::ptr::addr_of_mut!(TSS.esp0), kernel_stack_top);
    }
    true
}

/// Exercise runtime rejection of corrupted TSS metadata, restoring every field
/// before returning. This runs only after successful LTR on the BSP.
pub(crate) fn runtime_metadata_corruption_self_test() -> bool {
    // This diagnostic deliberately mutates CPU-visible TSS fields. Refuse to
    // run before touching them unless local maskable interrupts are disabled.
    if !local_tss_mutation_allowed() || !runtime_tss_metadata_is_valid() {
        return false;
    }
    unsafe {
        let esp0 = core::ptr::addr_of_mut!(TSS.esp0);
        let ss0 = core::ptr::addr_of_mut!(TSS.ss0);
        let io_map_base = core::ptr::addr_of_mut!(TSS.io_map_base);
        let stack_bottom = core::ptr::addr_of_mut!(TSS_STACK_BOTTOM);
        let stack_limit = core::ptr::addr_of_mut!(TSS_STACK_LIMIT);
        let saved_esp0 = core::ptr::read_volatile(esp0);
        let saved_ss0 = core::ptr::read_volatile(ss0);
        let saved_io_map_base = core::ptr::read_volatile(io_map_base);
        let saved_stack_bottom = core::ptr::read_volatile(stack_bottom);
        let saved_stack_limit = core::ptr::read_volatile(stack_limit);
        let mut valid = true;

        core::ptr::write_volatile(esp0, saved_stack_limit.saturating_add(16));
        valid &= !runtime_tss_metadata_is_valid();
        core::ptr::write_volatile(esp0, saved_esp0);
        core::ptr::write_volatile(ss0, 0);
        valid &= !runtime_tss_metadata_is_valid();
        core::ptr::write_volatile(ss0, saved_ss0);
        core::ptr::write_volatile(io_map_base, 0);
        valid &= !runtime_tss_metadata_is_valid();
        core::ptr::write_volatile(io_map_base, saved_io_map_base);
        core::ptr::write_volatile(stack_bottom, 0);
        valid &= !runtime_tss_metadata_is_valid();
        core::ptr::write_volatile(stack_bottom, saved_stack_bottom);
        core::ptr::write_volatile(stack_limit, saved_stack_bottom.saturating_add(16));
        valid &= !runtime_tss_metadata_is_valid();
        core::ptr::write_volatile(stack_limit, saved_stack_limit);
        valid && runtime_tss_metadata_is_valid()
    }
}

/// Report whether the processor task register has been initialized by this module.
///
/// This state query is crate-private because TSS lifecycle validation belongs
/// to the kernel architecture layer.
///
/// Acquire ordering pairs with the release publication at the end of `init`,
/// so callers observing `true` also observe the installed TSS contents.
pub(crate) fn is_active() -> bool {
    runtime_tss_metadata_is_valid()
}

/// Return ESP0 only while the complete processor-visible TSS contract is valid.
///
/// Zero is returned for an inactive or corrupted TSS so diagnostics and future
/// callers cannot mistake an unchecked hardware stack pointer for a valid one.
pub(crate) fn kernel_stack() -> u32 {
    if !runtime_tss_metadata_is_valid() {
        return 0;
    }
    unsafe { core::ptr::read_volatile(core::ptr::addr_of!(TSS.esp0)) }
}
