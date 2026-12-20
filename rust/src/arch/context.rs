//! i686 cooperative context-switch ABI and first-run stack construction.
//!
//! The switch primitive saves EFLAGS, EDI, ESI, EBX and EBP, then restores
//! them before returning through the saved return address. For a new task EBX carries its entry address and the
//! return address points at the assembly trampoline. The trampoline calls the
//! task entry and halts if it returns; scheduler exit integration is not yet
//! implemented.

use core::mem::size_of;

/// Stack image consumed by `lionos_context_switch` when a task is first run.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct InitialStackFrame {
    pub edi: u32,
    pub esi: u32,
    pub ebx: u32,
    pub ebp: u32,
    /// EFLAGS restored for this task; new tasks start with interrupts disabled.
    pub eflags: u32,
    pub return_address: u32,
}

const _: [(); 24] = [(); size_of::<InitialStackFrame>()];

/// Byte size of the saved i686 context frame used by the switch assembly.
pub const fn size_of_initial_frame() -> u32 {
    size_of::<InitialStackFrame>() as u32
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StackError {
    NullEntry,
    NullTrampoline,
    InvalidBounds,
    MisalignedBounds,
    TooSmall,
}

/// Calculate the saved ESP for a five-word initial context frame.
///
/// The stack top must be 16-byte aligned, and the complete frame must fit
/// inside the caller-owned stack interval.
pub fn initial_frame_address(
    stack_bottom: u32,
    stack_top: u32,
) -> Result<u32, StackError> {
    if stack_bottom >= stack_top {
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

/// Construct a first-run stack frame for a task.
///
/// EBX transports `entry` to `lionos_task_entry_trampoline`; the frame's
/// return address is the trampoline. This function only writes the supplied
/// stack range and does not allocate or change scheduler state.
///
/// # Safety
/// The complete interval `[stack_bottom, stack_top)` must be mapped,
/// writable kernel memory exclusively owned by the new task. Both entry
/// addresses must be valid executable kernel addresses with the expected
/// `extern "C" fn() -> !` task-entry contract.
pub unsafe fn prepare_initial_stack(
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
    fn lionos_context_switch(current_saved_esp: *mut u32, next_saved_esp: u32);
    static lionos_task_entry_trampoline: u8;
}

/// Address of the assembly first-run trampoline.
pub fn task_entry_trampoline() -> u32 {
    core::ptr::addr_of!(lionos_task_entry_trampoline) as u32
}

/// Switch from the current kernel stack to a previously prepared stack.
///
/// # Safety
/// Both stack pointers must refer to valid, writable kernel stack memory.
/// `next_saved_esp` must point to a complete six-word frame matching
/// `InitialStackFrame`. The current stack slot must remain alive and writable.
/// The caller must enforce scheduler state and interrupt/locking invariants.
pub unsafe fn switch_stack(current_saved_esp: &mut u32, next_saved_esp: u32) {
    lionos_context_switch(current_saved_esp as *mut u32, next_saved_esp);
}

/// Force the linker to resolve the assembly entry without executing it.
pub fn abi_is_linked() -> bool {
    lionos_context_switch as usize != 0
}
