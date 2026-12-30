//! i686 cooperative context-switch ABI and first-run stack construction.
//!
//! The switch primitive receives an explicit EFLAGS snapshot, saves it with
//! EDI, ESI, EBX and EBP, then restores them before returning through the saved
//! return address. Callers capture flags before entering scheduler critical
//! sections so the saved task IF state is not accidentally replaced by the
//! critical section's disabled-IRQ state. For a new task EBX carries its entry
//! address and the return address points at the assembly trampoline. The
//! trampoline calls the task entry and routes a normal return to the
//! non-returning Rust scheduler exit handler.

use core::mem::size_of;
use core::sync::atomic::{AtomicBool, Ordering};

/// True while a Rust IRQ or exception handler is executing on an interrupt stack.
static INTERRUPT_HANDLER_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Runtime exclusion token for Rust interrupt/exception handlers.
pub(crate) struct InterruptHandlerGuard;

impl InterruptHandlerGuard {
    /// Enter an interrupt handler once; nested entry fails closed.
    pub(crate) fn try_enter() -> Option<Self> {
        INTERRUPT_HANDLER_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }

    /// Whether a Rust interrupt/exception handler currently owns execution.
    #[inline]
    pub(crate) fn is_active() -> bool {
        INTERRUPT_HANDLER_ACTIVE.load(Ordering::Acquire)
    }
}

impl Drop for InterruptHandlerGuard {
    fn drop(&mut self) {
        INTERRUPT_HANDLER_ACTIVE.store(false, Ordering::Release);
    }
}

/// Exercise exclusive entry, nested-entry rejection and guard release.
fn interrupt_handler_guard_self_test() -> bool {
    if InterruptHandlerGuard::is_active() {
        return false;
    }
    let guard = match InterruptHandlerGuard::try_enter() {
        Some(guard) => guard,
        None => return false,
    };
    let exclusive = InterruptHandlerGuard::is_active()
        && InterruptHandlerGuard::try_enter().is_none()
        && InterruptHandlerGuard::is_active();
    drop(guard);
    exclusive && !InterruptHandlerGuard::is_active()
}

/// Stack image consumed by `lionos_context_switch` when a task is first run.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct InitialStackFrame {
    pub(crate) edi: u32,
    pub(crate) esi: u32,
    pub(crate) ebx: u32,
    pub(crate) ebp: u32,
    /// EFLAGS restored for this task; new tasks start with interrupts disabled.
    pub(crate) eflags: u32,
    pub(crate) return_address: u32,
}

// The NASM context-switch routine consumes six consecutive 32-bit words.
// Pin every field offset so Rust layout changes cannot silently break that ABI.
const _: [(); 24] = [(); size_of::<InitialStackFrame>()];
const _: [(); 4] = [(); core::mem::align_of::<InitialStackFrame>()];
const _: [(); 0] = [(); core::mem::offset_of!(InitialStackFrame, edi)];
const _: [(); 4] = [(); core::mem::offset_of!(InitialStackFrame, esi)];
const _: [(); 8] = [(); core::mem::offset_of!(InitialStackFrame, ebx)];
const _: [(); 12] = [(); core::mem::offset_of!(InitialStackFrame, ebp)];
const _: [(); 16] = [(); core::mem::offset_of!(InitialStackFrame, eflags)];
const _: [(); 20] = [(); core::mem::offset_of!(InitialStackFrame, return_address)];

/// EFLAGS bits forbidden at cooperative Rust ABI switch points.
///
/// Unlike an interrupt return image, a cooperative context resumes at a
/// compiler-generated call boundary and must not carry single-step, direction,
/// resume, alignment-check, or virtual-interrupt state into Rust code.
pub(crate) const COOPERATIVE_EFLAGS_FORBIDDEN: u32 =
    crate::arch::idt::EFLAGS_FORBIDDEN_KERNEL_RETURN
        | (1 << 8)  // TF
        | (1 << 10) // DF
        | (1 << 16) // RF
        | (1 << 18) // AC
        | (1 << 19) // VIF
        | (1 << 20); // VIP

// Independent architectural reference for the cooperative ABI. Keep this
// separate from both the production mask and the test's expected-value path:
// otherwise a shared mask regression could make the exhaustive test pass.
const COOPERATIVE_EFLAGS_FORBIDDEN_ORACLE: u32 = 0xFFDF_F528;

pub(crate) const fn cooperative_eflags_valid(eflags: u32) -> bool {
    eflags & 0x2 != 0 && eflags & COOPERATIVE_EFLAGS_FORBIDDEN == 0
}

const _: [(); 1] = [(); (COOPERATIVE_EFLAGS_FORBIDDEN == COOPERATIVE_EFLAGS_FORBIDDEN_ORACLE) as usize];

/// Validate both halves of a cooperative switch's interrupt-state contract.
///
/// The saved image may retain IF=1 so the task resumes with its original
/// interrupt policy, but the live CPU must have IF=0 until the assembly switch
/// has completed and the destination EFLAGS image is restored.
pub(crate) const fn cooperative_switch_state_valid(
    saved_eflags: u32,
    live_eflags: u32,
) -> bool {
    cooperative_eflags_valid(saved_eflags) && live_eflags & (1 << 9) == 0
}

/// Validate the complete preflight required before touching the task-stack pool.
///
/// The interrupt-handler and live IF checks happen before the pool lock is
/// acquired, so an invalid caller cannot enter the ownership-validation path.
pub(crate) const fn task_stack_handoff_preflight_valid(
    saved_eflags: u32,
    live_eflags: u32,
    interrupt_handler_active: bool,
) -> bool {
    !interrupt_handler_active && cooperative_switch_state_valid(saved_eflags, live_eflags)
}

// Compile-time fixtures distinguish the saved task policy from the live
// critical-section state at the exact architecture handoff boundary.
const _: [(); 1] = [(); cooperative_switch_state_valid(0x202, 0x2) as usize];
const _: [(); 1] = [(); cooperative_switch_state_valid(0x2, 0x2) as usize];
const _: [(); 0] = [(); cooperative_switch_state_valid(0x202, 0x202) as usize];
const _: [(); 0] = [(); cooperative_switch_state_valid(0x402, 0x2) as usize];
const _: [(); 1] = [(); task_stack_handoff_preflight_valid(0x202, 0x2, false) as usize];
const _: [(); 0] = [(); task_stack_handoff_preflight_valid(0x202, 0x202, false) as usize];
const _: [(); 0] = [(); task_stack_handoff_preflight_valid(0x202, 0x2, true) as usize];

fn saved_frame_contents_valid(frame: &InitialStackFrame) -> bool {
    frame.return_address != 0 && cooperative_eflags_valid(frame.eflags)
}

/// The idle trampoline has a stricter first-run contract than an ordinary
/// task: it must start at the linked STI/HLT loop with maskable interrupts on
/// and no inherited register state from the context that prepared the stack.
fn idle_frame_contents_valid(frame: &InitialStackFrame) -> bool {
    frame.edi == 0
        && frame.esi == 0
        && frame.ebx == 0
        && frame.ebp == 0
        && frame.eflags == 0x202
        && frame.return_address == idle_entry_trampoline()
}

/// Validate the actual dormant idle frame before it is dispatched.
///
/// # Safety
/// The complete stack interval must be mapped readable kernel memory owned
/// exclusively by the idle context. Numeric containment is checked first.
pub(crate) unsafe fn idle_frame_pointer_valid(
    saved_esp: u32,
    stack_bottom: u32,
    stack_top: u32,
) -> bool {
    if !unsafe { saved_frame_pointer_valid(saved_esp, stack_bottom, stack_top) } {
        return false;
    }
    let frame = unsafe { (saved_esp as *const InitialStackFrame).read_volatile() };
    idle_frame_contents_valid(&frame)
}

fn idle_frame_validation_self_test() -> bool {
    let mut frame = InitialStackFrame {
        edi: 0,
        esi: 0,
        ebx: 0,
        ebp: 0,
        eflags: 0x202,
        return_address: idle_entry_trampoline(),
    };
    if !idle_frame_contents_valid(&frame) {
        return false;
    }
    frame.edi = 1;
    let rejects_register_garbage = !idle_frame_contents_valid(&frame);
    frame.edi = 0;
    frame.eflags = 0x2;
    let rejects_interrupts_disabled = !idle_frame_contents_valid(&frame);
    frame.eflags = 0x202;
    frame.return_address = task_entry_trampoline();
    let rejects_wrong_entry = !idle_frame_contents_valid(&frame);
    frame.return_address = idle_entry_trampoline();
    frame.ebp = 1;
    let rejects_frame_pointer_garbage = !idle_frame_contents_valid(&frame);
    rejects_register_garbage
        && rejects_interrupts_disabled
        && rejects_wrong_entry
        && rejects_frame_pointer_garbage
        && idle_frame_contents_valid(&InitialStackFrame {
            edi: 0,
            esi: 0,
            ebx: 0,
            ebp: 0,
            eflags: 0x202,
            return_address: idle_entry_trampoline(),
        })
}

fn saved_frame_address_in_stack(saved_esp: u32, stack_bottom: u32, stack_top: u32) -> bool {
    if saved_esp == 0 || saved_esp & 0x3 != 0
        || stack_bottom == 0 || stack_bottom >= stack_top
    {
        return false;
    }
    let Some(frame_end) = saved_esp.checked_add(size_of::<InitialStackFrame>() as u32) else {
        return false;
    };
    saved_esp >= stack_bottom && frame_end <= stack_top
}

/// Validate a previously saved cooperative context frame in its owning stack.
///
/// Unlike idle_frame_pointer_valid, this accepts both a dormant first-run
/// idle frame and a live continuation frame saved by lionos_context_switch.
/// The stack bounds must describe mapped, readable kernel memory owned by the
/// destination context; containment is checked before dereferencing the frame.
pub(crate) unsafe fn saved_context_frame_pointer_valid(
    saved_esp: u32,
    stack_bottom: u32,
    stack_top: u32,
) -> bool {
    unsafe { saved_frame_pointer_valid(saved_esp, stack_bottom, stack_top) }
}

/// Validate a saved frame immediately before the assembly stack switch.
///
/// # Safety
/// The complete destination interval must be mapped readable kernel memory
/// owned by the destination context. Numeric containment is checked before
/// the frame is read.
unsafe fn saved_frame_pointer_valid(
    saved_esp: u32,
    stack_bottom: u32,
    stack_top: u32,
) -> bool {
    if !saved_frame_address_in_stack(saved_esp, stack_bottom, stack_top) {
        return false;
    }
    // SAFETY: the caller guarantees that the destination stack interval is
    // mapped and readable; numeric containment was checked immediately above.
    let frame = unsafe { (saved_esp as *const InitialStackFrame).read() };
    saved_frame_contents_valid(&frame)
}

/// Exercise the memory-backed switch-frame contract with a local stack image.
pub(crate) fn saved_frame_validation_self_test() -> bool {
    let mut frame = InitialStackFrame {
        edi: 0, esi: 0, ebx: 0, ebp: 0, eflags: 0x202, return_address: 0x1000,
    };
    let frame_address = &frame as *const InitialStackFrame as usize;
    let Some(frame_top) = frame_address.checked_add(size_of::<InitialStackFrame>()) else {
        return false;
    };
    if frame_address == 0 || frame_top > u32::MAX as usize
        || !unsafe {
            saved_frame_pointer_valid(
                frame_address as u32,
                frame_address as u32,
                frame_top as u32,
            )
        }
    {
        return false;
    }

    // These malformed addresses must be rejected before the helper attempts
    // to read a frame. The final case is aligned but its 24-byte extent wraps
    // the 32-bit address space, so alignment-only validation is insufficient.
    let malformed_pointer_shapes_rejected = unsafe {
        !saved_frame_pointer_valid(0, frame_address as u32, frame_top as u32)
            && !saved_frame_pointer_valid(
                (frame_address as u32).wrapping_add(1),
                frame_address as u32,
                frame_top as u32,
            )
            && !saved_frame_pointer_valid(
                u32::MAX - 7,
                u32::MAX - 31,
                u32::MAX,
            )
            && !saved_frame_pointer_valid(
                frame_address as u32,
                frame_address as u32 + 4,
                frame_top as u32,
            )
    };
    if !malformed_pointer_shapes_rejected {
        return false;
    }

    frame.return_address = 0;
    if saved_frame_contents_valid(&frame)
        || unsafe { saved_frame_pointer_valid(frame_address as u32, frame_address as u32, frame_top as u32) }
    {
        return false;
    }
    frame.return_address = 0x1000;
    if COOPERATIVE_EFLAGS_FORBIDDEN != COOPERATIVE_EFLAGS_FORBIDDEN_ORACLE {
        return false;
    }
    let mut bit = 0;
    let mut every_eflags_bit_classified = true;
    while bit < 32 {
        let flag = 1u32 << bit;
        frame.eflags = 0x2 | flag;
        let expected_valid = COOPERATIVE_EFLAGS_FORBIDDEN_ORACLE & flag == 0;
        if cooperative_eflags_valid(frame.eflags) != expected_valid
            || saved_frame_contents_valid(&frame) != expected_valid
        {
            every_eflags_bit_classified = false;
            break;
        }
        bit += 1;
    }
    frame.eflags = 0;
    let rejects_missing_reserved_bit = !cooperative_eflags_valid(frame.eflags)
        && !saved_frame_contents_valid(&frame);
    frame.eflags = 0x202;
    let restored_frame_valid = unsafe { saved_frame_pointer_valid(frame_address as u32, frame_address as u32, frame_top as u32) };
    restored_frame_valid
        && malformed_pointer_shapes_rejected
        && every_eflags_bit_classified
        && rejects_missing_reserved_bit
        && cooperative_eflags_valid(0x2)
        && cooperative_eflags_valid(0x202)
        && !cooperative_eflags_valid(0x402)
        && cooperative_switch_state_valid(0x202, 0x2)
        && cooperative_switch_state_valid(0x2, 0x2)
        && !cooperative_switch_state_valid(0x202, 0x202)
        && !cooperative_switch_state_valid(0x402, 0x2)
        && task_stack_handoff_preflight_valid(0x202, 0x2, false)
        && !task_stack_handoff_preflight_valid(0x202, 0x202, false)
        && !task_stack_handoff_preflight_valid(0x202, 0x2, true)
}

/// Byte size of the saved i686 context frame used by the switch assembly.
pub(crate) const fn size_of_initial_frame() -> u32 {
    size_of::<InitialStackFrame>() as u32
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StackError {
    NullEntry,
    NullTrampoline,
    InvalidBounds,
    MisalignedBounds,
    TooSmall,
}

/// Calculate the saved ESP for a six-word initial context frame.
///
/// The stack top must be 16-byte aligned, and the complete frame must fit
/// inside the caller-owned stack interval.
pub(crate) const fn initial_frame_address(
    stack_bottom: u32,
    stack_top: u32,
) -> Result<u32, StackError> {
    // A null stack base is never a valid kernel stack, even when the
    // caller supplies an otherwise ordered and aligned interval.
    if stack_bottom == 0 || stack_bottom >= stack_top {
        return Err(StackError::InvalidBounds);
    }
    if (stack_bottom | stack_top) & 0xF != 0 {
        return Err(StackError::MisalignedBounds);
    }
    let frame_size = size_of::<InitialStackFrame>() as u32;
    if stack_top - stack_bottom < frame_size {
        return Err(StackError::TooSmall);
    }
    Ok(stack_top - frame_size)
}

// Compile-time boundary checks keep first-run stack-frame arithmetic tied to
// the six-word assembly ABI, including every rejected range shape.
const _: [(); 1] = [(); match initial_frame_address(0x1000, 0x2000) {
    Ok(address) => (address == 0x1FE8) as usize,
    Err(_) => 0,
}];
const _: [(); 0] = [(); match initial_frame_address(0, 0x2000) {
    Ok(_) => 1,
    Err(StackError::InvalidBounds) => 0,
    Err(_) => 1,
}];
const _: [(); 0] = [(); match initial_frame_address(0x1000, 0x1000) {
    Ok(_) => 1,
    Err(StackError::InvalidBounds) => 0,
    Err(_) => 1,
}];
const _: [(); 0] = [(); match initial_frame_address(0x1001, 0x2000) {
    Ok(_) => 1,
    Err(StackError::MisalignedBounds) => 0,
    Err(_) => 1,
}];
const _: [(); 0] = [(); match initial_frame_address(0x1000, 0x1010) {
    Ok(_) => 1,
    Err(StackError::TooSmall) => 0,
    Err(_) => 1,
}];
const _: [(); 1] = [(); match initial_frame_address(0x1000, 0x1020) {
    Ok(address) => (address == 0x1008) as usize,
    Err(_) => 0,
}];
const _: [(); 1] = [(); match initial_frame_address(0xFFFF_FFD0, 0xFFFF_FFF0) {
    Ok(address) => (address == 0xFFFF_FFD8) as usize,
    Err(_) => 0,
}];

/// Construct a first-run stack frame for a task.
///
/// EBX transports `entry` to `lionos_task_entry_trampoline`; the frame's
/// return address is the trampoline. This function only writes the supplied
/// stack range and does not allocate or change scheduler state.
///
/// # Safety
/// The complete interval `[stack_bottom, stack_top)` must be mapped,
/// writable kernel memory exclusively owned by the new task. Both entry
/// addresses must be valid executable kernel addresses. The entry uses the
/// `extern "C" fn()` ABI and may return; the trampoline handles normal return.
pub(crate) unsafe fn prepare_initial_stack(
    stack_bottom: u32,
    stack_top: u32,
    entry: u32,
    trampoline: u32,
) -> Result<u32, StackError> {
    if entry == 0 {
        return Err(StackError::NullEntry);
    }
    if trampoline == 0 {
        return Err(StackError::NullTrampoline);
    }
    let frame_address = initial_frame_address(stack_bottom, stack_top)?;
    let frame = InitialStackFrame {
        edi: 0,
        esi: 0,
        ebx: entry,
        ebp: 0,
        eflags: 0x2,
        return_address: trampoline,
    };
    (frame_address as *mut InitialStackFrame).write(frame);
    Ok(frame_address)
}

extern "C" {
    static lionos_idle_entry_trampoline: u8;
    fn lionos_context_switch(
        current_saved_esp: *mut u32,
        next_saved_esp: u32,
        current_eflags: u32,
    );
    static lionos_task_entry_trampoline: u8;
}

/// Capture the current EFLAGS before entering a scheduler critical section.
///
/// The snapshot can later be supplied to `switch_stack`, allowing the saved
/// task context to retain its original IF bit even if the scheduler temporarily
/// disables local interrupts while updating shared state.
#[inline]
pub(crate) fn capture_eflags() -> u32 {
    let flags: u32;
    unsafe {
        core::arch::asm!("pushfd", "pop {0:e}", out(reg) flags, options(preserves_flags));
    }
    flags
}

/// Construct the first-run stack frame for the dedicated idle loop.
///
/// The idle loop executes STI followed by HLT, so the restored EFLAGS image
/// enables maskable interrupts. Its stack is supplied and owned by the caller.
///
/// # Safety
/// The complete interval must be mapped, writable kernel memory exclusively
/// owned by the idle context. The linked idle trampoline must be executable.
pub(crate) unsafe fn prepare_idle_stack(
    stack_bottom: u32,
    stack_top: u32,
) -> Result<u32, StackError> {
    let trampoline = core::ptr::addr_of!(lionos_idle_entry_trampoline) as u32;
    if trampoline == 0 {
        return Err(StackError::NullTrampoline);
    }
    let frame_address = initial_frame_address(stack_bottom, stack_top)?;
    let frame = InitialStackFrame {
        edi: 0,
        esi: 0,
        ebx: 0,
        ebp: 0,
        eflags: 0x202,
        return_address: trampoline,
    };
    (frame_address as *mut InitialStackFrame).write(frame);
    Ok(frame_address)
}

/// Verify that first-run task construction writes the exact six-word switch ABI
/// and rejects malformed inputs without touching the supplied stack.
fn initial_stack_construction_self_test() -> bool {
    #[repr(align(16))]
    struct TestStack([u8; 128]);

    let mut stack = TestStack([0xA5; 128]);
    let bottom = stack.0.as_mut_ptr() as usize;
    let Some(top) = bottom.checked_add(stack.0.len()) else {
        return false;
    };
    if bottom == 0 || top > u32::MAX as usize
        || bottom & 0xF != 0 || top & 0xF != 0
    {
        return false;
    }

    let entry = 0x1234_5678;
    let trampoline = task_entry_trampoline();
    let saved_esp = match unsafe {
        prepare_initial_stack(bottom as u32, top as u32, entry, trampoline)
    } {
        Ok(address) => address,
        Err(_) => return false,
    };
    let expected_esp = top as u32 - size_of::<InitialStackFrame>() as u32;
    if saved_esp != expected_esp {
        return false;
    }
    let frame = unsafe { (saved_esp as *const InitialStackFrame).read() };
    let constructed_frame_valid = frame.edi == 0
        && frame.esi == 0
        && frame.ebx == entry
        && frame.ebp == 0
        && frame.eflags == 0x2
        && frame.return_address == trampoline
        // SAFETY: saved_esp was returned by prepare_initial_stack for this
        // live, aligned local fixture, and bottom..top is its mapped stack.
        && unsafe { saved_frame_pointer_valid(saved_esp, bottom as u32, top as u32) };

    let mut untouched = TestStack([0x5A; 128]);
    let before = untouched.0;
    let invalid_bottom = untouched.0.as_mut_ptr() as usize;
    let Some(invalid_top) = invalid_bottom.checked_add(untouched.0.len()) else {
        return false;
    };
    let valid_bottom = invalid_bottom as u32;
    let valid_top = invalid_top as u32;
    let rejects_null_entry = unsafe {
        prepare_initial_stack(valid_bottom, valid_top, 0, trampoline)
            == Err(StackError::NullEntry)
    };
    let rejects_null_trampoline = unsafe {
        prepare_initial_stack(valid_bottom, valid_top, entry, 0)
            == Err(StackError::NullTrampoline)
    };
    let rejects_invalid_bounds = unsafe {
        prepare_initial_stack(0, valid_top, entry, trampoline)
            == Err(StackError::InvalidBounds)
    };
    let rejects_misaligned_bounds = unsafe {
        prepare_initial_stack(valid_bottom.wrapping_add(1), valid_top, entry, trampoline)
            == Err(StackError::MisalignedBounds)
    };
    let rejects_short_stack = unsafe {
        prepare_initial_stack(valid_bottom, valid_bottom + 16, entry, trampoline)
            == Err(StackError::TooSmall)
    };

    constructed_frame_valid
        && rejects_null_entry
        && rejects_null_trampoline
        && rejects_invalid_bounds
        && rejects_misaligned_bounds
        && rejects_short_stack
        && untouched.0 == before
}

/// Address of the assembly idle-loop trampoline.
pub(crate) fn idle_entry_trampoline() -> u32 {
    core::ptr::addr_of!(lionos_idle_entry_trampoline) as u32
}

/// Address of the assembly first-run trampoline.
pub(crate) fn task_entry_trampoline() -> u32 {
    core::ptr::addr_of!(lionos_task_entry_trampoline) as u32
}

/// Switch from the current kernel stack to a previously prepared stack.
///
/// # Safety
/// The destination stack interval must be mapped, readable, writable kernel
/// memory exclusively owned by the destination context. The complete
/// `InitialStackFrame` at `next_saved_esp` must fit inside the supplied bounds.
/// The current stack slot must remain alive and writable.
/// `current_eflags` must be a snapshot captured while executing this task,
/// before entering any scheduler critical section that may disable IRQs.
/// The caller must release all scheduler locks before switching stacks; a
/// restored task may re-enable interrupts immediately through POPFD.
/// The caller must enforce scheduler state and interrupt/locking invariants.
pub(crate) unsafe fn switch_stack(
    current_saved_esp: &mut u32,
    next_saved_esp: u32,
    next_stack_bottom: u32,
    next_stack_top: u32,
    current_eflags: u32,
) {
    // A cooperative stack handoff is never legal while Rust is executing an
    // IRQ/exception handler. Keep this runtime gate even though current IRQ
    // dispatch only publishes deferred work and returns through IRETD.
    let live_eflags = capture_eflags();
    if !task_stack_handoff_preflight_valid(
        current_eflags,
        live_eflags,
        InterruptHandlerGuard::is_active(),
    ) || !unsafe { saved_frame_pointer_valid(next_saved_esp, next_stack_bottom, next_stack_top) }
    {
        crate::halt_forever();
    }
    lionos_context_switch(current_saved_esp as *mut u32, next_saved_esp, current_eflags);
}

/// Switch to a pool-backed task only while its exact generation and bounds
/// still identify a live allocation.
///
/// This check runs after releasing the scheduler lock, preserving the
/// established scheduler -> pool lock order. The live IF and interrupt-handler
/// preflight is checked before acquiring the stack-pool lock, and is checked
/// again by `switch_stack` immediately before the assembly transition.
///
/// # Safety
/// All requirements of `switch_stack` apply. Local maskable interrupts must
/// already be disabled, no Rust interrupt handler may be active, the handle
/// must belong to the destination task, and that task must already be Running.
pub(crate) unsafe fn switch_task_stack(
    current_saved_esp: &mut u32,
    next_saved_esp: u32,
    next_stack_bottom: u32,
    next_stack_top: u32,
    next_stack_handle: crate::task_stack::StackHandle,
    current_eflags: u32,
) {
    let live_eflags = capture_eflags();
    if !task_stack_handoff_preflight_valid(
        current_eflags,
        live_eflags,
        InterruptHandlerGuard::is_active(),
    ) {
        crate::halt_forever();
    }
    if !crate::task_stack::owns_task_stack(next_stack_handle, next_stack_bottom, next_stack_top) {
        crate::halt_forever();
    }
    unsafe {
        switch_stack(current_saved_esp, next_saved_esp, next_stack_bottom, next_stack_top, current_eflags);
    }
}

/// Force the linker to resolve the assembly entry without executing it.
pub(crate) fn abi_is_linked() -> bool {
    lionos_context_switch as usize != 0
        && saved_frame_validation_self_test()
        && initial_stack_construction_self_test()
        && idle_frame_validation_self_test()
        && interrupt_handler_guard_self_test()
}
