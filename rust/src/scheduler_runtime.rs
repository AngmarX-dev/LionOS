//! Single-CPU runtime validation of the scheduler/architecture handoff.
//!
//! This test deliberately uses a private scheduler instance and one pool-backed
//! task. It validates dispatch, cooperative yield/resume, exit, and reaping
//! without enabling timer-driven preemption or changing the production boot
//! scheduling policy.

use crate::arch::context;
use crate::scheduler::{SchedulerLock, TaskId};

static SCHEDULER: SchedulerLock = SchedulerLock::new();
static mut BOOTSTRAP_ESP: u32 = 0;
static mut TASK_ESP: u32 = 0;
static mut TASK_PHASE: u32 = 0;

#[inline(never)]
pub fn self_test() -> bool {
    unsafe {
        BOOTSTRAP_ESP = 0;
        TASK_ESP = 0;
        TASK_PHASE = 0;
    }

    let mut scheduler = SCHEDULER.lock();
    let task_id = match unsafe {
        scheduler.create_task_with_pool_stack(runtime_task_entry as usize as u32)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    let plan = match scheduler.plan_next_runnable() {
        Ok(plan) => plan,
        Err(_) => return false,
    };
    if scheduler.commit_dispatch_plan(plan) != Ok(task_id) {
        return false;
    }
    let dispatch_flags = unsafe { scheduler.unlock_keep_irqs_disabled() };

    unsafe {
        context::switch_stack(
            &mut BOOTSTRAP_ESP,
            plan.saved_esp(),
            dispatch_flags,
        );
    }

    // The task has yielded to this bootstrap stack. Save its actual assembly
    // context into scheduler metadata, then plan and commit its resumption.
    let task_esp = unsafe { TASK_ESP };
    let mut scheduler = SCHEDULER.lock();
    if scheduler.yield_current_with_stack(task_esp) != Ok(task_id) {
        return false;
    }
    let resume_plan = match scheduler.plan_next_runnable() {
        Ok(plan) => plan,
        Err(_) => return false,
    };
    if scheduler.commit_dispatch_plan(resume_plan) != Ok(task_id) {
        return false;
    }
    let resume_flags = unsafe { scheduler.unlock_keep_irqs_disabled() };

    unsafe {
        context::switch_stack(
            &mut BOOTSTRAP_ESP,
            resume_plan.saved_esp(),
            resume_flags,
        );
    }

    // The resumed task yielded a second time after marking its completion
    // phase. It is now safe to retire and release its stack from this
    // distinct bootstrap stack.
    if unsafe { TASK_PHASE } != 1 {
        return false;
    }
    let task_esp = unsafe { TASK_ESP };
    let mut scheduler = SCHEDULER.lock();
    if scheduler.exit_current_with_stack(task_esp) != Ok(task_id) {
        return false;
    }
    if unsafe { scheduler.reap_exited(task_id) }.is_err() {
        return false;
    }
    scheduler.current().is_none()
        && scheduler.state(task_id).is_none()
        && scheduler.invariants_hold()
}

extern "C" fn runtime_task_entry() -> ! {
    if !yield_to_bootstrap() {
        halt_forever();
    }
    unsafe { TASK_PHASE = 1; }
    // This second handoff intentionally never resumes: the bootstrap stack
    // retires the task and releases its stack only after the switch completes.
    if yield_to_bootstrap() {
        halt_forever();
    }
    halt_forever()
}

fn yield_to_bootstrap() -> bool {
    let scheduler = SCHEDULER.lock();
    if scheduler.current().is_none() {
        return false;
    }
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe {
        context::switch_stack(
            &mut TASK_ESP,
            BOOTSTRAP_ESP,
            flags,
        );
    }
    true
}

fn halt_forever() -> ! {
    loop {
        unsafe {
            core::arch::asm!("cli", "hlt", options(nomem, nostack));
        }
    }
}
