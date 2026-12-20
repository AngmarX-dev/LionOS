//! i686 cooperative context-switch ABI.
//!
//! The assembly primitive saves the C-ABI callee-saved registers in this
//! order: EDI, ESI, EBX, EBP, followed by the return address. A saved ESP
//! points at EDI. A newly-created task must use the same five-word frame.
//! EFLAGS and interrupt policy are deliberately managed by the caller;
//! this primitive does not enable interrupts or perform scheduler locking.

use core::mem::size_of;

/// Stack image consumed by `lionos_context_switch` when a task is first run.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct InitialStackFrame {
    pub edi: u32,
    pub esi: u32,
    pub ebx: u32,
    pub ebp: u32,
    pub return_address: u32,
}

const _: [(); 20] = [(); size_of::<InitialStackFrame>()];

extern "C" {
    fn lionos_context_switch(current_saved_esp: *mut u32, next_saved_esp: u32);
}

/// Switch from the current kernel stack to a previously prepared stack.
///
/// # Safety
/// Both stack pointers must refer to valid, writable kernel stack memory.
/// `next_saved_esp` must point to a complete five-word frame matching
/// `InitialStackFrame`. The current stack slot must remain alive and writable.
/// The caller must enforce scheduler state and interrupt/locking invariants.
pub unsafe fn switch_stack(current_saved_esp: &mut u32, next_saved_esp: u32) {
    lionos_context_switch(current_saved_esp as *mut u32, next_saved_esp);
}

/// Force the linker to resolve the assembly entry without executing it.
pub fn abi_is_linked() -> bool {
    lionos_context_switch as usize != 0
}
