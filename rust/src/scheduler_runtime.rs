//! Single-CPU runtime validation of the scheduler/architecture handoff.
//!
//! This test uses two pool-backed tasks to exercise real round-robin dispatch,
//! cooperative yield/resume, normal task-function return through the architecture
//! exit trampoline, and deferred stack reaping. It does not enable timer-driven
//! preemption or change the production boot policy.

use crate::arch::context;
use crate::scheduler::SchedulerLock;

static SCHEDULER: SchedulerLock = SchedulerLock::new();
static mut BOOTSTRAP_ESP: u32 = 0;
static mut TASK_A_ESP: u32 = 0;
static mut TASK_B_ESP: u32 = 0;
static mut TASK_A_PHASE: u32 = 0;
static mut TASK_B_PHASE: u32 = 0;

#[inline(never)]
pub fn self_test() -> bool {
    unsafe {
        BOOTSTRAP_ESP = 0;
        TASK_A_ESP = 0;
        TASK_B_ESP = 0;
        TASK_A_PHASE = 0;
        TASK_B_PHASE = 0;
    }
    let stacks_in_use_before = crate::task_stack::in_use_count();

    let mut scheduler = SCHEDULER.lock();
    let task_a = match unsafe {
        scheduler.create_task_with_pool_stack(task_a_entry as usize as u32)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    let task_b = match unsafe {
        scheduler.create_task_with_pool_stack(task_b_entry as usize as u32)
    } {
        Ok(id) if id != task_a => id,
        _ => return false,
    };

    // The first dispatch must select A; its first yield makes it Ready,
    // allowing the round-robin cursor to select B on the next dispatch.
    drop(scheduler);
    if !unsafe { dispatch_task(task_a, &mut BOOTSTRAP_ESP) } {
        return false;
    }

    if unsafe { TASK_A_PHASE != 0 || TASK_B_PHASE != 0 } {
        return false;
    }
    {
        let mut scheduler = SCHEDULER.lock();
        if scheduler.yield_current_with_stack(unsafe { TASK_A_ESP }) != Ok(task_a) {
            return false;
        }
    }
    if !unsafe { dispatch_task(task_b, &mut BOOTSTRAP_ESP) } {
        return false;
    }

    if unsafe { TASK_A_PHASE != 0 || TASK_B_PHASE != 0 } {
        return false;
    }
    {
        let mut scheduler = SCHEDULER.lock();
        if scheduler.yield_current_with_stack(unsafe { TASK_B_ESP }) != Ok(task_b) {
            return false;
        }
    }
    if !unsafe { dispatch_task(task_a, &mut BOOTSTRAP_ESP) } {
        return false;
    }

    // A resumed from its saved assembly context and returned normally.
    // The assembly/Rust exit trampoline switched back to bootstrap; reap now.
    if unsafe { TASK_A_PHASE != 1 || TASK_B_PHASE != 0 } {
        return false;
    }
    {
        let mut scheduler = SCHEDULER.lock();
        if scheduler.state(task_a) != Some(crate::scheduler::TaskState::Exited)
            || unsafe { scheduler.reap_exited(task_a) }.is_err()
        {
            return false;
        }
    }
    if !unsafe { dispatch_task(task_b, &mut BOOTSTRAP_ESP) } {
        return false;
    }

    if unsafe { TASK_A_PHASE != 1 || TASK_B_PHASE != 1 } {
        return false;
    }
    {
        let mut scheduler = SCHEDULER.lock();
        if scheduler.state(task_b) != Some(crate::scheduler::TaskState::Exited)
            || unsafe { scheduler.reap_exited(task_b) }.is_err()
        {
            return false;
        }
    }

    let scheduler = SCHEDULER.lock();
    scheduler.current().is_none()
        && scheduler.state(task_a).is_none()
        && scheduler.state(task_b).is_none()
        && scheduler.invariants_hold()
        && crate::task_stack::in_use_count() == stacks_in_use_before
}


/// Commit and perform one checked scheduler-to-architecture handoff.
///
/// Planning and commit happen under the same IRQ-safe lock. The lock is
/// released without restoring IF, so no local IRQ can run between the
/// scheduler state transition and the assembly stack switch.
fn dispatch_task(
    expected: crate::scheduler::TaskId,
    current_saved_esp: &mut u32,
) -> bool {
    let mut scheduler = SCHEDULER.lock();
    if !scheduler.invariants_hold() {
        return false;
    }
    let plan = match scheduler.plan_next_runnable() {
        Ok(plan) if plan.task() == expected => plan,
        _ => return false,
    };
    let next_saved_esp = plan.saved_esp();
    if scheduler.commit_dispatch_plan(plan) != Ok(expected) {
        return false;
    }
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe { context::switch_stack(current_saved_esp, next_saved_esp, flags); }
    true
}

extern "C" fn task_a_entry() {
    unsafe { run_task(&mut TASK_A_ESP, &mut TASK_A_PHASE) }
}

extern "C" fn task_b_entry() {
    unsafe { run_task(&mut TASK_B_ESP, &mut TASK_B_PHASE) }
}

unsafe fn run_task(saved_esp: &mut u32, phase: &mut u32) {
    if !yield_to_bootstrap(saved_esp) {
        halt_forever();
    }
    *phase = 1;
    // Returning normally enters the assembly task-return trampoline, which
    // retires this task and switches to the bootstrap/reaper stack.
}

/// Non-returning Rust half of the architecture task-return trampoline.
///
/// The current task is marked Exited while its stack remains allocated. The
/// switch saves its final ESP into the stable scheduler slot, then returns to
/// the bootstrap stack; only that caller may reap and release the stack.
#[no_mangle]
pub extern "C" fn lionos_task_returned() -> ! {
    let mut scheduler = SCHEDULER.lock();
    let saved_esp = match scheduler.current_saved_esp_ptr() {
        Some(pointer) => pointer,
        None => halt_forever(),
    };
    if !scheduler.exit_current() {
        halt_forever();
    }
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe {
        context::switch_stack(&mut *saved_esp, BOOTSTRAP_ESP, flags);
    }
    // A retired task must never resume through its return trampoline.
    halt_forever()
}

fn yield_to_bootstrap(saved_esp: &mut u32) -> bool {
    let scheduler = SCHEDULER.lock();
    if scheduler.current().is_none() {
        return false;
    }
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe { context::switch_stack(saved_esp, BOOTSTRAP_ESP, flags); }
    true
}

fn halt_forever() -> ! {
    loop {
        unsafe {
            core::arch::asm!("cli", "hlt", options(nomem, nostack));
        }
    }
}
