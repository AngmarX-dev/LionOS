//! Single-CPU runtime validation of the scheduler/architecture handoff.
//!
//! This test uses two pool-backed tasks to exercise real round-robin dispatch,
//! cooperative yield/resume, task retirement, and stack reaping. It does not
//! enable timer-driven preemption or change the production boot policy.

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
    let plan_a = match scheduler.plan_next_runnable() {
        Ok(plan) if plan.task() == task_a => plan,
        _ => return false,
    };
    if scheduler.commit_dispatch_plan(plan_a) != Ok(task_a) {
        return false;
    }
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe { context::switch_stack(&mut BOOTSTRAP_ESP, plan_a.saved_esp(), flags); }

    if unsafe { TASK_A_PHASE != 0 || TASK_B_PHASE != 0 } {
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    if scheduler.yield_current_with_stack(unsafe { TASK_A_ESP }) != Ok(task_a) {
        return false;
    }
    let plan_b = match scheduler.plan_next_runnable() {
        Ok(plan) if plan.task() == task_b => plan,
        _ => return false,
    };
    if scheduler.commit_dispatch_plan(plan_b) != Ok(task_b) {
        return false;
    }
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe { context::switch_stack(&mut BOOTSTRAP_ESP, plan_b.saved_esp(), flags); }

    if unsafe { TASK_A_PHASE != 0 || TASK_B_PHASE != 0 } {
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    if scheduler.yield_current_with_stack(unsafe { TASK_B_ESP }) != Ok(task_b) {
        return false;
    }
    let resume_a = match scheduler.plan_next_runnable() {
        Ok(plan) if plan.task() == task_a => plan,
        _ => return false,
    };
    if scheduler.commit_dispatch_plan(resume_a) != Ok(task_a) {
        return false;
    }
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe { context::switch_stack(&mut BOOTSTRAP_ESP, resume_a.saved_esp(), flags); }

    // A resumed from its saved assembly context, advanced its phase, and
    // yielded again. Retire/reap it only after execution is back on bootstrap.
    if unsafe { TASK_A_PHASE != 1 || TASK_B_PHASE != 0 } {
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    if scheduler.exit_current_with_stack(unsafe { TASK_A_ESP }) != Ok(task_a) {
        return false;
    }
    if unsafe { scheduler.reap_exited(task_a) }.is_err() {
        return false;
    }
    let resume_b = match scheduler.plan_next_runnable() {
        Ok(plan) if plan.task() == task_b => plan,
        _ => return false,
    };
    if scheduler.commit_dispatch_plan(resume_b) != Ok(task_b) {
        return false;
    }
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe { context::switch_stack(&mut BOOTSTRAP_ESP, resume_b.saved_esp(), flags); }

    if unsafe { TASK_A_PHASE != 1 || TASK_B_PHASE != 1 } {
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    if scheduler.exit_current_with_stack(unsafe { TASK_B_ESP }) != Ok(task_b) {
        return false;
    }
    if unsafe { scheduler.reap_exited(task_b) }.is_err() {
        return false;
    }

    scheduler.current().is_none()
        && scheduler.state(task_a).is_none()
        && scheduler.state(task_b).is_none()
        && scheduler.invariants_hold()
        && crate::task_stack::in_use_count() == stacks_in_use_before
}

extern "C" fn task_a_entry() -> ! {
    unsafe { run_task(&mut TASK_A_ESP, &mut TASK_A_PHASE) }
}

extern "C" fn task_b_entry() -> ! {
    unsafe { run_task(&mut TASK_B_ESP, &mut TASK_B_PHASE) }
}

unsafe fn run_task(saved_esp: &mut u32, phase: &mut u32) -> ! {
    if !yield_to_bootstrap(saved_esp) {
        halt_forever();
    }
    *phase = 1;
    // The bootstrap stack retires this task after the second handoff.
    if yield_to_bootstrap(saved_esp) {
        halt_forever();
    }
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
