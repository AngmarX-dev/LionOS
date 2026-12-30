//! Single-CPU runtime validation of scheduler/architecture handoffs.
//!
//! The self-test exercises pool-backed task dispatch, cooperative yield/resume,
//! idle-to-task handoff, normal task return through the architecture exit
//! trampoline, and deferred stack reaping. It does not enable timer-driven
//! preemption or change the production boot policy.

use crate::arch::context;
use crate::scheduler::SchedulerLock;

static SCHEDULER: SchedulerLock = SchedulerLock::new();

fn bootstrap_stack_bounds_or_halt() -> (u32, u32) {
    crate::arch::idt::bootstrap_stack_bounds().unwrap_or_else(|| halt_forever())
}

unsafe fn switch_to_bootstrap(saved_esp: &mut u32, flags: u32) {
    let (bottom, top) = bootstrap_stack_bounds_or_halt();
    context::switch_stack(saved_esp, BOOTSTRAP_ESP, bottom, top, flags);
}

/// Return to the bootstrap test harness while leaving scheduler state Running.
///
/// The bootstrap-side harness consumes the saved ESP and performs the explicit
/// Running -> Ready transition with yield_current_with_stack. Keeping that
/// transition on the bootstrap stack prevents the scheduler from advertising a
/// task as restorable before the architecture switch has written its live ESP.
fn yield_to_bootstrap(saved_esp: &mut u32) -> bool {
    let mut scheduler = SCHEDULER.lock();
    let current = match scheduler.current() {
        Some(id)
            if scheduler.state(id) == Some(crate::scheduler::TaskState::Running)
                && scheduler.invariants_hold() => id,
        _ => return false,
    };
    let _ = current;
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe { switch_to_bootstrap(saved_esp, flags); }
    true
}


/// Return a consistent owner-and-bounds snapshot for the active IRQ stack.
///
/// Both values are read while the scheduler lock is held. Pool-backed task
/// handles retain their allocation generation, allowing IRQ entry to recheck
/// the exact allocation rather than trusting a reusable address interval.
fn active_irq_stack_owner_from_scheduler(
    scheduler: &crate::scheduler::Scheduler,
) -> Result<Option<(crate::scheduler::ActiveStackOwner, (u32, u32))>, ()> {
    if scheduler.current().is_none() && !scheduler.idle_is_running() {
        return Ok(None);
    }
    let owner = scheduler.active_stack_owner().ok_or(())?;
    let bounds = scheduler.active_stack_bounds().ok_or(())?;
    match owner {
        crate::scheduler::ActiveStackOwner::Task { id, .. }
            if scheduler.current() == Some(id) && !scheduler.idle_is_running() => {}
        crate::scheduler::ActiveStackOwner::Idle
            if scheduler.current().is_none() && scheduler.idle_is_running() => {}
        _ => return Err(()),
    }
    Ok(Some((owner, bounds)))
}

/// Return the active IRQ stack owner and its bounds from one locked snapshot.
/// Ok(None) means bootstrap owns the CPU; Err(()) means ownership is invalid.
pub(crate) fn active_irq_stack_owner(
) -> Result<Option<(crate::scheduler::ActiveStackOwner, (u32, u32))>, ()> {
    let scheduler = SCHEDULER.lock();
    active_irq_stack_owner_from_scheduler(&scheduler)
}

/// Revalidate pool-backed IRQ ownership after the scheduler snapshot lock is released.
/// Caller-owned task stacks and the dedicated idle stack have separate lifetime rules.
pub(crate) fn active_irq_stack_owner_is_live(
    owner: &crate::scheduler::ActiveStackOwner,
    bounds: (u32, u32),
) -> bool {
    match owner {
        crate::scheduler::ActiveStackOwner::Task {
            stack_handle: Some(handle), ..
        } => crate::task_stack::owns_task_stack(*handle, bounds.0, bounds.1),
        crate::scheduler::ActiveStackOwner::Task {
            stack_handle: None, ..
        } | crate::scheduler::ActiveStackOwner::Idle => true,
    }
}

/// Compatibility bounds-only resolver used by runtime diagnostics.
fn active_irq_stack_bounds_from_scheduler(
    scheduler: &crate::scheduler::Scheduler,
) -> Result<Option<(u32, u32)>, ()> {
    active_irq_stack_owner_from_scheduler(scheduler).map(|active| {
        active.map(|(_, bounds)| bounds)
    })
}

/// Return trusted bounds for the context currently executing on the CPU.
pub(crate) fn active_irq_stack_bounds() -> Result<Option<(u32, u32)>, ()> {
    let scheduler = SCHEDULER.lock();
    active_irq_stack_bounds_from_scheduler(&scheduler)
}
static mut BOOTSTRAP_ESP: u32 = 0;
static mut TASK_A_ESP: u32 = 0;
static mut TASK_B_ESP: u32 = 0;
static mut TASK_A_PHASE: u32 = 0;
static mut TASK_B_PHASE: u32 = 0;
static mut IDLE_RUNTIME_TASK_ESP: u32 = 0;
static mut IDLE_RUNTIME_TASK_PHASE: u32 = 0;
static mut IDLE_RUNTIME_TASK_ID: Option<crate::scheduler::TaskId> = None;
static mut BLOCK_WAKE_TASK_A_ID: Option<crate::scheduler::TaskId> = None;
static mut BLOCK_WAKE_TASK_B_ID: Option<crate::scheduler::TaskId> = None;
static mut BLOCK_WAKE_TASK_A_PHASE: u32 = 0;
static mut BLOCK_WAKE_TASK_B_PHASE: u32 = 0;
static mut SINGLE_TASK_PHASE: u32 = 0;
static mut NO_CURRENT_RESCHEDULE_PHASE: u32 = 0;
static mut TIMER_TASK_A_ID: Option<crate::scheduler::TaskId> = None;
static mut TIMER_TASK_B_ID: Option<crate::scheduler::TaskId> = None;
static mut TIMER_TASK_B_ESP: u32 = 0;
static mut TIMER_TASK_A_PHASE: u32 = 0;
static mut TIMER_TASK_B_PHASE: u32 = 0;
static mut TIMER_TASK_BASE_TICKS: u32 = 0;
static mut RUNTIME_CREATE_TASK_PHASE: u32 = 0;
static mut BLOCK_WITHOUT_SUCCESSOR_PHASE: u32 = 0;


#[repr(align(16))]
struct RuntimeIdleStack([u32; 2048]);

static mut RUNTIME_IDLE_STACK: RuntimeIdleStack = RuntimeIdleStack([0; 2048]);

/// Prepare and register the runtime-owned idle stack without starting it.
///
/// Registration is deliberately separate from dispatch: callers must perform
/// an explicit idle dispatch before the CPU can enter the HLT trampoline.
fn register_runtime_idle_context(
    scheduler: &mut crate::scheduler::Scheduler,
) -> Result<(), crate::scheduler::SchedulerError> {
    if scheduler.current().is_some()
        || scheduler.idle_is_running()
        || scheduler.idle_context().is_some()
    {
        return Err(crate::scheduler::SchedulerError::InvalidTransition);
    }

    let stack_bottom =
        unsafe { core::ptr::addr_of_mut!(RUNTIME_IDLE_STACK.0) as *mut u32 as u32 };
    let stack_top = stack_bottom
        .checked_add(core::mem::size_of::<RuntimeIdleStack>() as u32)
        .ok_or(crate::scheduler::SchedulerError::InvalidStack)?;
    let saved_esp = unsafe {
        context::prepare_idle_stack(stack_bottom, stack_top)
            .map_err(|_| crate::scheduler::SchedulerError::InvalidStack)?
    };

    unsafe { scheduler.register_idle_context(stack_bottom, stack_top, saved_esp, 0x202) }
}

/// Register the dedicated runtime idle stack.
///
/// This only prepares scheduler metadata. It does not dispatch the idle
/// context, enable interrupts, unmask the PIT, or start task scheduling.
pub fn initialize_idle_context() -> Result<(), crate::scheduler::SchedulerError> {
    let mut scheduler = SCHEDULER.lock();
    register_runtime_idle_context(&mut scheduler)
}

/// Validate the actual saved frame for a registered idle context.
fn idle_context_frame_is_valid(idle: crate::scheduler::IdleContext) -> bool {
    let (stack_bottom, stack_top) = idle.stack_bounds();
    unsafe {
        context::idle_frame_pointer_valid(idle.saved_esp(), stack_bottom, stack_top)
    }
}

/// Verify that production boot has one registered, dormant idle context.
/// This is a read-only readiness check; it never dispatches or activates idle.
pub fn idle_context_is_ready() -> bool {
    let scheduler = SCHEDULER.lock();
    let idle = match scheduler.idle_context() {
        Some(idle) => idle,
        None => return false,
    };
    let (stack_bottom, stack_top) = idle.stack_bounds();
    let saved_esp = idle.saved_esp();
    scheduler.current().is_none()
        && !scheduler.idle_is_running()
        && stack_bottom < stack_top
        && saved_esp >= stack_bottom
        && saved_esp.checked_add(context::size_of_initial_frame())
            .map_or(false, |end| end <= stack_top)
        && idle_context_frame_is_valid(idle)
        && scheduler.invariants_hold()
}

/// Retire the active idle context after execution has switched to another stack.
///
/// The runtime checks the live ESP before clearing the registration. Calling
/// this while still executing on the idle stack is rejected, because that
/// stack must remain registered for as long as it can still be resumed.
fn retire_runtime_idle_context(
    scheduler: &mut crate::scheduler::Scheduler,
) -> Result<(), crate::scheduler::SchedulerError> {
    let idle = scheduler.idle_context()
        .ok_or(crate::scheduler::SchedulerError::InvalidTransition)?;
    if !scheduler.idle_is_running() || scheduler.current().is_some() {
        return Err(crate::scheduler::SchedulerError::InvalidTransition);
    }

    let stack_pointer: u32;
    unsafe {
        core::arch::asm!(
            "mov {0:e}, esp",
            out(reg) stack_pointer,
            options(nomem, nostack, preserves_flags),
        );
    }
    let (stack_bottom, stack_top) = idle.stack_bounds();
    if stack_pointer >= stack_bottom && stack_pointer < stack_top {
        return Err(crate::scheduler::SchedulerError::InvalidTransition);
    }

    // SAFETY: the live stack pointer is outside the idle stack interval, and
    // the scheduler confirms idle is active with no task owning the CPU.
    unsafe { scheduler.unregister_idle_context() }
}

/// Retire the active idle context after execution has switched to another stack.
///
/// The live ESP is checked before clearing the registration. Calling this
/// while still executing on the idle stack is rejected, because that stack
/// must remain registered for as long as it can still be resumed.
pub fn retire_idle_context() -> Result<(), crate::scheduler::SchedulerError> {
    let mut scheduler = SCHEDULER.lock();
    retire_runtime_idle_context(&mut scheduler)
}

/// Verify batch reaping releases multiple real stack-pool allocations exactly once.
///
/// The synthetic scheduler never switches onto these stacks: both tasks are
/// selected and retired as metadata transitions while this test remains on
/// the bootstrap stack. The pool's live-allocation count must return to baseline.
fn batch_pool_reap_self_test() -> bool {
    let stacks_before = crate::task_stack::in_use_count();
    let mut scheduler = crate::scheduler::Scheduler::new();
    let first = match unsafe { scheduler.create_task_with_pool_stack(0x1400) } {
        Ok(id) => id,
        Err(_) => return false,
    };
    let second = match unsafe { scheduler.create_task_with_pool_stack(0x1500) } {
        Ok(id) => id,
        Err(_) => return false,
    };

    if first == second
        || crate::task_stack::in_use_count() != stacks_before + 2
        || !scheduler.invariants_hold()
        || scheduler.select_next_runnable() != Ok(first)
        || !scheduler.exit_current()
        || scheduler.select_next_runnable() != Ok(second)
        || !scheduler.exit_current()
        || scheduler.current().is_some()
        || scheduler.state(first) != Some(crate::scheduler::TaskState::Exited)
        || scheduler.state(second) != Some(crate::scheduler::TaskState::Exited)
        || !scheduler.invariants_hold()
    {
        return false;
    }

    let reaped = unsafe { scheduler.reap_all_exited() };
    reaped == Ok(2)
        && scheduler.state(first).is_none()
        && scheduler.state(second).is_none()
        && scheduler.current().is_none()
        && crate::task_stack::in_use_count() == stacks_before
        && crate::task_stack::invariants_hold()
        && scheduler.invariants_hold()
        && unsafe { scheduler.reap_all_exited() } == Ok(0)
        && crate::task_stack::in_use_count() == stacks_before
        && crate::task_stack::invariants_hold()
        && scheduler.invariants_hold()
}

/// Verify bootstrap, Running-task and active-idle IRQ stack ownership resolution.
fn active_irq_stack_bounds_resolution_self_test() -> bool {
    let bootstrap = crate::scheduler::Scheduler::new();
    if active_irq_stack_bounds_from_scheduler(&bootstrap) != Ok(None) {
        return false;
    }

    let mut task_scheduler = crate::scheduler::Scheduler::new();
    let running_task = match task_scheduler.create_task(0x1000, 0x2000, 0x3000) {
        Ok(id) => id,
        Err(_) => return false,
    };
    let ready_task = match task_scheduler.create_task(0x1100, 0x4000, 0x5000) {
        Ok(id) => id,
        Err(_) => return false,
    };
    // Both tasks have valid saved frames, but only the selected task owns the
    // CPU. IRQ bounds must never be inferred from another Ready task's stack.
    if unsafe { task_scheduler.set_initial_stack(running_task, 0x2FE8) }.is_err()
        || unsafe { task_scheduler.set_initial_stack(ready_task, 0x4FE8) }.is_err()
        || task_scheduler.select_next_runnable() != Ok(running_task)
        || task_scheduler.current() != Some(running_task)
        || task_scheduler.state(ready_task) != Some(crate::scheduler::TaskState::Ready)
        || active_irq_stack_bounds_from_scheduler(&task_scheduler)
            != Ok(Some((0x2000, 0x3000)))
        || active_irq_stack_owner_from_scheduler(&task_scheduler)
            != Ok(Some((
                crate::scheduler::ActiveStackOwner::Task {
                    id: running_task,
                    stack_handle: None,
                },
                (0x2000, 0x3000),
            )))
        || !task_scheduler.invariants_hold()
    {
        return false;
    }

    // Exercise the real pool-backed owner path, not only caller-owned
    // synthetic ranges. The resolver must return the exact generation-bearing
    // handle and bounds that the stack pool currently owns.
    let stacks_before = crate::task_stack::in_use_count();
    let mut pooled_scheduler = crate::scheduler::Scheduler::new();
    let pooled_task = match unsafe {
        pooled_scheduler.create_task_with_pool_stack(0x1200)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    let pooled_bounds = match pooled_scheduler.stack_bounds(pooled_task) {
        Some(bounds) => bounds,
        None => return false,
    };
    if pooled_scheduler.select_next_runnable() != Ok(pooled_task) {
        return false;
    }
    let pooled_owner = active_irq_stack_owner_from_scheduler(&pooled_scheduler);
    let pooled_identity = match pooled_owner {
        Ok(Some((owner @ crate::scheduler::ActiveStackOwner::Task {
            id,
            stack_handle: Some(_),
        }, bounds))) if id == pooled_task && bounds == pooled_bounds => Some(owner),
        _ => None,
    };
    let pooled_identity_matches = pooled_identity.as_ref().map_or(false, |owner| {
        active_irq_stack_owner_is_live(owner, pooled_bounds)
    });
    // A live generation is insufficient if a caller substitutes a nearby
    // interval. The pool must confirm the exact allocation bounds as well.
    let forged_pooled_bounds_rejected = pooled_identity.as_ref().map_or(false, |owner| {
        let forged_bounds = (pooled_bounds.0.saturating_add(16), pooled_bounds.1);
        !active_irq_stack_owner_is_live(owner, forged_bounds)
    });
    // This scheduler is synthetic and has never run on the allocated stack;
    // the test itself remains on the bootstrap stack, so reaping is safe.
    let pooled_task_exited = pooled_scheduler.exit_current();
    let pooled_task_reaped = unsafe {
        pooled_scheduler.reap_exited(pooled_task)
    }.is_ok();
    if !pooled_identity_matches
        || !forged_pooled_bounds_rejected
        || !pooled_task_exited
        || !pooled_task_reaped
        || pooled_identity.as_ref().map_or(true, |owner| {
            active_irq_stack_owner_is_live(owner, pooled_bounds)
        })
        || crate::task_stack::in_use_count() != stacks_before
        || !crate::task_stack::invariants_hold()
        || !pooled_scheduler.invariants_hold()
    {
        return false;
    }

    let mut idle_scheduler = crate::scheduler::Scheduler::new();
    if unsafe { idle_scheduler.register_idle_context(0x6000, 0x7000, 0x6FE8, 0x202) }.is_err()
        || active_irq_stack_bounds_from_scheduler(&idle_scheduler) != Ok(None)
    {
        return false;
    }
    let idle_plan = match idle_scheduler.plan_idle_dispatch() {
        Ok(plan) => plan,
        Err(_) => return false,
    };
    idle_scheduler.commit_idle_dispatch_plan(idle_plan).is_ok()
        && idle_scheduler.current().is_none()
        && idle_scheduler.idle_is_running()
        && active_irq_stack_bounds_from_scheduler(&idle_scheduler) == Ok(Some((0x6000, 0x7000)))
        && active_irq_stack_owner_from_scheduler(&idle_scheduler)
            == Ok(Some((crate::scheduler::ActiveStackOwner::Idle, (0x6000, 0x7000))))
        && idle_scheduler.invariants_hold()
}

/// Validate the runtime idle-stack initializer without transferring control.
fn idle_context_initializer_self_test() -> bool {
    let mut scheduler = crate::scheduler::Scheduler::new();
    if register_runtime_idle_context(&mut scheduler).is_err() {
        return false;
    }

    let idle = match scheduler.idle_context() {
        Some(idle) => idle,
        None => return false,
    };
    let stack_bottom =
        unsafe { core::ptr::addr_of_mut!(RUNTIME_IDLE_STACK.0) as *mut u32 as u32 };
    let stack_top = match stack_bottom.checked_add(core::mem::size_of::<RuntimeIdleStack>() as u32) {
        Some(top) => top,
        None => return false,
    };

    let metadata_valid = scheduler.current().is_none()
        && !scheduler.idle_is_running()
        && idle.stack_bounds() == (stack_bottom, stack_top)
        && idle.saved_esp() >= stack_bottom
        && idle.saved_esp().checked_add(context::size_of_initial_frame())
            .map_or(false, |end| end <= stack_top)
        && idle_context_frame_is_valid(idle)
        && scheduler.invariants_hold();
    if !metadata_valid {
        return false;
    }

    // Corrupt each word in the real runtime idle frame independently. Every
    // mutation must be rejected, then restored before the next case.
    let frame = idle.saved_esp() as *mut u32;
    for (index, replacement) in [1u32, 1, 1, 1, 0, 0].iter().copied().enumerate() {
        let slot = unsafe { frame.add(index) };
        let original = unsafe { core::ptr::read_volatile(slot) };
        unsafe { core::ptr::write_volatile(slot, replacement); }
        let rejected = !idle_context_frame_is_valid(idle);
        unsafe { core::ptr::write_volatile(slot, original); }
        if !rejected || !idle_context_frame_is_valid(idle) {
            return false;
        }
    }

    scheduler.invariants_hold()
        // A registered context that has never been dispatched is not active
        // and must not be retired through the runtime lifecycle helper.
        && retire_runtime_idle_context(&mut scheduler)
            == Err(crate::scheduler::SchedulerError::InvalidTransition)
        && scheduler.idle_context() == Some(idle)
        && !scheduler.idle_is_running()
        && scheduler.invariants_hold()
        && register_runtime_idle_context(&mut scheduler)
            == Err(crate::scheduler::SchedulerError::InvalidTransition)
        && scheduler.invariants_hold()
}

/// A request raised while no task owns the CPU must remain pending until
/// the first dispatched task reaches a safe point and consumes it.
fn reschedule_request_survives_without_current_task_self_test() -> bool {
    if SCHEDULER.lock().current().is_some() || crate::scheduler::reschedule_pending() {
        return false;
    }

    unsafe { NO_CURRENT_RESCHEDULE_PHASE = 0; }
    crate::scheduler::request_reschedule();
    if reschedule_if_requested() || !crate::scheduler::reschedule_pending() {
        return false;
    }

    let stacks_in_use_before = crate::task_stack::in_use_count();
    let task = match unsafe {
        SCHEDULER.lock().create_task_with_pool_stack(
            no_current_reschedule_task_entry as usize as u32
        )
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    if !dispatch_task(task, unsafe { &mut BOOTSTRAP_ESP }) {
        return false;
    }

    let mut scheduler = SCHEDULER.lock();
    let valid = unsafe { NO_CURRENT_RESCHEDULE_PHASE == 1 }
        && !crate::scheduler::reschedule_pending()
        && scheduler.current().is_none()
        && scheduler.state(task) == Some(crate::scheduler::TaskState::Exited)
        && scheduler.invariants_hold();
    if !valid || unsafe { scheduler.reap_exited(task) }.is_err() {
        return false;
    }
    scheduler.state(task).is_none()
        && scheduler.invariants_hold()
        && crate::task_stack::in_use_count() == stacks_in_use_before
}

/// First task safe point after a request was raised while bootstrap owned CPU.
extern "C" fn no_current_reschedule_task_entry() {
    if !crate::scheduler::reschedule_pending()
        || reschedule_if_requested()
        || crate::scheduler::reschedule_pending()
    {
        halt_forever();
    }
    let scheduler = SCHEDULER.lock();
    let current = scheduler.current();
    if current.is_none()
        || scheduler.state(current.unwrap()) != Some(crate::scheduler::TaskState::Running)
        || !scheduler.invariants_hold()
    {
        halt_forever();
    }
    drop(scheduler);
    unsafe { NO_CURRENT_RESCHEDULE_PHASE = 1; }
}

/// A rejected stack save must leave the Running task and its prior ESP intact.
/// A subsequent valid block/wake proves the same task remains usable.
fn invalid_block_frame_preserves_running_task_self_test() -> bool {
    if crate::scheduler::reschedule_pending() {
        return false;
    }

    let mut scheduler = crate::scheduler::Scheduler::new();
    let stack_bottom = 0x2000;
    let stack_top = 0x3000;
    let valid_esp = stack_top - crate::scheduler::INITIAL_CONTEXT_BYTES;
    let task = match scheduler.create_task(0x1000, stack_bottom, stack_top) {
        Ok(id) => id,
        Err(_) => return false,
    };
    if unsafe { scheduler.set_initial_stack(task, valid_esp) }.is_err()
        || scheduler.select_next() != Ok(task)
    {
        return false;
    }

    let original = match scheduler.context(task) {
        Some(context) => context,
        None => return false,
    };
    let invalid_esp = stack_bottom - crate::scheduler::INITIAL_CONTEXT_BYTES;
    if scheduler.block_current_with_stack(invalid_esp)
        != Err(crate::scheduler::SchedulerError::InvalidStack)
    {
        return false;
    }
    let unchanged = scheduler.current() == Some(task)
        && scheduler.state(task) == Some(crate::scheduler::TaskState::Running)
        && scheduler.context(task).map_or(false, |context| {
            context.esp == original.esp
                && context.eip == original.eip
                && context.eflags == original.eflags
        })
        && scheduler.invariants_hold();
    if !unchanged || scheduler.block_current_with_stack(valid_esp) != Ok(task) {
        return false;
    }

    scheduler.state(task) == Some(crate::scheduler::TaskState::Blocked)
        && scheduler.saved_stack_is_valid(task)
        && scheduler.wake(task)
        && scheduler.state(task) == Some(crate::scheduler::TaskState::Ready)
        && crate::scheduler::take_reschedule_request()
        && !crate::scheduler::reschedule_pending()
        && scheduler.invariants_hold()
}

/// A blocked task without a complete saved frame must remain blocked and
/// must not publish a deferred reschedule request when a wake is attempted.
fn wake_rejects_unrestorable_task_self_test() -> bool {
    if crate::scheduler::reschedule_pending() {
        return false;
    }
    let mut scheduler = crate::scheduler::Scheduler::new();
    let task = match scheduler.create_task(0x1000, 0x2000, 0x3000) {
        Ok(id) => id,
        Err(_) => return false,
    };
    if unsafe { scheduler.select_next_unchecked() } != Ok(task)
        || !scheduler.block_current()
    {
        return false;
    }

    !scheduler.wake(task)
        && scheduler.state(task) == Some(crate::scheduler::TaskState::Blocked)
        && !crate::scheduler::reschedule_pending()
        && scheduler.invariants_hold()
}

/// Wake is valid only for Blocked tasks. Attempts against Ready, Running,
/// or Exited tasks must leave both task state and the deferred request bit alone.
fn wake_rejects_non_blocked_task_self_test() -> bool {
    if crate::scheduler::reschedule_pending() {
        return false;
    }

    let mut scheduler = crate::scheduler::Scheduler::new();
    let stack_bottom = 0x4000;
    let stack_top = 0x5000;
    let saved_esp = stack_top - crate::scheduler::INITIAL_CONTEXT_BYTES;
    let task = match scheduler.create_task(0x1100, stack_bottom, stack_top) {
        Ok(id) => id,
        Err(_) => return false,
    };
    if unsafe { scheduler.set_initial_stack(task, saved_esp) }.is_err() {
        return false;
    }

    // A Ready task is already runnable; wake must not duplicate the request.
    if scheduler.wake(task)
        || scheduler.state(task) != Some(crate::scheduler::TaskState::Ready)
        || crate::scheduler::reschedule_pending()
        || unsafe { scheduler.select_next_unchecked() } != Ok(task)
    {
        return false;
    }

    // A Running task cannot be woken, and the failed call must not alter
    // current-task ownership or request another dispatch.
    if scheduler.wake(task)
        || scheduler.current() != Some(task)
        || scheduler.state(task) != Some(crate::scheduler::TaskState::Running)
        || crate::scheduler::reschedule_pending()
        || scheduler.exit_current_with_stack(saved_esp) != Ok(task)
    {
        return false;
    }

    // Exited tasks are awaiting reaping, not eligible for a wake transition.
    !scheduler.wake(task)
        && scheduler.current().is_none()
        && scheduler.state(task) == Some(crate::scheduler::TaskState::Exited)
        && !crate::scheduler::reschedule_pending()
        && scheduler.invariants_hold()
}

/// Verify that asynchronous reschedule requests coalesce into one pending bit.
/// Multiple timer ticks before a safe point must not create a queue of switches.
fn reschedule_request_coalescing_self_test() -> bool {
    if crate::scheduler::reschedule_pending() {
        return false;
    }

    crate::scheduler::request_reschedule();
    crate::scheduler::request_reschedule();
    if !crate::scheduler::reschedule_pending()
        || !crate::scheduler::take_reschedule_request()
        || crate::scheduler::reschedule_pending()
        || crate::scheduler::take_reschedule_request()
    {
        return false;
    }

    crate::scheduler::request_reschedule();
    crate::scheduler::take_reschedule_request()
        && !crate::scheduler::reschedule_pending()
}

/// A tick deadline is only useful after PIT channel 0 has been programmed.
/// Keep the guard pure so its unavailable/invalid states can be checked at compile time.
const fn pit_tick_clock_ready(divisor: Option<u16>) -> bool {
    match divisor {
        Some(value) => value != 0,
        None => false,
    }
}

const _: [(); 0] = [(); pit_tick_clock_ready(None) as usize];
const _: [(); 0] = [(); pit_tick_clock_ready(Some(0)) as usize];
const _: [(); 1] = [(); pit_tick_clock_ready(Some(1)) as usize];

/// A configured PIT cannot wake blocked tasks while the PIC still masks IRQ0.
/// Unknown mask state also fails closed because a deadline would not be guaranteed to expire.
const fn pit_tick_source_ready(divisor: Option<u16>, irq0_masked: Option<bool>) -> bool {
    pit_tick_clock_ready(divisor) && matches!(irq0_masked, Some(false))
}

const _: [(); 0] = [(); pit_tick_source_ready(None, Some(false)) as usize];
const _: [(); 0] = [(); pit_tick_source_ready(Some(0), Some(false)) as usize];
const _: [(); 0] = [(); pit_tick_source_ready(Some(1), None) as usize];
const _: [(); 0] = [(); pit_tick_source_ready(Some(1), Some(true)) as usize];
const _: [(); 1] = [(); pit_tick_source_ready(Some(1), Some(false)) as usize];

/// Read both pieces of live timer readiness while the caller holds the scheduler lock.
fn pit_tick_source_is_ready() -> bool {
    pit_tick_source_ready(
        crate::arch::pit::configured_divisor(),
        unsafe { crate::arch::pic::is_masked(0) },
    )
}

/// Zero-duration sleep requests are rejected before acquiring scheduler state.
/// Verify that this invalid request cannot publish a reschedule, mutate task
/// accounting, or disturb the scheduler's current/runnable task snapshot.
fn invalid_duration_sleep_rejection_self_test() -> bool {
    let before = {
        let scheduler = SCHEDULER.lock();
        (
            scheduler.current(),
            scheduler.runnable_task_count(),
            scheduler.invariants_hold(),
            crate::task_stack::in_use_count(),
            crate::scheduler::reschedule_pending(),
        )
    };
    let zero_microseconds_accepted = sleep_current_for_microseconds(0);
    let zero_milliseconds_accepted = sleep_current_for_milliseconds(0);
    let zero_nanoseconds_accepted = sleep_current_for_nanoseconds(0);
    let zero_ticks_accepted = sleep_current_for_ticks(0);
    let tick_clock_guard_valid = !pit_tick_clock_ready(None)
        && !pit_tick_clock_ready(Some(0))
        && !pit_tick_source_ready(None, Some(false))
        && !pit_tick_source_ready(Some(1), None)
        && !pit_tick_source_ready(Some(1), Some(true))
        && pit_tick_source_ready(Some(1), Some(false));
    // With no Running task, even a valid relative or absolute deadline must
    // be rejected without changing scheduler state. The live task path is
    // exercised by idle_to_task_handoff_self_test below.
    let future_deadline_without_current_accepted =
        sleep_current_until_tick(crate::arch::pit::monotonic_ticks().wrapping_add(1));
    let future_tick_delay_without_current_accepted = sleep_current_for_ticks(1);
    let ambiguous_tick_delay_accepted = sleep_current_for_ticks(i32::MAX as u32 + 1);
    let oversized_microseconds_accepted = sleep_current_for_microseconds(u64::MAX);
    let oversized_milliseconds_accepted = sleep_current_for_milliseconds(u64::MAX);
    let oversized_nanoseconds_accepted = sleep_current_for_nanoseconds(u64::MAX);
    let after = {
        let scheduler = SCHEDULER.lock();
        (
            scheduler.current(),
            scheduler.runnable_task_count(),
            scheduler.invariants_hold(),
            crate::task_stack::in_use_count(),
            crate::scheduler::reschedule_pending(),
        )
    };
    !zero_microseconds_accepted
        && !zero_milliseconds_accepted
        && !zero_nanoseconds_accepted
        && !zero_ticks_accepted
        && !future_deadline_without_current_accepted
        && !future_tick_delay_without_current_accepted
        && !ambiguous_tick_delay_accepted
        && tick_clock_guard_valid
        && !oversized_microseconds_accepted
        && !oversized_milliseconds_accepted
        && !oversized_nanoseconds_accepted
        && before == after
        && after.2
}

#[inline(never)]
pub fn self_test() -> bool {
    if !invalid_duration_sleep_rejection_self_test() {
        crate::serial_write("[FAIL] Runtime invalid-duration microsecond/millisecond/nanosecond sleep rejection changed scheduler state\n");
        return false;
    }
    crate::serial_write("[ OK ] Runtime tick sleeps require a configured PIT clock and unmasked IRQ0; sleep APIs reject unavailable timer sources, zero/overflowing durations, ambiguous tick delays, and deadlines without a Running task, preserving scheduler state\n");
    if !active_irq_stack_bounds_resolution_self_test() {
        crate::serial_write("[FAIL] IRQ stack ownership resolver bootstrap/task/idle test failed\n");
        return false;
    }
    if !batch_pool_reap_self_test() {
        crate::serial_write("[FAIL] Batch reaper failed to release pool-backed task stacks exactly once\n");
        return false;
    }
    crate::serial_write("[ OK ] Batch reaper released multiple pool-backed task stacks exactly once and restored pool accounting\n");
    if !idle_context_initializer_self_test() {
        crate::serial_write("[FAIL] Runtime idle-context initialization self-test failed\n");
        return false;
    }
    crate::serial_write("[ OK ] Runtime idle-context validation rejects corrupted saved registers, EFLAGS and trampoline targets\n");
    if !invalid_block_frame_preserves_running_task_self_test() {
        crate::serial_write("[FAIL] Scheduler preserves Running task state after an invalid block stack save\n");
        return false;
    }
    if !wake_rejects_unrestorable_task_self_test() {
        crate::serial_write("[FAIL] Scheduler refuses to wake tasks without a saved stack frame\n");
        return false;
    }
    if !wake_rejects_non_blocked_task_self_test() {
        crate::serial_write("[FAIL] Scheduler wake rejects non-Blocked task states without side effects\n");
        return false;
    }
    if !reschedule_request_survives_without_current_task_self_test() {
        crate::serial_write("[FAIL] Scheduler preserves deferred requests until the first task safe point\n");
        return false;
    }
    if !reschedule_request_coalescing_self_test() {
        crate::serial_write("[FAIL] Scheduler deferred-reschedule request coalescing test failed\n");
        return false;
    }
    unsafe {
        BOOTSTRAP_ESP = 0;
        TASK_A_ESP = 0;
        TASK_B_ESP = 0;
        TASK_A_PHASE = 0;
        TASK_B_PHASE = 0;
        IDLE_RUNTIME_TASK_ESP = 0;
        IDLE_RUNTIME_TASK_PHASE = 0;
    }
    let stacks_in_use_before = crate::task_stack::in_use_count();

    let mut scheduler = SCHEDULER.lock();
    // The preceding no-current safe-point test intentionally advances the
    // scheduler's round-robin cursor before reaping its task. Create B first
    // so A occupies the cursor's next slot and remains the first dispatched
    // task; the test must not assume a freshly-zeroed cursor after reaping.
    let task_b = match unsafe {
        scheduler.create_task_with_pool_stack(task_b_entry as usize as u32)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    let task_a = match unsafe {
        scheduler.create_task_with_pool_stack(task_a_entry as usize as u32)
    } {
        Ok(id) if id != task_b => id,
        _ => return false,
    };

    // The first dispatch must select A; its first yield makes it Ready,
    // allowing the round-robin cursor to select B on the next dispatch.
    drop(scheduler);
    if !unsafe { dispatch_task(task_a, &mut BOOTSTRAP_ESP) } {
        return false;
    }

    // Task A voluntarily yields without a pending IRQ request. It switches
    // directly to B; B then yields to bootstrap.
    if unsafe { TASK_A_PHASE != 0 || TASK_B_PHASE != 0 } {
        return false;
    }
    {
        let mut scheduler = SCHEDULER.lock();
        if scheduler.current() != Some(task_b)
            || scheduler.state(task_a) != Some(crate::scheduler::TaskState::Ready)
            || scheduler.yield_current_with_stack(unsafe { TASK_B_ESP }) != Ok(task_b)
            || crate::scheduler::reschedule_pending()
        {
            return false;
        }
    }
    if !unsafe { dispatch_task(task_a, &mut BOOTSTRAP_ESP) } {
        return false;
    }
    if unsafe { TASK_A_PHASE != 1 || TASK_B_PHASE != 0 } {
        return false;
    }
    {
        let mut scheduler = SCHEDULER.lock();
        if scheduler.current() != Some(task_a)
            || scheduler.yield_current_with_stack(unsafe { TASK_A_ESP }) != Ok(task_a)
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
    if !unsafe { dispatch_task(task_a, &mut BOOTSTRAP_ESP) } {
        return false;
    }
    if unsafe { TASK_A_PHASE != 2 || TASK_B_PHASE != 1 } {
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

    let scheduler = SCHEDULER.lock();
    let tasks_reaped = scheduler.current().is_none()
        && scheduler.state(task_a).is_none()
        && scheduler.state(task_b).is_none()
        && scheduler.invariants_hold()
        && crate::task_stack::in_use_count() == stacks_in_use_before;
    drop(scheduler);

    if !tasks_reaped {
        crate::serial_write("[FAIL] Scheduler runtime base yield/resume/reap self-test failed\n");
        return false;
    }
    if !single_task_reschedule_self_test() {
        crate::serial_write("[FAIL] Scheduler runtime single-runnable safe-point self-test failed\n");
        return false;
    }
    if !block_without_successor_self_test() {
        crate::serial_write("[FAIL] Scheduler runtime block-without-successor rollback self-test failed\n");
        return false;
    }
    if !timer_reschedule_safe_point_self_test() {
        crate::serial_write("[FAIL] Scheduler runtime PIT-deferred reschedule safe-point self-test failed\n");
        return false;
    }
    if !idle_to_task_handoff_self_test() {
        crate::serial_write("[FAIL] Scheduler runtime idle handoff self-test failed\n");
        return false;
    }
    if !block_wake_handoff_self_test() {
        crate::serial_write("[FAIL] Scheduler runtime block/wake handoff self-test failed\n");
        return false;
    }
    if !create_task_api_self_test() {
        crate::serial_write("[FAIL] Scheduler runtime task-creation API self-test failed\n");
        return false;
    }
    true
}


/// A task must not be stranded when it blocks without a successor or idle
/// context. The runtime must restore it as Running without switching stacks.
fn block_without_successor_self_test() -> bool {
    unsafe {
        BOOTSTRAP_ESP = 0;
        BLOCK_WITHOUT_SUCCESSOR_PHASE = 0;
    }
    let stacks_before = crate::task_stack::in_use_count();
    let task = {
        let mut scheduler = SCHEDULER.lock();
        match unsafe {
            scheduler.create_task_with_pool_stack(
                block_without_successor_entry as usize as u32
            )
        } {
            Ok(id) => id,
            Err(_) => return false,
        }
    };

    if !dispatch_task(task, unsafe { &mut BOOTSTRAP_ESP }) {
        return false;
    }

    let mut scheduler = SCHEDULER.lock();
    let completed = unsafe { BLOCK_WITHOUT_SUCCESSOR_PHASE == 2 }
        && scheduler.current().is_none()
        && scheduler.state(task) == Some(crate::scheduler::TaskState::Exited)
        && scheduler.invariants_hold();
    if !completed || unsafe { scheduler.reap_exited(task) }.is_err() {
        return false;
    }
    scheduler.state(task).is_none()
        && scheduler.invariants_hold()
        && crate::task_stack::in_use_count() == stacks_before
}

extern "C" fn block_without_successor_entry() {
    unsafe { BLOCK_WITHOUT_SUCCESSOR_PHASE = 1; }
    if block_current_and_schedule() {
        halt_forever();
    }

    let scheduler = SCHEDULER.lock();
    let current = scheduler.current();
    if current.is_none()
        || scheduler.state(current.unwrap()) != Some(crate::scheduler::TaskState::Running)
        || crate::scheduler::reschedule_pending()
        || !scheduler.invariants_hold()
    {
        halt_forever();
    }
    drop(scheduler);
    unsafe { BLOCK_WITHOUT_SUCCESSOR_PHASE = 2; }
}

/// Verify a pending reschedule is consumed without switching when the
/// current task is the only runnable task.
fn single_task_reschedule_self_test() -> bool {
    unsafe {
        BOOTSTRAP_ESP = 0;
        SINGLE_TASK_PHASE = 0;
    }
    let stacks_in_use_before = crate::task_stack::in_use_count();
    let task = {
        let mut scheduler = SCHEDULER.lock();
        match unsafe {
            scheduler.create_task_with_pool_stack(single_task_reschedule_entry as usize as u32)
        } {
            Ok(id) => id,
            Err(_) => return false,
        }
    };

    if !dispatch_task(task, unsafe { &mut BOOTSTRAP_ESP }) {
        crate::serial_write("[FAIL] Single-task test could not dispatch its only runnable task\n");
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    let phase_ok = unsafe { SINGLE_TASK_PHASE == 1 };
    let current_ok = scheduler.current().is_none();
    let exited_ok = scheduler.state(task) == Some(crate::scheduler::TaskState::Exited);
    let invariants_ok = scheduler.invariants_hold();
    if !phase_ok || !current_ok || !exited_ok || !invariants_ok {
        crate::serial_write("[FAIL] Single-task test post-dispatch state: phase/current/exited/invariants = ");
        crate::serial_write(if phase_ok { "1" } else { "0" });
        crate::serial_write("/");
        crate::serial_write(if current_ok { "1" } else { "0" });
        crate::serial_write("/");
        crate::serial_write(if exited_ok { "1" } else { "0" });
        crate::serial_write("/");
        crate::serial_write(if invariants_ok { "1\n" } else { "0\n" });
        return false;
    }
    if unsafe { scheduler.reap_exited(task) }.is_err() {
        crate::serial_write("[FAIL] Single-task test could not reap the exited task\n");
        return false;
    }
    let cleaned = scheduler.state(task).is_none()
        && scheduler.invariants_hold()
        && crate::task_stack::in_use_count() == stacks_in_use_before;
    if !cleaned {
        crate::serial_write("[FAIL] Single-task test failed post-reap cleanup invariants\n");
    }
    cleaned
}

fn current_task_stack_range_self_test() -> bool {
    // Take the address of a live local so the positive case proves that the
    // ownership predicate accepts an actual address on the executing task stack.
    let stack_probe = 0x51A7_CAFE_u32;
    let address = &stack_probe as *const u32 as usize;
    if address > u32::MAX as usize {
        return false;
    }

    let scheduler = SCHEDULER.lock();
    let Some(id) = scheduler.current() else { return false; };
    let Some((bottom, top)) = scheduler.stack_bounds(id) else { return false; };
    let address = address as u32;

    scheduler.current_task_owns_stack_range(
        address,
        core::mem::size_of::<u32>() as u32,
    )
        && bottom < top
        // Stack intervals are half-open: both the first and last byte belong
        // to the task, while the address exactly at stack_top does not.
        && scheduler.current_task_owns_stack_range(bottom, 1)
        && scheduler.current_task_owns_stack_range(top - 1, 1)
        && !scheduler.current_task_owns_stack_range(top, 1)
        && !scheduler.current_task_owns_stack_range(address, 0)
        && bottom > 0
        && !scheduler.current_task_owns_stack_range(bottom - 1, 1)
        && !scheduler.current_task_owns_stack_range(top - 1, 2)
        && !scheduler.current_task_owns_stack_range(u32::MAX - 3, 8)
}

extern "C" fn single_task_reschedule_entry() {
    if !current_task_stack_range_self_test() {
        halt_forever();
    }
    if crate::scheduler::reschedule_pending() {
        halt_forever();
    }
    crate::scheduler::request_reschedule();
    if reschedule_if_requested() || crate::scheduler::reschedule_pending() {
        halt_forever();
    }
    let scheduler = SCHEDULER.lock();
    let current = scheduler.current();
    if current.is_none()
        || scheduler.state(current.unwrap()) != Some(crate::scheduler::TaskState::Running)
        || !scheduler.invariants_hold()
    {
        halt_forever();
    }
    drop(scheduler);
    unsafe { SINGLE_TASK_PHASE = 1; }
}

/// Verify that a PIT tick only requests rescheduling and that the actual
/// stack handoff occurs later at a task safe point.
fn timer_reschedule_safe_point_self_test() -> bool {
    unsafe {
        BOOTSTRAP_ESP = 0;
        TIMER_TASK_A_ID = None;
        TIMER_TASK_B_ID = None;
        TIMER_TASK_B_ESP = 0;
        TIMER_TASK_A_PHASE = 0;
        TIMER_TASK_B_PHASE = 0;
        TIMER_TASK_BASE_TICKS = crate::arch::pit::ticks();
    }
    if crate::scheduler::reschedule_pending() {
        return false;
    }
    let stacks_in_use_before = crate::task_stack::in_use_count();
    let mut scheduler = SCHEDULER.lock();
    let first = match unsafe {
        scheduler.create_task_with_pool_stack(timer_reschedule_task_entry as usize as u32)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    let second = match unsafe {
        scheduler.create_task_with_pool_stack(timer_reschedule_task_entry as usize as u32)
    } {
        Ok(id) if id != first => id,
        _ => return false,
    };
    let first_runnable = match scheduler.plan_next_runnable() {
        Ok(plan) => plan.task(),
        Err(_) => return false,
    };
    let (task_a, task_b) = if first_runnable == first {
        (first, second)
    } else if first_runnable == second {
        (second, first)
    } else {
        return false;
    };
    unsafe {
        TIMER_TASK_A_ID = Some(task_a);
        TIMER_TASK_B_ID = Some(task_b);
    }
    drop(scheduler);

    if !dispatch_task(task_a, unsafe { &mut BOOTSTRAP_ESP }) {
        return false;
    }
    let deferred_only = crate::arch::pit::ticks()
        == unsafe { TIMER_TASK_BASE_TICKS.wrapping_add(1) }
        && !crate::scheduler::reschedule_pending()
        && unsafe { TIMER_TASK_A_PHASE == 0 && TIMER_TASK_B_PHASE == 0 }
        && {
            let scheduler = SCHEDULER.lock();
            scheduler.current().is_none()
                && scheduler.state(task_a) == Some(crate::scheduler::TaskState::Ready)
                && scheduler.state(task_b) == Some(crate::scheduler::TaskState::Ready)
                && scheduler.invariants_hold()
        };
    if !deferred_only {
        return false;
    }

    if !dispatch_task(task_a, unsafe { &mut BOOTSTRAP_ESP })
        || unsafe { TIMER_TASK_A_PHASE != 1 }
    {
        return false;
    }
    if !dispatch_task(task_b, unsafe { &mut BOOTSTRAP_ESP })
        || unsafe { TIMER_TASK_B_PHASE != 1 }
    {
        return false;
    }

    let mut scheduler = SCHEDULER.lock();
    let valid = scheduler.current().is_none()
        && scheduler.state(task_a) == Some(crate::scheduler::TaskState::Exited)
        && scheduler.state(task_b) == Some(crate::scheduler::TaskState::Exited)
        && scheduler.invariants_hold();
    if !valid
        || unsafe { scheduler.reap_exited(task_a) }.is_err()
        || unsafe { scheduler.reap_exited(task_b) }.is_err()
    {
        return false;
    }
    scheduler.state(task_a).is_none()
        && scheduler.state(task_b).is_none()
        && scheduler.invariants_hold()
        && crate::task_stack::in_use_count() == stacks_in_use_before
}

extern "C" fn timer_reschedule_task_entry() {
    let current = SCHEDULER.lock().current();
    let task_a = unsafe { TIMER_TASK_A_ID };
    let task_b = unsafe { TIMER_TASK_B_ID };
    if current.is_some() && current == task_a {
        timer_reschedule_task_a_entry();
    } else if current.is_some() && current == task_b {
        timer_reschedule_task_b_entry();
    } else {
        halt_forever();
    }
}

fn timer_reschedule_task_a_entry() {
    // Only IRQ0 is the PIT channel-0 timer source. Other legacy IRQ numbers
    // must not advance the tick counter or publish scheduler work.
    let ticks_before = crate::arch::pit::ticks();
    // Exhaust the full IRQ argument domain except IRQ0. No other line may
    // advance the PIT epoch or publish deferred scheduler work.
    for irq in 1..=u8::MAX {
        crate::arch::pit::handle_irq(irq);
        if crate::arch::pit::ticks() != ticks_before
            || crate::scheduler::reschedule_pending()
        {
            halt_forever();
        }
    }

    crate::arch::pit::handle_irq(0);
    if !crate::scheduler::reschedule_pending()
        || crate::arch::pit::ticks()
            != unsafe { TIMER_TASK_BASE_TICKS.wrapping_add(1) }
    {
        halt_forever();
    }

    // Model an active Rust interrupt handler: the deferred safe point must
    // leave both the request bit and scheduler ownership untouched.
    let handler_guard = context::InterruptHandlerGuard::try_enter()
        .unwrap_or_else(|| halt_forever());
    let deadline = crate::arch::pit::ticks().wrapping_add(1);
    if reschedule_if_requested()
        || yield_current_and_schedule()
        || block_current_and_schedule()
        || sleep_current_for_ticks(1)
        || sleep_current_for_microseconds(1_000)
        || sleep_current_for_milliseconds(1)
        || sleep_current_for_nanoseconds(1)
        || sleep_current_until_tick(deadline)
        || task_context_allowed()
        || !crate::scheduler::reschedule_pending()
    {
        halt_forever();
    }
    drop(handler_guard);

    {
        let scheduler = SCHEDULER.lock();
        if scheduler.current() != unsafe { TIMER_TASK_A_ID }
            || scheduler.state(unsafe { TIMER_TASK_A_ID.unwrap() })
                != Some(crate::scheduler::TaskState::Running)
            || scheduler.state(unsafe { TIMER_TASK_B_ID.unwrap() })
                != Some(crate::scheduler::TaskState::Ready)
            || !scheduler.invariants_hold()
        {
            halt_forever();
        }
    }
    // This is the first point where the pending timer request may switch stacks.
    if !reschedule_if_requested() || crate::scheduler::reschedule_pending() {
        halt_forever();
    }
    unsafe { TIMER_TASK_A_PHASE = 1; }
}

fn timer_reschedule_task_b_entry() {
    let mut scheduler = SCHEDULER.lock();
    let saved_esp = match scheduler.current_saved_esp_ptr() {
        Some(pointer) => pointer,
        None => halt_forever(),
    };
    if scheduler.current() != unsafe { TIMER_TASK_B_ID }
        || !scheduler.yield_current()
        || !scheduler.invariants_hold()
    {
        halt_forever();
    }
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe {
        switch_to_bootstrap(&mut *saved_esp, flags);
    }
    unsafe { TIMER_TASK_B_PHASE = 1; }
}

/// Exercise the runtime block helper across a Blocked -> Ready wakeup.
///
/// Task A blocks through block_current_and_schedule and transfers its live
/// stack to task B. B wakes A and requests deferred rescheduling. The safe
/// point switches back to A; both tasks then return through the normal exit
/// trampoline so their stacks are reaped only after execution has left them.
fn block_wake_handoff_self_test() -> bool {
    unsafe {
        BOOTSTRAP_ESP = 0;
        BLOCK_WAKE_TASK_A_ID = None;
        BLOCK_WAKE_TASK_B_ID = None;
        BLOCK_WAKE_TASK_A_PHASE = 0;
        BLOCK_WAKE_TASK_B_PHASE = 0;
    }
    let stacks_in_use_before = crate::task_stack::in_use_count();

    let mut scheduler = SCHEDULER.lock();
    let first_created = match unsafe {
        scheduler.create_task_with_pool_stack(block_wake_task_entry as usize as u32)
    } {
        Ok(id) => id,
        Err(_) => return false,
    };
    let second_created = match unsafe {
        scheduler.create_task_with_pool_stack(block_wake_task_entry as usize as u32)
    } {
        Ok(id) if id != first_created => id,
        _ => return false,
    };
    // The scheduler cursor is intentionally preserved across runtime tests.
    // Bind the A role to whichever task the current round-robin order selects
    // first, rather than assuming newly allocated slot zero runs first.
    let first_runnable = match scheduler.plan_next_runnable() {
        Ok(plan) => plan.task(),
        Err(_) => return false,
    };
    let (task_a, task_b) = if first_runnable == first_created {
        (first_created, second_created)
    } else if first_runnable == second_created {
        (second_created, first_created)
    } else {
        return false;
    };
    unsafe {
        BLOCK_WAKE_TASK_A_ID = Some(task_a);
        BLOCK_WAKE_TASK_B_ID = Some(task_b);
    }
    drop(scheduler);

    if !dispatch_task(task_a, unsafe { &mut BOOTSTRAP_ESP }) {
        return false;
    }

    if unsafe { BLOCK_WAKE_TASK_A_PHASE != 1 || BLOCK_WAKE_TASK_B_PHASE != 0 } {
        return false;
    }
    {
        let scheduler = SCHEDULER.lock();
        if scheduler.current().is_some()
            || scheduler.state(task_a) != Some(crate::scheduler::TaskState::Exited)
            || scheduler.state(task_b) != Some(crate::scheduler::TaskState::Ready)
            || !scheduler.invariants_hold()
        {
            return false;
        }
    }

    if !dispatch_task(task_b, unsafe { &mut BOOTSTRAP_ESP }) {
        return false;
    }
    if unsafe { BLOCK_WAKE_TASK_A_PHASE != 1 || BLOCK_WAKE_TASK_B_PHASE != 1 } {
        return false;
    }

    let mut scheduler = SCHEDULER.lock();
    let valid = scheduler.current().is_none()
        && scheduler.state(task_a) == Some(crate::scheduler::TaskState::Exited)
        && scheduler.state(task_b) == Some(crate::scheduler::TaskState::Exited)
        && scheduler.invariants_hold();
    if !valid
        || unsafe { scheduler.reap_exited(task_a) }.is_err()
        || unsafe { scheduler.reap_exited(task_b) }.is_err()
    {
        return false;
    }
    scheduler.state(task_a).is_none()
        && scheduler.state(task_b).is_none()
        && scheduler.invariants_hold()
        && crate::task_stack::in_use_count() == stacks_in_use_before
}

extern "C" fn block_wake_task_entry() {
    let current = SCHEDULER.lock().current();
    let task_a = unsafe { BLOCK_WAKE_TASK_A_ID };
    let task_b = unsafe { BLOCK_WAKE_TASK_B_ID };
    if current.is_some() && current == task_a {
        block_wake_task_a_entry();
    } else if current.is_some() && current == task_b {
        block_wake_task_b_entry();
    } else {
        halt_forever();
    }
}

fn block_wake_task_a_entry() {
    if !block_current_and_schedule() {
        halt_forever();
    }

    // The runtime helper must resume A only after B has woken it and the
    // deferred safe point has committed A as the current Running task.
    let scheduler = SCHEDULER.lock();
    let task_a = unsafe { BLOCK_WAKE_TASK_A_ID };
    if task_a.is_none()
        || scheduler.current() != task_a
        || scheduler.state(task_a.unwrap()) != Some(crate::scheduler::TaskState::Running)
        || !scheduler.invariants_hold()
    {
        halt_forever();
    }
    drop(scheduler);
    unsafe { BLOCK_WAKE_TASK_A_PHASE = 1; }
}

fn block_wake_task_b_entry() {
    let task_a = match unsafe { BLOCK_WAKE_TASK_A_ID } {
        Some(id) => id,
        None => halt_forever(),
    };
    if !wake_task(task_a) || !crate::scheduler::reschedule_pending() {
        halt_forever();
    }
    {
        let scheduler = SCHEDULER.lock();
        if scheduler.state(task_a) != Some(crate::scheduler::TaskState::Ready)
            || !scheduler.invariants_hold()
        {
            halt_forever();
        }
    }
    // Consume the first wake notification so a duplicate wake can be
    // checked for a spurious new request rather than hiding behind the bit
    // already set by the successful transition.
    if !crate::scheduler::take_reschedule_request()
        || crate::scheduler::reschedule_pending()
    {
        halt_forever();
    }
    // A duplicate wake must be rejected and must not republish a request.
    if wake_task(task_a) || crate::scheduler::reschedule_pending() {
        halt_forever();
    }

    // Request a scheduling point independently: the duplicate wake above
    // must not be the event that makes task A runnable a second time.
    crate::scheduler::request_reschedule();
    if !reschedule_if_requested()
        || crate::scheduler::reschedule_pending()
    {
        halt_forever();
    }
    unsafe { BLOCK_WAKE_TASK_B_PHASE = 1; }
}

/// Exercise idle dispatch, task-return handoff, and stack reclamation on idle.
fn idle_to_task_handoff_self_test() -> bool {
    unsafe {
        IDLE_RUNTIME_TASK_PHASE = 0;
        IDLE_RUNTIME_TASK_ID = None;
    }

    let stack_bottom = unsafe { core::ptr::addr_of_mut!(RUNTIME_IDLE_STACK.0) as *mut u32 as u32 };
    let stack_top = stack_bottom + core::mem::size_of::<RuntimeIdleStack>() as u32;
    let idle_esp = match unsafe {
        context::prepare_initial_stack(
            stack_bottom,
            stack_top,
            idle_runtime_entry as usize as u32,
            context::task_entry_trampoline(),
        )
    } {
        Ok(saved_esp) => saved_esp,
        Err(_) => {
            crate::serial_write("[FAIL] idle handoff setup: could not prepare idle stack frame\n");
            return false;
        },
    };

    let stacks_in_use_before = crate::task_stack::in_use_count();
    let mut scheduler = SCHEDULER.lock();
    if unsafe { scheduler.register_idle_context(stack_bottom, stack_top, idle_esp, 0x202) }.is_err() {
        crate::serial_write("[FAIL] idle handoff setup: idle context registration rejected\n");
        return false;
    }
    // Enter the idle context with no runnable tasks. The runtime task is
    // created only after the CPU is executing on this dedicated idle stack;
    // idle fallback must never be planned while a Ready task already exists.
    if !scheduler.invariants_hold() {
        crate::serial_write("[FAIL] idle handoff setup: scheduler invariants invalid\n");
        return false;
    }
    let idle_plan = match scheduler.plan_idle_dispatch() {
        Ok(plan) => plan,
        Err(_) => {
            crate::serial_write("[FAIL] idle handoff setup: idle dispatch planning rejected\n");
            return false;
        },
    };
    if scheduler.commit_idle_dispatch_plan(idle_plan) != Ok(idle_esp)
        || !scheduler.invariants_hold()
    {
        crate::serial_write("[FAIL] idle handoff setup: idle dispatch commit rejected\n");
        return false;
    }
    let idle = scheduler.idle_context().unwrap_or_else(|| halt_forever());
    let (idle_bottom, idle_top) = idle.stack_bounds();
    let bootstrap_flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe { context::switch_stack(&mut BOOTSTRAP_ESP, idle_esp, idle_bottom, idle_top, bootstrap_flags); }

    let mut scheduler = SCHEDULER.lock();
    let idle_context_released = retire_runtime_idle_context(&mut scheduler).is_ok();
    // The task is created on the idle stack, so its ID is published through
    // the runtime test slot rather than a local in this bootstrap frame.
    let task_reaped = unsafe { IDLE_RUNTIME_TASK_ID }
        .map(|task| scheduler.state(task).is_none())
        .unwrap_or(false);
    let valid = idle_context_released
        && task_reaped
        && unsafe { IDLE_RUNTIME_TASK_PHASE == 2 }
        && scheduler.current().is_none()
        && scheduler.idle_context().is_none()
        && !scheduler.idle_is_running()
        && scheduler.invariants_hold()
        && crate::task_stack::in_use_count() == stacks_in_use_before;
    if !valid {
        crate::serial_write("[FAIL] Idle task return/reap handoff left invalid scheduler or stack state\n");
    }
    valid
}

/// Require a nonzero, exact match between PIT ticks and fully completed IRQ0 dispatches.
///
/// Both counters are sampled with local interrupts disabled after the bounded
/// delivery probe. A missing IRQ dispatch or a partial/mismatched count is a
/// failed hardware-path observation, never a successful tick.
const fn pit_dispatch_accounting_matches(elapsed_ticks: u32, completed_irqs: u32) -> bool {
    elapsed_ticks != 0 && completed_irqs == elapsed_ticks
}

const _: [(); 0] = [(); pit_dispatch_accounting_matches(0, 0) as usize];
const _: [(); 1] = [(); pit_dispatch_accounting_matches(1, 1) as usize];
const _: [(); 1] = [(); pit_dispatch_accounting_matches(7, 7) as usize];
const _: [(); 0] = [(); pit_dispatch_accounting_matches(1, 0) as usize];
const _: [(); 0] = [(); pit_dispatch_accounting_matches(2, 1) as usize];
const _: [(); 0] = [(); pit_dispatch_accounting_matches(1, 2) as usize];

/// Deliver exactly one hardware PIT tick without risking an unbounded HLT wait.
///
/// IRQ0 is remasked on every exit path. The bounded poll is used only by the
/// synthetic runtime self-test; production timer-driven preemption stays off.
fn wait_for_one_hardware_pit_tick() -> bool {
    let ticks_before = crate::arch::pit::ticks();
    let irq_count_before = match crate::arch::idt::legacy_irq_count(0) {
        Some(count) => count,
        None => return false,
    };
    let unmasked = unsafe { crate::arch::pic::unmask_irq(0) }
        && unsafe { crate::arch::pic::is_masked(0) } == Some(false);
    if !unmasked {
        unsafe { crate::arch::pic::mask_irq(0); }
        crate::serial_write("[FAIL] Runtime PIT self-test could not unmask IRQ0\n");
        return false;
    }

    unsafe { core::arch::asm!("sti", options(nostack)); }
    let mut observed_tick = false;
    for _ in 0..100_000_000u32 {
        if crate::arch::pit::ticks() != ticks_before {
            observed_tick = true;
            break;
        }
        unsafe { core::arch::asm!("pause", options(nomem, nostack, preserves_flags)); }
    }
    unsafe { core::arch::asm!("cli", options(nostack)); }

    let ticks_after = crate::arch::pit::ticks();
    let elapsed_ticks = crate::arch::pit::ticks_since(ticks_before);
    // Keep the post-delivery read optional: a missing counter is a distinct
    // failure, not a fabricated zero-delta snapshot. IRQ0 is still remasked
    // before any result is returned.
    let irq_count_after = crate::arch::idt::legacy_irq_count(0);
    let completed_irqs = irq_count_after
        .map(|count| count.wrapping_sub(irq_count_before))
        .unwrap_or(0);
    let remasked = unsafe { crate::arch::pic::mask_irq(0) }
        && unsafe { crate::arch::pic::is_masked(0) } == Some(true);
    // Under a loaded emulator, more than one 100 Hz tick can arrive between
    // the first counter observation and CLI. The contract is real delivery,
    // not an artificial exactly-one-tick timing window.
    let tick_delivered = observed_tick
        && elapsed_ticks != 0
        && ticks_after != ticks_before;
    // The IRQ counter advances only after the PIC completion token is consumed.
    // On this single CPU, CLI has stopped further delivery before both snapshots,
    // so every observed PIT tick must have one fully completed IRQ0 dispatch.
    let dispatch_accounting_matches = irq_count_after.is_some()
        && pit_dispatch_accounting_matches(elapsed_ticks, completed_irqs);
    if !remasked || !tick_delivered || !dispatch_accounting_matches {
        crate::serial_write("[FAIL] Runtime PIT self-test timed out, failed to remask IRQ0, or observed incomplete dispatch accounting; ticks=");
        crate::serial_hex(elapsed_ticks);
        crate::serial_write(" completed IRQ0 dispatches=");
        crate::serial_hex(completed_irqs);
        crate::serial_write("\n");
        return false;
    }
    true
}

/// Toggle IRQ0 for the live timed-sleep runtime probe and verify the PIC readback.
/// The generic sleep API must reject a masked timer source; this test explicitly
/// opens IRQ0 only while a sleeper needs timer delivery and closes it afterwards.
fn set_runtime_pit_irq0_masked(masked: bool) -> bool {
    let changed = unsafe {
        if masked {
            crate::arch::pic::mask_irq(0)
        } else {
            crate::arch::pic::unmask_irq(0)
        }
    };
    changed && unsafe { crate::arch::pic::is_masked(0) } == Some(masked)
}

/// Idle test entry: dispatch from idle, then return to bootstrap after reaping.
extern "C" fn idle_runtime_entry() -> ! {
    // Refuse to retire a context while this very stack is still executing.
    {
        let mut scheduler = SCHEDULER.lock();
        if retire_runtime_idle_context(&mut scheduler)
            != Err(crate::scheduler::SchedulerError::InvalidTransition)
            || !scheduler.idle_is_running()
            || scheduler.idle_context().is_none()
            || !scheduler.invariants_hold()
        {
            halt_forever();
        }
    }

    // Create the timed-sleeper only after the CPU has entered the idle
    // stack. This preserves the scheduler contract: idle fallback is selected
    // only when no runnable task exists, then task publication requests a
    // deferred dispatch from the active idle safe point.
    let task = match create_task(idle_runtime_task_entry) {
        Ok(id) => id,
        Err(_) => {
            crate::serial_write("[FAIL] idle handoff: runtime task creation rejected on idle stack\n");
            halt_forever();
        },
    };
    unsafe { IDLE_RUNTIME_TASK_ID = Some(task); }

    // The first timer tick with no runnable task must leave idle active.
    let idle_stack_bottom =
        unsafe { core::ptr::addr_of_mut!(RUNTIME_IDLE_STACK.0) as *mut u32 as u32 };
    let idle_stack_top =
        idle_stack_bottom + core::mem::size_of::<RuntimeIdleStack>() as u32;
    if !wait_for_one_hardware_pit_tick()
        || !crate::scheduler::reschedule_pending()
        || active_irq_stack_bounds() != Ok(Some((idle_stack_bottom, idle_stack_top)))
    {
        crate::serial_write("[FAIL] idle handoff: initial PIT tick did not remain on idle stack\n");
        halt_forever();
    }
    lionos_idle_safe_point();

    // Returning here means the task blocked and the active idle safe point
    // found no expired deadline. Check that state before waiting for another
    // IRQ, then allow multiple PIT ticks for the deadline to mature. A single
    // wait helper call is not guaranteed to span exactly one tick under QEMU.
    let task = match unsafe { IDLE_RUNTIME_TASK_ID } {
        Some(id) => id,
        None => halt_forever(),
    };
    let initially_blocked = {
        let scheduler = SCHEDULER.lock();
        scheduler.idle_is_running()
            && scheduler.state(task) == Some(crate::scheduler::TaskState::Blocked)
            && scheduler.invariants_hold()
    };
    if !initially_blocked
        || crate::scheduler::reschedule_pending()
        || active_irq_stack_bounds() != Ok(Some((idle_stack_bottom, idle_stack_top)))
    {
        crate::serial_write("[FAIL] idle handoff: task did not remain Blocked after its first idle return\n");
        halt_forever();
    }
    crate::serial_write("[ OK ] absolute-deadline sleeper remains Blocked while idle resumes\n");

    // Give the task a generous deadline window and poll the real timer path
    // until expiry dispatches it and the idle safe point reaps its stack.
    let mut task_reaped = false;
    for _ in 0..80 {
        if !wait_for_one_hardware_pit_tick()
            || !crate::scheduler::reschedule_pending()
            || active_irq_stack_bounds() != Ok(Some((idle_stack_bottom, idle_stack_top)))
        {
            crate::serial_write("[FAIL] idle handoff: PIT tick delivery failed while waiting for deadline\n");
            halt_forever();
        }
        // The one-tick probe deliberately remasks IRQ0 before returning. Keep
        // the timer source available while the idle safe point evaluates a
        // sleeper's deadline and while the idle loop waits for its next tick.
        if !set_runtime_pit_irq0_masked(false) {
            crate::serial_write("[FAIL] idle handoff: IRQ0 could not remain available for timed-sleeper expiry\n");
            halt_forever();
        }
        lionos_idle_safe_point();
        let state = {
            let scheduler = SCHEDULER.lock();
            if !scheduler.idle_is_running()
                || scheduler.current().is_some()
                || !scheduler.invariants_hold()
            {
                halt_forever();
            }
            scheduler.state(task)
        };
        if state.is_none() {
            task_reaped = true;
            break;
        }
        if state != Some(crate::scheduler::TaskState::Blocked)
            || crate::scheduler::reschedule_pending()
        {
            crate::serial_write("[FAIL] idle handoff: sleeper entered an unexpected state before expiry\n");
            halt_forever();
        }
    }
    if !task_reaped {
        crate::serial_write("[FAIL] idle handoff: timed sleeper was not reaped within the PIT tick budget\n");
        halt_forever();
    }
    crate::serial_write("[ OK ] PIT deadline expired on idle safe point, resumed timed sleeper, and reaped it after task return\n");

    let task = match unsafe { IDLE_RUNTIME_TASK_ID } {
        Some(id) => id,
        None => halt_forever(),
    };
    let scheduler_state_valid = {
        let scheduler = SCHEDULER.lock();
        scheduler.state(task).is_none()
            && scheduler.current().is_none()
            && scheduler.idle_is_running()
            && scheduler.invariants_hold()
    };
    let timed_wake_completed = unsafe { IDLE_RUNTIME_TASK_PHASE == 1 }
        && scheduler_state_valid
        && !crate::scheduler::reschedule_pending();
    if !timed_wake_completed {
        halt_forever();
    }
    crate::serial_write("[ OK ] PIT deadline expired on idle safe point, dispatched timed sleeper, and reaped it after task return\n");

    unsafe { IDLE_RUNTIME_TASK_PHASE = 2; }
    let mut scheduler = SCHEDULER.lock();
    let idle_saved_esp = match scheduler.current_execution_saved_esp_ptr() {
        Some(pointer) => pointer,
        None => halt_forever(),
    };
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    crate::serial_write("[TRACE] idle runtime: restoring bootstrap stack after timed-wake test\n");
    unsafe { switch_to_bootstrap(&mut *idle_saved_esp, flags); }
    halt_forever()
}

/// First-run task validates real hardware IRQ delivery on its own stack,
/// then returns normally through the architecture task-exit trampoline.
extern "C" fn idle_runtime_task_entry() {
    // The task's initial frame enables IF. Disable interrupts before changing
    // the PIC mask so the one-tick test has a deterministic observation window.
    unsafe { core::arch::asm!("cli", options(nostack)); }
    let task = match unsafe { IDLE_RUNTIME_TASK_ID } {
        Some(id) => id,
        None => halt_forever(),
    };
    let task_stack_bounds = match active_irq_stack_bounds() {
        Ok(Some(bounds)) => bounds,
        _ => halt_forever(),
    };
    {
        let scheduler = SCHEDULER.lock();
        if scheduler.current() != Some(task)
            || scheduler.state(task) != Some(crate::scheduler::TaskState::Running)
            || scheduler.active_stack_bounds() != Some(task_stack_bounds)
            || !scheduler.invariants_hold()
        {
            halt_forever();
        }
    }

    // Exercise the real IDT/PIC/IRQ-entry path while a Task—not Idle or the
    // bootstrap context—owns ESP. IRQ dispatch only records a deferred request.
    if !wait_for_one_hardware_pit_tick()
        || !crate::scheduler::reschedule_pending()
        || active_irq_stack_bounds() != Ok(Some(task_stack_bounds))
    {
        halt_forever();
    }

    // Consume the request only after IRETD has returned to the task's own
    // stack. With no competing task, round-robin selects this same task.
    if reschedule_if_requested()
        || crate::scheduler::reschedule_pending()
        || active_irq_stack_bounds() != Ok(Some(task_stack_bounds))
    {
        halt_forever();
    }
    {
        let scheduler = SCHEDULER.lock();
        if scheduler.current() != Some(task)
            || scheduler.state(task) != Some(crate::scheduler::TaskState::Running)
            || !scheduler.invariants_hold()
        {
            halt_forever();
        }
    }
    crate::serial_write("[ OK ] hardware PIT IRQ entered on the active Task stack and deferred dispatch to its safe point\n");
    unsafe { IDLE_RUNTIME_TASK_PHASE = 1; }

    
    // Exercise the public absolute-deadline API from a real Running task.
    // It returns only after idle observes expiry and dispatches this task again.
    // Leave one full tick of slack after the snapshot: IRQ0 may arrive before
    // sleep_current_until_tick acquires the scheduler lock and validates it.
    if !set_runtime_pit_irq0_masked(false) {
        halt_forever();
    }
    let deadline = crate::arch::pit::monotonic_ticks().wrapping_add(16);
    if !sleep_current_until_tick(deadline) || !set_runtime_pit_irq0_masked(true) {
        halt_forever();
    }
    crate::serial_write("[ OK ] absolute-deadline sleep resumed through the already-active idle context\n");

    // Exercise the relative-tick API with the same explicit timer-source
    // lifecycle: IRQ0 is unmasked only for the blocking interval and remasked
    // after the task resumes on its own stack.
    if !set_runtime_pit_irq0_masked(false)
        || !sleep_current_for_ticks(16)
        || !set_runtime_pit_irq0_masked(true)
    {
        halt_forever();
    }
    crate::serial_write("[ OK ] relative PIT-tick sleep resumed through the already-active idle context\n");
}

/// Idle-context safe point invoked after HLT returns from an interrupt.
///
/// IRQ handlers only publish a coalesced request. Once the interrupt frame has
/// returned to the dedicated idle stack, this routine may safely dispatch a
/// Ready task without switching stacks from interrupt context. If no task is
/// runnable, the idle context remains active and returns to HLT.
#[no_mangle]
pub extern "C" fn lionos_idle_safe_point() {
    // This entry point may switch away from the idle stack, so it is only
    // valid after the interrupt return path has completed.
    if !idle_safe_point_context_allowed() {
        halt_forever();
    }
    loop {
        let mut scheduler = SCHEDULER.lock();
        if scheduler.current().is_some()
            || !scheduler.idle_is_running()
            || !scheduler.invariants_hold()
        {
            halt_forever();
        }

        // This function is executing on the dedicated idle stack. Any task
        // retired by lionos_task_returned has already switched away, so its
        // stack can now be safely reclaimed before another dispatch.
        let trace_task_reap = unsafe { IDLE_RUNTIME_TASK_PHASE == 1 };
        if trace_task_reap {
            crate::serial_write("[TRACE] idle safe point: resumed after task-stack handoff\n");
        }
        if unsafe { scheduler.reap_all_exited() }.is_err() {
            if trace_task_reap {
                crate::serial_write("[FAIL] idle safe point: exited task stack could not be reaped\n");
            }
            halt_forever();
        }
        if trace_task_reap {
            crate::serial_write("[TRACE] idle safe point: exited task stack reaped\n");
        }
        // The idle path does not pass through reschedule_if_requested().
        // Expire timed sleepers here as well, after IRQ return and while the
        // scheduler lock is held, before consuming the deferred PIT request.
        if scheduler.wake_expired(crate::arch::pit::monotonic_ticks()).is_err() {
            halt_forever();
        }
        if !crate::scheduler::take_reschedule_request() {
            return;
        }
        if trace_task_reap {
            crate::serial_write("[TRACE] idle safe point: consumed task-exit reschedule request\n");
        }

        let idle_saved_esp = match scheduler.current_execution_saved_esp_ptr() {
            Some(pointer) => pointer,
            None => halt_forever(),
        };
        let plan = match scheduler.plan_next_runnable() {
            Ok(plan) => plan,
            Err(crate::scheduler::SchedulerError::NoRunnableTask) => {
                if trace_task_reap {
                    crate::serial_write("[TRACE] idle safe point: no Ready successor; returning to idle entry\n");
                }
                return;
            }
            Err(_) => {
                if trace_task_reap {
                    crate::serial_write("[FAIL] idle safe point: could not plan next task\n");
                }
                halt_forever()
            },
        };
        let next_saved_esp = plan.saved_esp();
        if scheduler.commit_dispatch_plan(plan).is_err() {
            halt_forever();
        }

        // Keep IF disabled between publishing the Running task and switching
        // away from idle. A returning task resumes this loop on the idle stack.
        let next_id = plan.task();
        let (next_bottom, next_top) = scheduler.stack_bounds(next_id).unwrap_or_else(|| halt_forever());
        let next_handle = scheduler.stack_handle(next_id).unwrap_or_else(|| halt_forever());
        let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
        unsafe { context::switch_task_stack(&mut *idle_saved_esp, next_saved_esp, next_bottom, next_top, next_handle, flags); }
    }
}

/// Create a kernel task with a stack owned by the runtime stack pool.
///
/// The function-pointer type enforces the kernel task-entry ABI. The task is
/// published as Ready only after its initial architecture context is prepared.
/// Its stack is reclaimed after the task exits and execution moves elsewhere.
pub fn create_task(
    entry: extern "C" fn(),
) -> Result<crate::scheduler::TaskId, crate::scheduler::SchedulerError> {
    let mut scheduler = SCHEDULER.lock();
    // A typed function pointer satisfies the entry-address contract; the
    // scheduler method remains unsafe because it stores and prepares the raw
    // 32-bit address consumed by the architecture context-switch ABI.
    let task = unsafe { scheduler.create_task_with_pool_stack(entry as usize as u32)? };
    // Publishing a fully prepared Ready task must wake the idle safe point.
    // The request is deferred and coalesced; it never switches stacks here.
    crate::scheduler::request_reschedule();
    Ok(task)
}

/// Verify the public task-creation API prepares, dispatches and reaps a
/// pool-backed task without leaking its stack.
fn create_task_api_self_test() -> bool {
    unsafe { RUNTIME_CREATE_TASK_PHASE = 0; }
    let stacks_before = crate::task_stack::in_use_count();
    let task = match create_task(runtime_created_task_entry) {
        Ok(id) => id,
        Err(_) => return false,
    };
    if !crate::scheduler::reschedule_pending() {
        return false;
    }
    {
        let scheduler = SCHEDULER.lock();
        if scheduler.state(task) != Some(crate::scheduler::TaskState::Ready)
            || !scheduler.saved_stack_is_valid(task)
            || !scheduler.invariants_hold()
        {
            return false;
        }
    }
    // Bootstrap dispatches explicitly in this self-test; consume the
    // notification here so the following lifecycle assertions start clean.
    if !crate::scheduler::take_reschedule_request()
        || crate::scheduler::reschedule_pending()
        || !dispatch_task(task, unsafe { &mut BOOTSTRAP_ESP })
    {
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    let completed = unsafe { RUNTIME_CREATE_TASK_PHASE == 1 }
        && scheduler.current().is_none()
        && scheduler.state(task) == Some(crate::scheduler::TaskState::Exited)
        && scheduler.invariants_hold();
    if !completed || unsafe { scheduler.reap_exited(task) }.is_err() {
        return false;
    }
    if scheduler.state(task).is_some()
        || !scheduler.invariants_hold()
        || crate::task_stack::in_use_count() != stacks_before
    {
        return false;
    }
    drop(scheduler);

    // Reuse the reclaimed slot, then prove the stale generation cannot wake
    // or otherwise mutate the replacement task through the public API.
    unsafe { RUNTIME_CREATE_TASK_PHASE = 0; }
    let replacement = match create_task(runtime_created_task_entry) {
        // The scheduler allocates the first Empty slot. Requiring the same
        // slot proves that the new ID differs specifically by generation,
        // rather than merely referring to an unrelated task-table entry.
        Ok(id) if id != task && id.shares_slot_with(task) => id,
        _ => return false,
    };
    // A newly published task must request scheduling. Clear that expected
    // notification before checking that a stale ID cannot create another.
    if !crate::scheduler::take_reschedule_request()
        || crate::scheduler::reschedule_pending()
        || wake_task(task)
        || crate::scheduler::reschedule_pending()
    {
        return false;
    }
    {
        let mut scheduler = SCHEDULER.lock();
        // A stale generation must not resolve to the replacement slot through
        // any task-inspection API, nor may it reap the replacement record.
        if scheduler.state(task).is_some()
            || scheduler.context(task).is_some()
            || scheduler.stack_bounds(task).is_some()
            || unsafe { scheduler.reap_exited(task) }.is_ok()
            || scheduler.state(replacement) != Some(crate::scheduler::TaskState::Ready)
            || !scheduler.saved_stack_is_valid(replacement)
            || !scheduler.invariants_hold()
        {
            return false;
        }
    }
    if !dispatch_task(replacement, unsafe { &mut BOOTSTRAP_ESP }) {
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    let replacement_completed = unsafe { RUNTIME_CREATE_TASK_PHASE == 1 }
        && scheduler.current().is_none()
        && scheduler.state(replacement) == Some(crate::scheduler::TaskState::Exited)
        && scheduler.invariants_hold();
    if !replacement_completed || unsafe { scheduler.reap_exited(replacement) }.is_err() {
        return false;
    }
    scheduler.state(replacement).is_none()
        && scheduler.invariants_hold()
        && crate::task_stack::in_use_count() == stacks_before
}

extern "C" fn runtime_created_task_entry() {
    unsafe { RUNTIME_CREATE_TASK_PHASE = 1; }
}

/// Publish a blocked task as Ready without switching stacks.
///
/// This is suitable for a task or ordinary IRQ wake source: the scheduler
/// lock protects the state transition and `Scheduler::wake` raises the
/// coalesced reschedule request. The actual context handoff remains deferred
/// to a task/idle safe point; this function never switches from IRQ context.
pub fn wake_task(id: crate::scheduler::TaskId) -> bool {
    let mut scheduler = SCHEDULER.lock();
    let woke = scheduler.wake(id);
    woke && scheduler.invariants_hold()
}

#[inline]
fn task_context_allowed() -> bool {
    !context::InterruptHandlerGuard::is_active()
}

/// The idle safe point is called only after the IRQ return path, with IF clear.
/// Keep the handler-state and architectural interrupt-state requirements in
/// one pure predicate so the entry contract can be checked at compile time.
const fn idle_safe_point_entry_state_valid(handler_active: bool, eflags: u32) -> bool {
    !handler_active && eflags & (1 << 9) == 0
}

const _: [(); 1] = [(); idle_safe_point_entry_state_valid(false, 0x0000_0002) as usize];
const _: [(); 0] = [(); idle_safe_point_entry_state_valid(true, 0x0000_0002) as usize];
const _: [(); 0] = [(); idle_safe_point_entry_state_valid(false, 0x0000_0202) as usize];

#[inline]
fn idle_safe_point_context_allowed() -> bool {
    idle_safe_point_entry_state_valid(
        context::InterruptHandlerGuard::is_active(),
        context::capture_eflags(),
    )
}

/// Sleep the current task for a relative number of PIT ticks.
///
/// The delay must be nonzero and no greater than i32::MAX ticks, keeping the
/// wrapping deadline unambiguous. PIT channel 0 must be configured and IRQ0
/// must be unmasked; otherwise the tick counter cannot advance and the request is rejected.
/// The current tick snapshot and deadline are captured under the scheduler lock,
/// so callers do not need a racy two-step read/compute sequence. Returns false
/// if the clock is unavailable or no task can safely block.
pub fn sleep_current_for_ticks(duration_ticks: u32) -> bool {
    if !task_context_allowed() || duration_ticks == 0 {
        return false;
    }
    let scheduler = SCHEDULER.lock();
    if !pit_tick_source_is_ready() {
        return false;
    }
    let now = crate::arch::pit::monotonic_ticks();
    let deadline = match crate::arch::pit::deadline_after(now, duration_ticks) {
        Some(deadline) => deadline,
        None => return false,
    };
    sleep_current_until_tick_locked(scheduler, now, deadline)
}

/// Sleep the current task for at least the requested PIT duration.
///
/// Both unit-specific entry points use one monotonic tick snapshot. The current
/// task becomes Blocked and execution moves to another Ready task or the idle
/// stack. Its live ESP is captured by the architecture switch with interrupts
/// disabled. Returns false if PIT timing is unavailable, the duration is zero/
/// ambiguous, or there is no safe successor/idle context to run.
pub fn sleep_current_for_microseconds(duration_us: u64) -> bool {
    sleep_current_for_duration(duration_us, false)
}

/// Sleep the current task for at least the requested number of milliseconds.
///
/// Milliseconds are converted with checked arithmetic and then use the same
/// upward-rounded PIT tick conversion as the microsecond API.
pub fn sleep_current_for_milliseconds(duration_ms: u64) -> bool {
    let Some(duration_us) = duration_ms.checked_mul(1_000) else {
        return false;
    };
    sleep_current_for_microseconds(duration_us)
}

/// Sleep the current task for at least the requested number of nanoseconds.
/// Positive sub-tick durations are rounded up by the PIT converter, never down.
pub fn sleep_current_for_nanoseconds(duration_ns: u64) -> bool {
    sleep_current_for_duration(duration_ns, true)
}

fn sleep_current_for_duration(duration: u64, nanoseconds: bool) -> bool {
    if !task_context_allowed() || duration == 0 {
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    if !pit_tick_source_is_ready() {
        return false;
    }
    // Use one tick snapshot for both deadline construction and validation so
    // lock acquisition latency cannot turn a valid short sleep into a past one.
    let now = crate::arch::pit::monotonic_ticks();
    let divisor = match crate::arch::pit::configured_divisor() {
        Some(divisor) => divisor,
        None => return false,
    };
    let deadline = match if nanoseconds {
        crate::arch::pit::deadline_after_nanoseconds(now, duration, divisor)
    } else {
        crate::arch::pit::deadline_after_microseconds(now, duration, divisor)
    } {
        Some(deadline) if deadline != now => deadline,
        _ => return false,
    };
    sleep_current_until_tick_locked(scheduler, now, deadline)
}

/// Sleep the current task until an absolute, wrapping PIT tick deadline.
///
/// The deadline must be strictly in the future and no more than i32::MAX
/// ticks ahead of the current monotonic snapshot. PIT channel 0 must already be
/// configured and IRQ0 unmasked so the deadline can actually expire. As with duration-based sleep,
/// the context switch occurs with local interrupts disabled and is deferred to
/// a task/idle scheduling boundary. Returns false when the clock is unavailable,
/// the deadline is invalid, or no current task can safely block.
pub fn sleep_current_until_tick(deadline: u32) -> bool {
    if !task_context_allowed() {
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    if !pit_tick_source_is_ready() {
        return false;
    }
    let now = crate::arch::pit::monotonic_ticks();
    sleep_current_until_tick_locked(scheduler, now, deadline)
}

/// Resolve a safe idle stack target for a task that has just blocked.
///
/// If idle is already executing, the task must resume that live idle context
/// at its saved ESP; planning a fresh idle dispatch is invalid in that state.
/// A dormant idle context still uses the normal plan/commit transition.
fn prepare_idle_handoff_target(
    scheduler: &mut crate::scheduler::Scheduler,
) -> Option<(u32, u32, u32)> {
    let idle = scheduler.idle_context()?;
    let (stack_bottom, stack_top) = idle.stack_bounds();
    // The idle stack starts with a strict trampoline frame, but after its first
    // dispatch the saved ESP points at a live cooperative continuation inside
    // lionos_idle_safe_point. Validate the generic switch frame in either case;
    // requiring the original idle trampoline here rejects a valid resumed frame.
    if !unsafe {
        context::saved_context_frame_pointer_valid(idle.saved_esp(), stack_bottom, stack_top)
    } {
        return None;
    }

    let idle_saved_esp = if scheduler.idle_is_running() {
        let saved_esp_ptr = scheduler.current_execution_saved_esp_ptr()?;
        let saved_esp = unsafe { core::ptr::read_volatile(saved_esp_ptr) };
        if saved_esp != idle.saved_esp() {
            return None;
        }
        saved_esp
    } else {
        let plan = scheduler.plan_idle_dispatch().ok()?;
        scheduler.commit_idle_dispatch_plan(plan).ok()?
    };
    let idle = scheduler.idle_context()?;
    let (bottom, top) = idle.stack_bounds();
    Some((idle_saved_esp, bottom, top))
}

/// Shared locked implementation for duration- and absolute-deadline sleep APIs.
fn sleep_current_until_tick_locked(
    mut scheduler: crate::sync::IrqSpinLockGuard<'_, crate::scheduler::Scheduler>,
    now: u32,
    deadline: u32,
) -> bool {
    // Capture the current task's ESP slot before Blocked clears current.
    let blocked_saved_esp = match scheduler.current_saved_esp_ptr() {
        Some(pointer) => pointer,
        None => return false,
    };
    let blocked = match scheduler.block_current_until(now, deadline) {
        Ok(id) => id,
        Err(_) => return false,
    };
    match scheduler.plan_next_runnable() {
        Ok(plan) => {
            let next_saved_esp = plan.saved_esp();
            if scheduler.commit_dispatch_plan(plan).is_err() {
                halt_forever();
            }
            let next = plan.task();
            let (bottom, top) = scheduler.stack_bounds(next).unwrap_or_else(|| halt_forever());
            let next_handle = scheduler.stack_handle(next).unwrap_or_else(|| halt_forever());
            let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
            unsafe {
                context::switch_task_stack(&mut *blocked_saved_esp, next_saved_esp, bottom, top, next_handle, flags);
            }
            true
        }
        Err(crate::scheduler::SchedulerError::NoRunnableTask) => {
            if scheduler.idle_context().is_some() {
                let (idle_esp, bottom, top) =
                    match prepare_idle_handoff_target(&mut scheduler) {
                        Some(target) => target,
                        None => halt_forever(),
                    };
                let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
                unsafe {
                    context::switch_stack(&mut *blocked_saved_esp, idle_esp, bottom, top, flags);
                }
                true
            } else {
                // No context can make progress. Undo the timed block so this
                // API cannot strand the only runnable task.
                if !scheduler.wake(blocked) {
                    halt_forever();
                }
                crate::scheduler::take_reschedule_request();
                let plan = match scheduler.plan_next_runnable() {
                    Ok(plan) if plan.task() == blocked => plan,
                    _ => halt_forever(),
                };
                if scheduler.commit_dispatch_plan(plan) != Ok(blocked) {
                    halt_forever();
                }
                false
            }
        }
        Err(_) => halt_forever(),
    }
}

/// Voluntarily yield the current task and hand execution to the next runnable task or idle.
///
/// Unlike `reschedule_if_requested`, this operation does not require a pending
/// timer/IRQ notification. It hands off through the architecture context switch
/// and returns only when this task is scheduled again. With no competing Ready
/// task it is a strict no-op.
pub fn yield_current_and_schedule() -> bool {
    if !task_context_allowed() {
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    let current = match scheduler.current() {
        Some(id) => id,
        None => return false,
    };
    let current_saved_esp = match scheduler.current_saved_esp_ptr() {
        Some(pointer) => pointer,
        None => halt_forever(),
    };
    if !scheduler.yield_current() {
        halt_forever();
    }
    let plan = match scheduler.plan_next_runnable() {
        Ok(plan) => plan,
        Err(_) => halt_forever(),
    };
    let next = plan.task();
    let next_saved_esp = plan.saved_esp();
    if scheduler.commit_dispatch_plan(plan) != Ok(next) {
        halt_forever();
    }
    if next == current {
        drop(scheduler);
        return false;
    }
    let (next_bottom, next_top) = scheduler.stack_bounds(next).unwrap_or_else(|| halt_forever());
    let next_handle = scheduler.stack_handle(next).unwrap_or_else(|| halt_forever());
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe { context::switch_task_stack(&mut *current_saved_esp, next_saved_esp, next_bottom, next_top, next_handle, flags); }
    true
}

/// Block the current task and hand execution to another runnable task or idle.
///
/// The current task's saved-ESP slot is captured before its state transition;
/// the architecture switch fills that slot with the final live stack pointer.
/// If no successor exists and no idle context is registered, the operation is
/// rolled back by waking the same task, so the caller never strands the CPU.
pub fn block_current_and_schedule() -> bool {
    if !task_context_allowed() {
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    let blocked = match scheduler.current() {
        Some(id) => id,
        None => return false,
    };
    let blocked_saved_esp = match scheduler.current_saved_esp_ptr() {
        Some(pointer) => pointer,
        None => halt_forever(),
    };
    if !scheduler.block_current() {
        halt_forever();
    }

    match scheduler.plan_next_runnable() {
        Ok(plan) => {
            let next_saved_esp = plan.saved_esp();
            if scheduler.commit_dispatch_plan(plan).is_err() {
                halt_forever();
            }
            let next_id = plan.task();
            let (next_bottom, next_top) = scheduler.stack_bounds(next_id).unwrap_or_else(|| halt_forever());
            let next_handle = scheduler.stack_handle(next_id).unwrap_or_else(|| halt_forever());
            let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
            unsafe { context::switch_task_stack(&mut *blocked_saved_esp, next_saved_esp, next_bottom, next_top, next_handle, flags); }
            true
        }
        Err(crate::scheduler::SchedulerError::NoRunnableTask) => {
            if scheduler.idle_context().is_some() {
                let (idle_saved_esp, idle_bottom, idle_top) =
                    match prepare_idle_handoff_target(&mut scheduler) {
                        Some(target) => target,
                        None => halt_forever(),
                    };
                let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
                unsafe { context::switch_stack(&mut *blocked_saved_esp, idle_saved_esp, idle_bottom, idle_top, flags); }
                true
            } else {
                // There is nowhere safe to hand off. Restore the task to Ready
                // and immediately recommit it as Running without changing stacks.
                if !scheduler.wake(blocked) {
                    halt_forever();
                }
                crate::scheduler::take_reschedule_request();
                let plan = match scheduler.plan_next_runnable() {
                    Ok(plan) if plan.task() == blocked => plan,
                    _ => halt_forever(),
                };
                if scheduler.commit_dispatch_plan(plan) != Ok(blocked) {
                    halt_forever();
                }
                false
            }
        }
        Err(_) => halt_forever(),
    }
}

/// Consume a deferred reschedule request at a task safe point.
///
/// The current task is made Ready while its saved-ESP slot remains stable.
/// A successor is committed under the IRQ-safe scheduler lock, then the
/// architecture switch saves this task's live ESP before loading the successor.
/// No stack switch is ever attempted from an interrupt handler.
pub fn reschedule_if_requested() -> bool {
    // This is a post-interrupt safe point, never an IRQ-handler operation.
    // Reject before taking the scheduler lock or consuming the coalesced request.
    if !task_context_allowed() {
        return false;
    }
    let mut scheduler = SCHEDULER.lock();
    // Expire timed blocks only at a scheduler-safe point, never from IRQ0.
    // The timer handler publishes ticks and a deferred request; this path
    // performs the bounded scheduler-state transition after IRQ return.
    if scheduler.wake_expired(crate::arch::pit::monotonic_ticks()).is_err() {
        halt_forever();
    }
    let current = match scheduler.current() {
        Some(id) => id,
        None => return false,
    };
    if !crate::scheduler::take_reschedule_request() {
        return false;
    }
    let current_saved_esp = match scheduler.current_saved_esp_ptr() {
        Some(pointer) => pointer,
        None => halt_forever(),
    };
    if !scheduler.yield_current() {
        halt_forever();
    }
    let plan = match scheduler.plan_next_runnable() {
        Ok(plan) => plan,
        // The current task was just made Ready and its previously validated
        // saved frame remains available, so no successor is an invariant fault.
        Err(_) => halt_forever(),
    };
    let next = plan.task();
    let next_saved_esp = plan.saved_esp();
    if scheduler.commit_dispatch_plan(plan) != Ok(next) {
        halt_forever();
    }
    if next == current {
        drop(scheduler);
        return false;
    }
    let (next_bottom, next_top) = scheduler.stack_bounds(next).unwrap_or_else(|| halt_forever());
    let next_handle = scheduler.stack_handle(next).unwrap_or_else(|| halt_forever());
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe { context::switch_task_stack(&mut *current_saved_esp, next_saved_esp, next_bottom, next_top, next_handle, flags); }
    true
}

/// Commit and perform one checked task-to-architecture handoff.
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
        crate::serial_write("[FAIL] Runtime dispatch rejected invalid scheduler invariants\n");
        return false;
    }
    let plan = match scheduler.plan_next_runnable() {
        Ok(plan) if plan.task() == expected => plan,
        Ok(_) => {
            crate::serial_write("[FAIL] Runtime dispatch selected a task other than the expected round-robin task\n");
            return false;
        }
        Err(_) => {
            crate::serial_write("[FAIL] Runtime dispatch could not plan the next runnable task\n");
            return false;
        }
    };
    let next_saved_esp = plan.saved_esp();
    if scheduler.commit_dispatch_plan(plan) != Ok(expected) {
        crate::serial_write("[FAIL] Runtime dispatch plan became invalid before commit\n");
        return false;
    }
    let (next_bottom, next_top) = scheduler.stack_bounds(expected).unwrap_or_else(|| halt_forever());
    let next_handle = scheduler.stack_handle(expected).unwrap_or_else(|| halt_forever());
    let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
    unsafe { context::switch_task_stack(current_saved_esp, next_saved_esp, next_bottom, next_top, next_handle, flags); }
    true
}

extern "C" fn task_a_entry() {
    // A safe point with no pending work must be a strict no-op.
    if reschedule_if_requested() {
        halt_forever();
    }
    if !yield_current_and_schedule() {
        halt_forever();
    }
    unsafe { TASK_A_PHASE = 1; }
    if !yield_to_bootstrap(unsafe { &mut TASK_A_ESP }) {
        halt_forever();
    }
    unsafe { TASK_A_PHASE = 2; }
    // Exercise the explicit task-exit API rather than relying on the return
    // trampoline for this task's final lifecycle transition.
    exit_current_and_schedule();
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

/// Explicitly terminate the currently running task and transfer control to a safe stack.
///
/// The task is marked Exited before switching away, but its stack remains
/// allocated until the idle/bootstrap reaper runs after the handoff completes.
/// This function never returns to the terminating task.
pub fn exit_current_and_schedule() -> ! {
    if !task_context_allowed() {
        halt_forever();
    }
    let trace_idle_return = unsafe { IDLE_RUNTIME_TASK_PHASE == 1 };
    if trace_idle_return {
        crate::serial_write("[TRACE] task-return: entered scheduler exit path\n");
    }
    let mut scheduler = SCHEDULER.lock();
    let saved_esp = match scheduler.current_saved_esp_ptr() {
        Some(pointer) => pointer,
        None => {
            if trace_idle_return {
                crate::serial_write("[FAIL] task-return: active task has no saved ESP slot\n");
            }
            halt_forever()
        },
    };

    if scheduler.idle_context().is_some() && !scheduler.idle_is_running() {
        let idle_esp = match scheduler.exit_current_to_idle() {
            Ok(esp) => esp,
            Err(_) => {
                if trace_idle_return {
                    crate::serial_write("[FAIL] task-return: scheduler rejected task-to-idle transition\n");
                }
                halt_forever()
            },
        };
        // The idle safe point reaps this task after the switch has completed,
        // then dispatches another Ready task if one remains.
        crate::scheduler::request_reschedule();
        let idle = scheduler.idle_context().unwrap_or_else(|| halt_forever());
        let (idle_bottom, idle_top) = idle.stack_bounds();
        let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
        if trace_idle_return {
            crate::serial_write("[TRACE] task-return: switching from task stack to idle stack\n");
        }
        unsafe { context::switch_stack(&mut *saved_esp, idle_esp, idle_bottom, idle_top, flags); }
    } else {
        if !scheduler.exit_current() {
            halt_forever();
        }
        let flags = unsafe { scheduler.unlock_keep_irqs_disabled() };
        unsafe { switch_to_bootstrap(&mut *saved_esp, flags); }
    }

    halt_forever()
}

/// Non-returning Rust half of the architecture task-return trampoline.
///
/// Returning from a task entry uses the same lifecycle path as an explicit
/// task exit, so stack retirement and reaping rules cannot diverge.
#[no_mangle]
pub extern "C" fn lionos_task_returned() -> ! {
    exit_current_and_schedule()
}

fn halt_forever() -> ! {
    loop {
        unsafe {
            core::arch::asm!("cli", "hlt", options(nomem, nostack));
        }
    }
}
