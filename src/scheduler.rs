//! Allocation-free scheduler state core. CPU context switching is provided
//! by the architecture layer; this module validates and stores saved stacks.

use crate::sync::{IrqSpinLock, IrqSpinLockGuard};
use core::sync::atomic::{AtomicBool, Ordering};

/// Coalesced deferred-reschedule signal shared by timer IRQ and scheduler safe points.
/// Setting this flag never performs a context switch from interrupt context.
static RESCHEDULE_PENDING: AtomicBool = AtomicBool::new(false);

/// Request rescheduling from an interrupt or other asynchronous event.
#[inline]
pub fn request_reschedule() {
    RESCHEDULE_PENDING.store(true, Ordering::Release);
}

/// Consume one deferred reschedule request at a scheduler-safe point.
#[inline]
pub fn take_reschedule_request() -> bool {
    RESCHEDULE_PENDING.swap(false, Ordering::AcqRel)
}

/// Observe whether a deferred reschedule request is waiting.
#[inline]
pub fn reschedule_pending() -> bool {
    RESCHEDULE_PENDING.load(Ordering::Acquire)
}

pub const MAX_TASKS: usize = 16;

// TaskId stores its slot in u8 and scheduler selection assumes a non-empty
// table. Keep the table capacity representable before any slot index is cast.
const _: [(); 1] = [(); (MAX_TASKS > 0 && MAX_TASKS <= (u8::MAX as usize + 1)) as usize];

/// Validate a kernel stack interval before it can become scheduler-owned.
/// A zero base is rejected so the null page can never be registered as a
/// task or idle stack, even if a caller supplies otherwise aligned bounds.
const fn kernel_stack_bounds_valid(bottom: u32, top: u32) -> bool {
    bottom != 0
        && bottom < top
        && (bottom | top) & 0xF == 0
        && top - bottom >= 256
}

const _: [(); 1] = [(); kernel_stack_bounds_valid(0x1000, 0x2000) as usize];
const _: [(); 0] = [(); kernel_stack_bounds_valid(0, 0x1000) as usize];
const _: [(); 0] = [(); kernel_stack_bounds_valid(0x1001, 0x2000) as usize];
const _: [(); 0] = [(); kernel_stack_bounds_valid(0x1000, 0x1000) as usize];
const _: [(); 0] = [(); kernel_stack_bounds_valid(0x1000, 0x10F0) as usize];

/// Return whether two half-open kernel-stack intervals share any address.
///
/// Callers validate non-empty, representable bounds before using this helper.
/// Adjacent intervals are intentionally disjoint: the upper endpoint is not
/// part of either interval.
const fn stack_ranges_overlap(first_bottom: u32, first_top: u32, second_bottom: u32, second_top: u32) -> bool {
    first_bottom < second_top && second_bottom < first_top
}

const _: [(); 1] = [(); stack_ranges_overlap(0x1000, 0x2000, 0x1800, 0x2800) as usize];
const _: [(); 1] = [(); stack_ranges_overlap(0x1000, 0x3000, 0x1800, 0x2000) as usize];
const _: [(); 1] = [(); stack_ranges_overlap(0x1000, 0x2000, 0x1000, 0x2000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x1000, 0x2000, 0x2000, 0x3000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x2000, 0x3000, 0x1000, 0x2000) as usize];
const _: [(); 0] = [(); stack_ranges_overlap(0x1000, 0x2000, 0x3000, 0x4000) as usize];
pub const INITIAL_CONTEXT_BYTES: u32 = core::mem::size_of::<crate::arch::context::InitialStackFrame>() as u32;

/// EFLAGS states unsupported by the current ring-0 cooperative switch ABI.
///
/// This is intentionally stricter than an interrupt return frame: cooperative
/// switches resume at Rust ABI-safe points, so DF must be clear. An IRQ frame
/// may capture DF=1 mid-instruction; its assembly entry clears DF for Rust and
/// IRETD restores the original interrupted state.
const TASK_CONTEXT_EFLAGS_FORBIDDEN: u32 =
    crate::arch::context::COOPERATIVE_EFLAGS_FORBIDDEN;

const fn task_context_eflags_valid(eflags: u32) -> bool {
    crate::arch::context::cooperative_eflags_valid(eflags)
}

const fn idle_context_eflags_valid(eflags: u32) -> bool {
    task_context_eflags_valid(eflags) && eflags & 0x200 != 0
}

const _: [(); 1] = [(); task_context_eflags_valid(0x2) as usize];
const _: [(); 1] = [(); task_context_eflags_valid(0x202) as usize];
const _: [(); 1] = [(); task_context_eflags_valid(0x8D7) as usize];
const _: [(); 0] = [(); task_context_eflags_valid(0) as usize];
const _: [(); 0] = [(); task_context_eflags_valid(0x102) as usize];
const _: [(); 0] = [(); task_context_eflags_valid(0x402) as usize];
const _: [(); 0] = [(); task_context_eflags_valid(0x2002) as usize];
const _: [(); 0] = [(); task_context_eflags_valid(0x4002) as usize];
const _: [(); 0] = [(); task_context_eflags_valid(0x10002) as usize];
// Pin every ABI-forbidden EFLAGS bit independently so mask regressions fail
// during compilation rather than only when a malformed context is exercised.
const _: [(); 0] = [(); task_context_eflags_valid(0x102) as usize]; // TF
const _: [(); 0] = [(); task_context_eflags_valid(0x402) as usize]; // DF
const _: [(); 0] = [(); task_context_eflags_valid(0x10002) as usize]; // RF
const _: [(); 0] = [(); task_context_eflags_valid(0x40002) as usize]; // AC
const _: [(); 0] = [(); task_context_eflags_valid(0x80002) as usize]; // VIF
const _: [(); 0] = [(); task_context_eflags_valid(0x100002) as usize]; // VIP
const _: [(); 0] = [(); idle_context_eflags_valid(0x2) as usize];
const _: [(); 1] = [(); idle_context_eflags_valid(0x202) as usize];

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TaskId {
    slot: u8,
    generation: u64,
}

impl TaskId {
    /// Return whether two opaque task IDs refer to the same scheduler slot.
    /// Generation equality must still be checked separately when identity matters.
    #[inline]
    pub const fn shares_slot_with(self, other: Self) -> bool {
        self.slot == other.slot
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TaskState {
    Empty = 0,
    Ready = 1,
    Running = 2,
    Blocked = 3,
    Exited = 4,
}

/// Scheduler metadata for a task.
///
/// `esp` points to the architecture-owned saved frame in the task's stack.
/// The remaining fields are logical/debug metadata; they are not a packed
/// mirror of the memory layout consumed by the assembly context-switch ABI.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct TaskContext {
    /// Saved stack pointer; points to the six-word i686 switch frame.
    pub esp: u32,
    pub eip: u32,
    pub ebx: u32,
    pub esi: u32,
    pub edi: u32,
    pub ebp: u32,
    pub eflags: u32,
}

impl TaskContext {
    const EMPTY: Self = Self {
        esp: 0, eip: 0, ebx: 0, esi: 0, edi: 0, ebp: 0, eflags: 0x2,
    };
}

#[derive(Clone, Copy)]
struct TaskSlot {
    generation: u64,
    state: TaskState,
    context: TaskContext,
    stack_bottom: u32,
    stack_top: u32,
    stack_handle: Option<crate::task_stack::StackHandle>,
    /// Redundant ownership tag detects accidental loss of a pool handle.
    /// Caller-owned stacks keep this false; pool-backed tasks require Some(handle).
    stack_pool_owned: bool,
    /// Optional wrapping PIT deadline for a timed Blocked task.
    wake_deadline: Option<u32>,
}

impl TaskSlot {
    const EMPTY: Self = Self {
        generation: 0,
        state: TaskState::Empty,
        context: TaskContext::EMPTY,
        stack_bottom: 0,
        stack_top: 0,
        stack_handle: None,
        stack_pool_owned: false,
        wake_deadline: None,
    };
}

/// Identity of the execution context that currently owns the CPU stack.
///
/// A pool-backed task carries its generation-checked StackHandle alongside its
/// scheduler TaskId. The identity is only a snapshot: consumers retaining it
/// beyond the current locked observation must revalidate it before use.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActiveStackOwner {
    Task {
        id: TaskId,
        stack_handle: Option<crate::task_stack::StackHandle>,
    },
    Idle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SchedulerError {
    InvalidEntry,
    InvalidStack,
    CapacityExhausted,
    StackOverlap,
    GenerationExhausted,
    InvalidTask,
    InvalidTransition,
    NoRunnableTask,
    CurrentTaskActive,
    StackReleaseFailed,
}

/// Immutable, revalidated proposal for the next runnable task.
///
/// Planning does not mutate scheduler state. Commit must occur while holding
/// the scheduler lock and rechecks the cursor, task generation, state and
/// saved frame before marking the task Running.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DispatchPlan {
    task: TaskId,
    saved_esp: u32,
    eflags: u32,
    expected_cursor: usize,
    expected_idle_running: bool,
    /// Address identity prevents a valid proposal from another Scheduler
    /// instance with coincidentally matching task IDs and metadata.
    expected_scheduler: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct IdleDispatchPlan {
    saved_esp: u32,
    eflags: u32,
    stack_bottom: u32,
    stack_top: u32,
    /// Prevents committing an otherwise identical plan on another scheduler.
    expected_scheduler: usize,
    /// Invalidates plans across idle-stack unregister/re-register cycles.
    expected_idle_generation: u64,
}

impl IdleDispatchPlan {
    pub fn saved_esp(&self) -> u32 { self.saved_esp }
    pub fn eflags(&self) -> u32 { self.eflags }
}

impl DispatchPlan {
    pub fn task(&self) -> TaskId { self.task }
    pub fn saved_esp(&self) -> u32 { self.saved_esp }
    pub fn eflags(&self) -> u32 { self.eflags }
}

/// Dedicated idle execution context, kept outside the ordinary task table.
///
/// Registration validates address ownership and the interrupt-enabled
/// EFLAGS contract. The caller must have already constructed the six-word
/// architecture frame in the supplied stack; this type does not create or
/// dispatch the idle context.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct IdleContext {
    saved_esp: u32,
    stack_bottom: u32,
    stack_top: u32,
    eflags: u32,
}

impl IdleContext {
    pub fn saved_esp(&self) -> u32 { self.saved_esp }
    pub fn stack_bounds(&self) -> (u32, u32) {
        (self.stack_bottom, self.stack_top)
    }
    pub fn eflags(&self) -> u32 { self.eflags }
}

/// Exclusive boot-time workspace for block/wake scheduler self-tests.
/// Keeping the fixed-capacity scheduler in BSS avoids consuming the already
/// heavily-used bootstrap stack while the kernel runs its early self-test suite.
static mut BLOCK_WAKE_TEST_SCHEDULER: Scheduler = Scheduler::new();

pub struct Scheduler {
    slots: [TaskSlot; MAX_TASKS],
    cursor: usize,
    current: Option<TaskId>,
    next_generation: u64,
    // Preserve each slot's last issued TaskId generation after reaping. Without
    // this history, a corrupted allocator rollback could recreate a stale ID.
    generation_history: [u64; MAX_TASKS],
    // Distinguish a never-used slot from corruption that erases a retired
    // slot's generation history back to the zero sentinel.
    generation_issued: [bool; MAX_TASKS],
    idle_context: Option<IdleContext>,
    idle_running: bool,
    // Monotonic identity for each successfully registered idle-stack lifetime.
    idle_generation: u64,
}

impl Scheduler {
    pub const fn new() -> Self {
        Self {
            slots: [TaskSlot::EMPTY; MAX_TASKS],
            cursor: 0,
            current: None,
            next_generation: 1,
            generation_history: [0; MAX_TASKS],
            generation_issued: [false; MAX_TASKS],
            idle_context: None,
            idle_running: false,
            idle_generation: 0,
        }
    }

    /// Register the dedicated idle stack and its already-built switch frame.
    ///
    /// The idle frame must resume an architecture idle loop that enables
    /// interrupts before halting. IF and the reserved EFLAGS bit must be set;
    /// DF, IOPL, NT and VM must be clear.
    ///
    /// # Safety
    /// The complete stack interval must be mapped, writable kernel memory,
    /// exclusively owned by the idle context, and the six-word frame at
    /// saved_esp must already be initialized and valid for the i686 switch
    /// ABI. The entry code must be a valid non-returning idle loop.
    pub unsafe fn register_idle_context(
        &mut self,
        stack_bottom: u32,
        stack_top: u32,
        saved_esp: u32,
        eflags: u32,
    ) -> Result<(), SchedulerError> {
        // Do not register an idle stack into a scheduler whose existing task
        // or stack-pool ownership graph is already inconsistent.
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        if self.current.is_some() || self.idle_running {
            return Err(SchedulerError::CurrentTaskActive);
        }
        if self.idle_context.is_some() {
            return Err(SchedulerError::InvalidTransition);
        }
        if !kernel_stack_bounds_valid(stack_bottom, stack_top)
            || saved_esp & 0x3 != 0
            || saved_esp.checked_add(INITIAL_CONTEXT_BYTES)
                .map_or(true, |end| saved_esp < stack_bottom || end > stack_top)
            || !idle_context_eflags_valid(eflags)
        {
            return Err(SchedulerError::InvalidStack);
        }
        if self.slots.iter().any(|slot| {
            slot.state != TaskState::Empty
                && stack_ranges_overlap(stack_bottom, stack_top, slot.stack_bottom, slot.stack_top)
        }) || self.idle_context.map_or(false, |idle| {
            stack_ranges_overlap(stack_bottom, stack_top, idle.stack_bottom, idle.stack_top)
        }) {
            return Err(SchedulerError::StackOverlap);
        }

        let next_idle_generation = self.idle_generation
            .checked_add(1)
            .ok_or(SchedulerError::GenerationExhausted)?;
        self.idle_context = Some(IdleContext {
            saved_esp,
            stack_bottom,
            stack_top,
            eflags,
        });
        self.idle_generation = next_idle_generation;
        Ok(())
    }

    /// Return the registered idle context metadata, if one is configured.
    pub fn idle_context(&self) -> Option<IdleContext> {
        self.idle_context
    }

    /// Logical scheduler state only; this does not prove a CPU stack switch.
    pub fn idle_is_running(&self) -> bool { self.idle_running }

    /// Plan idle fallback only when no prepared task is runnable.
    pub fn plan_idle_dispatch(&self) -> Result<IdleDispatchPlan, SchedulerError> {
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        if self.current.is_some() || self.idle_running {
            return Err(SchedulerError::CurrentTaskActive);
        }
        let idle = self.idle_context.ok_or(SchedulerError::InvalidTransition)?;
        if self.has_runnable_task() { return Err(SchedulerError::InvalidTransition); }
        Ok(IdleDispatchPlan {
            saved_esp: idle.saved_esp, eflags: idle.eflags,
            stack_bottom: idle.stack_bottom, stack_top: idle.stack_top,
            expected_scheduler: self as *const Self as usize,
            expected_idle_generation: self.idle_generation,
        })
    }

    /// Revalidate and commit idle fallback metadata. Call under SchedulerLock.
    /// This does not execute the architecture stack handoff.
    pub fn commit_idle_dispatch_plan(&mut self, plan: IdleDispatchPlan) -> Result<u32, SchedulerError> {
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        if self.current.is_some() || self.idle_running {
            return Err(SchedulerError::CurrentTaskActive);
        }
        if self as *const Self as usize != plan.expected_scheduler
            || self.idle_generation != plan.expected_idle_generation
        {
            return Err(SchedulerError::InvalidTransition);
        }
        let idle = self.idle_context.ok_or(SchedulerError::InvalidTransition)?;
        if idle.saved_esp != plan.saved_esp || idle.eflags != plan.eflags
            || idle.stack_bottom != plan.stack_bottom || idle.stack_top != plan.stack_top
            || !Self::idle_frame_is_valid(&idle) || self.has_runnable_task() {
            return Err(SchedulerError::InvalidTransition);
        }
        self.idle_running = true;
        Ok(idle.saved_esp)
    }

    fn has_runnable_task(&self) -> bool {
        self.slots.iter().any(|slot| slot.state == TaskState::Ready
            && Self::stack_frame_is_valid(slot, slot.context.esp))
    }

    fn idle_frame_is_valid(idle: &IdleContext) -> bool {
        kernel_stack_bounds_valid(idle.stack_bottom, idle.stack_top)
            && idle.saved_esp != 0
            && idle.saved_esp & 0x3 == 0
            && idle.saved_esp.checked_add(INITIAL_CONTEXT_BYTES)
                .map_or(false, |end| idle.saved_esp >= idle.stack_bottom && end <= idle.stack_top)
            && idle_context_eflags_valid(idle.eflags)
    }

    /// Register a task with caller-owned, 16-byte-aligned stack bounds.
    /// No memory is allocated or touched by this method.
    pub fn create_task(
        &mut self,
        entry: u32,
        stack_bottom: u32,
        stack_top: u32,
    ) -> Result<TaskId, SchedulerError> {
        // Do not publish another task on top of inconsistent scheduler state.
        // This also validates existing pool-backed stack handles before any
        // slot or generation metadata is changed.
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        if entry == 0 {
            return Err(SchedulerError::InvalidEntry);
        }
        if !kernel_stack_bounds_valid(stack_bottom, stack_top) {
            return Err(SchedulerError::InvalidStack);
        }

        // Exited tasks retain ownership until execution has moved to another
        // stack and an explicit reap occurs. State transition alone does not
        // prove that the CPU has stopped using the old stack.
        if self.slots.iter().any(|slot| {
            slot.state != TaskState::Empty
                && stack_ranges_overlap(stack_bottom, stack_top, slot.stack_bottom, slot.stack_top)
        }) || self.idle_context.map_or(false, |idle| {
            stack_ranges_overlap(stack_bottom, stack_top, idle.stack_bottom, idle.stack_top)
        }) {
            return Err(SchedulerError::StackOverlap);
        }

        let index = self.slots.iter().position(|slot| {
            slot.state == TaskState::Empty
        }).ok_or(SchedulerError::CapacityExhausted)?;

        let generation = self.next_generation;
        let next_generation = generation.checked_add(1)
            .ok_or(SchedulerError::GenerationExhausted)?;
        self.next_generation = next_generation;
        self.generation_history[index] = generation;
        self.generation_issued[index] = true;

        let id = TaskId { slot: index as u8, generation };
        self.slots[index] = TaskSlot {
            generation,
            state: TaskState::Ready,
            context: TaskContext {
                esp: 0,
                eip: entry,
                eflags: 0x2,
                ..TaskContext::EMPTY
            },
            stack_bottom,
            stack_top,
            stack_handle: None,
            stack_pool_owned: false,
            wake_deadline: None,
        };
        Ok(id)
    }

    /// Create a task using a zeroed stack owned by the kernel stack pool.
    ///
    /// The stack is released only by `reap_exited` after switching away.
    /// Callers holding SchedulerLock acquire the stack-pool lock second.
    ///
    /// # Safety
    /// `entry` must be a valid executable kernel address with the
    /// `extern "C" fn() -> !` task-entry contract.
    pub unsafe fn create_task_with_pool_stack(&mut self, entry: u32)
        -> Result<TaskId, SchedulerError>
    {
        // Reject failures that can be detected without acquiring a pool stack.
        // This keeps rollback from needing to retain an allocation for routine
        // invalid-entry, full-table, or exhausted-generation errors.
        if entry == 0 {
            return Err(SchedulerError::InvalidEntry);
        }
        // Validate existing task and stack ownership metadata before acquiring
        // another pool stack. This avoids allocating into a scheduler whose
        // rollback bookkeeping may already be inconsistent.
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        // Reserve the exact rollback record before allocating. If task
        // registration unexpectedly fails and pool release also fails, this
        // slot and generation are guaranteed to remain available because
        // create_task leaves scheduler metadata untouched on every error.
        let rollback_index = self.slots.iter().position(|slot| {
            slot.state == TaskState::Empty
        }).ok_or(SchedulerError::CapacityExhausted)?;
        let rollback_generation = self.next_generation;
        let rollback_next_generation = rollback_generation.checked_add(1)
            .ok_or(SchedulerError::GenerationExhausted)?;

        let allocation = crate::task_stack::allocate_task_stack()
            .ok_or(SchedulerError::CapacityExhausted)?;
        let id = match self.create_task(entry, allocation.bottom, allocation.top) {
            Ok(id) => id,
            Err(error) => {
                if !crate::task_stack::release_reaped_task_stack(allocation.handle) {
                    // Preserve the only remaining reference to a stack whose
                    // rollback failed. A later reap_all_exited() can retry.
                    self.next_generation = rollback_next_generation;
                    self.generation_history[rollback_index] = rollback_generation;
                    self.generation_issued[rollback_index] = true;
                    self.slots[rollback_index] = TaskSlot {
                        generation: rollback_generation,
                        state: TaskState::Exited,
                        context: TaskContext::EMPTY,
                        stack_bottom: allocation.bottom,
                        stack_top: allocation.top,
                        stack_handle: Some(allocation.handle),
                        stack_pool_owned: true,
                        wake_deadline: None,
                    };
                    return Err(SchedulerError::StackReleaseFailed);
                }
                return Err(error);
            }
        };

        let index = id.slot as usize;
        self.slots[index].stack_handle = Some(allocation.handle);
        self.slots[index].stack_pool_owned = true;
        if let Err(error) = self.prepare_initial_context(id) {
            if crate::task_stack::release_reaped_task_stack(allocation.handle) {
                self.slots[index] = TaskSlot::EMPTY;
                return Err(error);
            }

            // Do not discard the handle when rollback fails. The task has
            // never run, so Exited is safe and allows an explicit reap retry.
            self.slots[index].state = TaskState::Exited;
            return Err(SchedulerError::StackReleaseFailed);
        }
        Ok(id)
    }

    /// Attach a prepared architecture stack frame to a Ready task.
    ///
    /// # Safety
    /// The complete six-word `InitialStackFrame` at `saved_esp` must already
    /// be initialized, mapped, writable kernel memory owned exclusively by
    /// this task, and valid for the cooperative context-switch ABI. This
    /// method validates only the address range; it does not inspect frame
    /// contents. Metadata-only tests may use synthetic frames only when they
    /// never pass the resulting context to the architecture switch routine.
    pub unsafe fn set_initial_stack(
        &mut self,
        id: TaskId,
        saved_esp: u32,
    ) -> Result<(), SchedulerError> {
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        let index = self.index_of(id)?;
        let slot = &mut self.slots[index];
        if slot.state != TaskState::Ready || saved_esp & 0x3 != 0 {
            return Err(SchedulerError::InvalidStack);
        }
        let frame_end = saved_esp.checked_add(INITIAL_CONTEXT_BYTES)
            .ok_or(SchedulerError::InvalidStack)?;
        if saved_esp < slot.stack_bottom || frame_end > slot.stack_top {
            return Err(SchedulerError::InvalidStack);
        }
        slot.context.esp = saved_esp;
        Ok(())
    }

    /// Build and attach the architecture-defined first-run frame for a Ready task.
    ///
    /// # Safety
    /// The task's registered stack interval must be mapped, writable kernel
    /// memory exclusively owned by this task. Its entry and the linked
    /// architecture trampoline must be valid executable kernel addresses.
    /// This prepares metadata and stack memory only; it does not switch stacks.
    pub unsafe fn prepare_initial_context(
        &mut self,
        id: TaskId,
    ) -> Result<u32, SchedulerError> {
        // Check the scheduler/stack ownership graph before writing the initial
        // frame into task memory. A failed preflight must leave stack contents
        // and task metadata untouched.
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        let index = self.index_of(id)?;
        let slot = self.slots[index];
        if slot.state != TaskState::Ready {
            return Err(SchedulerError::InvalidTransition);
        }
        if slot.context.eip == 0 {
            return Err(SchedulerError::InvalidEntry);
        }

        let trampoline = crate::arch::context::task_entry_trampoline();
        let saved_esp = crate::arch::context::prepare_initial_stack(
            slot.stack_bottom,
            slot.stack_top,
            slot.context.eip,
            trampoline,
        ).map_err(|_| SchedulerError::InvalidStack)?;

        unsafe { self.set_initial_stack(id, saved_esp)?; }
        Ok(saved_esp)
    }

    fn index_of(&self, id: TaskId) -> Result<usize, SchedulerError> {
        let index = id.slot as usize;
        if index >= MAX_TASKS {
            return Err(SchedulerError::InvalidTask);
        }
        let slot = &self.slots[index];
        if slot.generation != id.generation || slot.state == TaskState::Empty {
            return Err(SchedulerError::InvalidTask);
        }
        Ok(index)
    }

    fn stack_frame_is_valid(slot: &TaskSlot, saved_esp: u32) -> bool {
        // Validate the interval itself at every call site. Public inspection
        // helpers may be used without a preceding scheduler-wide invariant
        // check, so frame containment must not trust malformed stack bounds.
        if !kernel_stack_bounds_valid(slot.stack_bottom, slot.stack_top)
            || saved_esp == 0
            || saved_esp & 0x3 != 0
        {
            return false;
        }
        let Some(frame_end) = saved_esp.checked_add(INITIAL_CONTEXT_BYTES) else {
            return false;
        };
        saved_esp >= slot.stack_bottom && frame_end <= slot.stack_top
    }

    /// Check that a task's saved ESP covers the complete switch frame inside
    /// its registered stack. The frame is six 32-bit words and ESP is
    /// required to be four-byte aligned. No stack memory is dereferenced.
    pub fn saved_stack_is_valid(&self, id: TaskId) -> bool {
        let Ok(index) = self.index_of(id) else { return false; };
        Self::stack_frame_is_valid(&self.slots[index], self.slots[index].context.esp)
    }

    /// Save the live stack pointer of the currently Running task.
    ///
    /// The update is rejected without changing scheduler state if the saved
    /// frame is misaligned or outside the task's registered stack.
    pub fn save_current_stack(&mut self, saved_esp: u32) -> Result<TaskId, SchedulerError> {
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        let id = self.current.ok_or(SchedulerError::InvalidTransition)?;
        let index = self.index_of(id)?;
        let slot = &mut self.slots[index];
        if slot.state != TaskState::Running
            || !Self::stack_frame_is_valid(slot, saved_esp)
        {
            return Err(SchedulerError::InvalidStack);
        }
        slot.context.esp = saved_esp;
        Ok(id)
    }

    /// Atomically save a Running task's stack pointer and make it Ready.
    /// This models the scheduler half of a cooperative yield; it does not
    /// execute the architecture stack switch.
    pub fn yield_current_with_stack(&mut self, saved_esp: u32) -> Result<TaskId, SchedulerError> {
        let id = self.save_current_stack(saved_esp)?;
        if !self.transition_current(TaskState::Ready) {
            return Err(SchedulerError::InvalidTransition);
        }
        Ok(id)
    }

    /// Save a Running task's stack pointer and block it.
    pub fn block_current_with_stack(&mut self, saved_esp: u32) -> Result<TaskId, SchedulerError> {
        let id = self.save_current_stack(saved_esp)?;
        if !self.transition_current(TaskState::Blocked) {
            return Err(SchedulerError::InvalidTransition);
        }
        Ok(id)
    }

    /// Block the current Running task until a wrapping PIT deadline.
    ///
    /// The architecture switch saves the live ESP into the task's context
    /// after this metadata transition, while interrupts remain disabled.
    /// The supplied deadline must be strictly future and within the
    /// unambiguous half-range of the same PIT snapshot.
    pub fn block_current_until(
        &mut self,
        now: u32,
        deadline: u32,
    ) -> Result<TaskId, SchedulerError> {
        self.block_current_until_inner(None, now, deadline)
    }

    /// Save the live stack pointer and atomically block the current task until
    /// a wrapping PIT deadline. Invalid inputs leave both the saved context and
    /// task lifecycle metadata unchanged.
    pub fn block_current_until_with_stack(
        &mut self,
        saved_esp: u32,
        now: u32,
        deadline: u32,
    ) -> Result<TaskId, SchedulerError> {
        self.block_current_until_inner(Some(saved_esp), now, deadline)
    }

    /// Shared transactional implementation for timed blocking.
    ///
    /// The scheduler is preflighted before mutation, including the optional
    /// saved frame. A snapshot of the affected slot and current-task pointer
    /// permits rollback if the post-transition invariant check ever fails.
    fn block_current_until_inner(
        &mut self,
        saved_esp: Option<u32>,
        now: u32,
        deadline: u32,
    ) -> Result<TaskId, SchedulerError> {
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }

        let delay = deadline.wrapping_sub(now);
        if delay == 0 || delay > i32::MAX as u32 {
            return Err(SchedulerError::InvalidTransition);
        }

        let id = self.current.ok_or(SchedulerError::InvalidTransition)?;
        let index = self.index_of(id)?;
        let slot = &self.slots[index];
        if slot.state != TaskState::Running {
            return Err(SchedulerError::InvalidTransition);
        }
        if let Some(esp) = saved_esp {
            if !Self::stack_frame_is_valid(slot, esp) {
                return Err(SchedulerError::InvalidStack);
            }
        }

        let previous_slot = self.slots[index];
        let previous_current = self.current;
        if let Some(esp) = saved_esp {
            self.slots[index].context.esp = esp;
        }
        self.slots[index].state = TaskState::Blocked;
        self.slots[index].wake_deadline = Some(deadline);
        self.current = None;

        if !self.invariants_hold() {
            self.slots[index] = previous_slot;
            self.current = previous_current;
            return Err(SchedulerError::InvalidTransition);
        }
        Ok(id)
    }

    /// Wake all timed Blocked tasks whose deadlines have been reached.
    ///
    /// All due tasks are preflighted before mutation. Expiry only changes
    /// scheduler metadata and publishes one deferred request; it never switches
    /// stacks. Call from a scheduler-safe point, not from an IRQ handler.
    pub fn wake_expired(&mut self, now: u32) -> Result<usize, SchedulerError> {
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        let mut due = [false; MAX_TASKS];
        let mut previous_deadlines = [0u32; MAX_TASKS];
        let mut count = 0usize;
        for (index, slot) in self.slots.iter().enumerate() {
            if slot.state != TaskState::Blocked {
                continue;
            }
            if let Some(deadline) = slot.wake_deadline {
                if crate::arch::pit::deadline_reached(now, deadline) {
                    if !Self::stack_frame_is_valid(slot, slot.context.esp) {
                        return Err(SchedulerError::InvalidStack);
                    }
                    due[index] = true;
                    previous_deadlines[index] = deadline;
                    count += 1;
                }
            }
        }
        if count == 0 {
            return Ok(0);
        }

        // Expiry is a batch transaction: retain each original deadline so an
        // unexpected post-transition invariant failure cannot strand a task
        // Ready without publishing a valid scheduler transition.
        for (index, expired) in due.iter().copied().enumerate() {
            if expired {
                self.slots[index].state = TaskState::Ready;
                self.slots[index].wake_deadline = None;
            }
        }
        if !self.invariants_hold() {
            for (index, expired) in due.iter().copied().enumerate() {
                if expired {
                    self.slots[index].state = TaskState::Blocked;
                    self.slots[index].wake_deadline = Some(previous_deadlines[index]);
                }
            }
            return Err(SchedulerError::InvalidTransition);
        }

        // Publish the deferred request only after the complete state change
        // has passed its invariant audit.
        request_reschedule();
        Ok(count)
    }

    /// Select the next Ready task with a fully validated saved stack frame.
    ///
    /// Tasks without a prepared context, or with a stale/corrupt saved ESP,
    /// remain Ready and are skipped. This is the only selector suitable for
    /// architecture context dispatch.
    pub fn select_next_runnable(&mut self) -> Result<TaskId, SchedulerError> {
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        if self.cursor >= MAX_TASKS {
            return Err(SchedulerError::InvalidTransition);
        }
        if self.current.is_some() {
            return Err(SchedulerError::CurrentTaskActive);
        }
        for offset in 0..MAX_TASKS {
            let index = (self.cursor + offset) % MAX_TASKS;
            let id = TaskId {
                slot: index as u8,
                generation: self.slots[index].generation,
            };
            if self.slots[index].state == TaskState::Ready
                && self.saved_stack_is_valid(id)
            {
                self.slots[index].state = TaskState::Running;
                self.current = Some(id);
                self.idle_running = false;
                self.cursor = (index + 1) % MAX_TASKS;
                return Ok(id);
            }
        }
        Err(SchedulerError::NoRunnableTask)
    }

    /// Build a non-mutating dispatch proposal for the next runnable task.
    ///
    /// The caller should hold SchedulerLock across planning and committing.
    /// The plan is still revalidated by commit so stale or replayed plans fail.
    pub fn plan_next_runnable(&self) -> Result<DispatchPlan, SchedulerError> {
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        if self.cursor >= MAX_TASKS {
            return Err(SchedulerError::InvalidTransition);
        }
        if self.current.is_some() {
            return Err(SchedulerError::CurrentTaskActive);
        }
        for offset in 0..MAX_TASKS {
            let index = (self.cursor + offset) % MAX_TASKS;
            let slot = &self.slots[index];
            if slot.state != TaskState::Ready {
                continue;
            }
            let id = TaskId { slot: index as u8, generation: slot.generation };
            if Self::stack_frame_is_valid(slot, slot.context.esp) {
                return Ok(DispatchPlan {
                    task: id,
                    saved_esp: slot.context.esp,
                    eflags: slot.context.eflags,
                    expected_cursor: self.cursor,
                    expected_idle_running: self.idle_running,
                    expected_scheduler: self as *const Self as usize,
                });
            }
        }
        Err(SchedulerError::NoRunnableTask)
    }

    /// Commit a previously prepared dispatch proposal.
    ///
    /// Call under SchedulerLock immediately before the architecture handoff.
    /// A changed cursor, task state/generation or saved context invalidates
    /// the proposal without mutating scheduler state.
    pub fn commit_dispatch_plan(
        &mut self,
        plan: DispatchPlan,
    ) -> Result<TaskId, SchedulerError> {
        if !self.invariants_hold()
            || self.cursor >= MAX_TASKS
            || self as *const Self as usize != plan.expected_scheduler
            || self.current.is_some()
            || self.cursor != plan.expected_cursor
            || self.idle_running != plan.expected_idle_running {
            return Err(SchedulerError::InvalidTransition);
        }
        let index = self.index_of(plan.task)?;
        let slot = &self.slots[index];
        if slot.state != TaskState::Ready
            || slot.context.esp != plan.saved_esp
            || slot.context.eflags != plan.eflags
            || !Self::stack_frame_is_valid(slot, slot.context.esp)
        {
            return Err(SchedulerError::InvalidTransition);
        }

        // Ensure this remains the first eligible task in round-robin order.
        let expected = (0..MAX_TASKS)
            .map(|offset| (self.cursor + offset) % MAX_TASKS)
            .find(|candidate| {
                let candidate_slot = &self.slots[*candidate];
                candidate_slot.state == TaskState::Ready
                    && Self::stack_frame_is_valid(candidate_slot, candidate_slot.context.esp)
            });
        if expected != Some(index) {
            return Err(SchedulerError::InvalidTransition);
        }

        self.slots[index].state = TaskState::Running;
        self.current = Some(plan.task);
        self.idle_running = false;
        self.cursor = (index + 1) % MAX_TASKS;
        Ok(plan.task)
    }

    /// Select only a Ready task with a complete, in-bounds saved context.
    ///
    /// This is the safe selector for any future architecture dispatch path.
    pub fn select_next(&mut self) -> Result<TaskId, SchedulerError> {
        self.select_next_runnable()
    }

    /// Select a Ready task without validating its saved stack frame.
    ///
    /// This exists only for metadata-only lifecycle tests and must never be
    /// used before a CPU context switch. Production dispatch must use
    /// select_next / select_next_runnable.
    ///
    /// # Safety
    /// The caller must guarantee that the selected task will not be entered
    /// or resumed on the CPU unless its saved context has been independently
    /// prepared and validated.
    pub unsafe fn select_next_unchecked(&mut self) -> Result<TaskId, SchedulerError> {
        // "Unchecked" skips saved-frame validation for metadata-only tests;
        // it must not skip scheduler lifecycle/ownership validation.
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        if self.cursor >= MAX_TASKS {
            return Err(SchedulerError::InvalidTransition);
        }
        if self.current.is_some() {
            return Err(SchedulerError::CurrentTaskActive);
        }
        for offset in 0..MAX_TASKS {
            let index = (self.cursor + offset) % MAX_TASKS;
            if self.slots[index].state == TaskState::Ready {
                self.slots[index].state = TaskState::Running;
                let id = TaskId {
                    slot: index as u8,
                    generation: self.slots[index].generation,
                };
                self.current = Some(id);
                self.idle_running = false;
                self.cursor = (index + 1) % MAX_TASKS;
                return Ok(id);
            }
        }
        Err(SchedulerError::InvalidTransition)
    }

    pub fn yield_current(&mut self) -> bool { self.transition_current(TaskState::Ready) }
    pub fn block_current(&mut self) -> bool { self.transition_current(TaskState::Blocked) }
    /// Retire the current task after validating and recording its final stack.
    ///
    /// The task's stack remains owned by the Exited slot until an explicit
    /// unsafe reap occurs from a distinct scheduler/reaper stack.
    pub fn exit_current_with_stack(
        &mut self,
        saved_esp: u32,
    ) -> Result<TaskId, SchedulerError> {
        let id = self.save_current_stack(saved_esp)?;
        if !self.transition_current(TaskState::Exited) {
            return Err(SchedulerError::InvalidTransition);
        }
        Ok(id)
    }

    /// Retire the current task and prepare (but do not commit) its successor.
    ///
    /// Call while holding SchedulerLock so no other CPU can change scheduler
    /// metadata between retirement and successor planning. The returned plan
    /// remains Ready until commit_dispatch_plan is called immediately before
    /// the architecture handoff. None means no prepared runnable task exists.
    pub fn exit_current_and_plan_next(
        &mut self,
        saved_esp: u32,
    ) -> Result<(TaskId, Option<DispatchPlan>), SchedulerError> {
        let exited = self.exit_current_with_stack(saved_esp)?;
        let next = match self.plan_next_runnable() {
            Ok(plan) => Some(plan),
            Err(SchedulerError::NoRunnableTask) => None,
            Err(error) => return Err(error),
        };
        Ok((exited, next))
    }

    /// Retire the current task and transfer logical execution ownership to idle.
    ///
    /// The caller must immediately switch from the current task stack to the
    /// returned idle ESP. The architecture switch saves the final task ESP
    /// through the stable pointer obtained before this transition. Reaping is
    /// permitted only after execution has resumed on the idle stack.
    pub fn exit_current_to_idle(&mut self) -> Result<u32, SchedulerError> {
        if !self.invariants_hold() || self.current.is_none() || self.idle_running {
            return Err(SchedulerError::InvalidTransition);
        }
        let idle = self.idle_context.ok_or(SchedulerError::InvalidTransition)?;
        if !Self::idle_frame_is_valid(&idle) {
            return Err(SchedulerError::InvalidStack);
        }
        if !self.transition_current(TaskState::Exited) {
            return Err(SchedulerError::InvalidTransition);
        }
        self.idle_running = true;
        Ok(idle.saved_esp)
    }

    /// Remove an idle context after the CPU has switched away from its stack.
    ///
    /// # Safety
    /// The caller must not be executing on the idle stack, and no saved
    /// execution path may subsequently resume that idle context.
    pub unsafe fn unregister_idle_context(&mut self) -> Result<(), SchedulerError> {
        if !self.invariants_hold() || self.current.is_some() || !self.idle_running {
            return Err(SchedulerError::InvalidTransition);
        }
        self.idle_running = false;
        self.idle_context = None;
        Ok(())
    }

    pub fn exit_current(&mut self) -> bool { self.transition_current(TaskState::Exited) }

    fn transition_current(&mut self, next: TaskState) -> bool {
        if !self.invariants_hold() { return false; }
        let Some(id) = self.current else { return false; };
        let Ok(index) = self.index_of(id) else { return false; };
        if self.slots[index].state != TaskState::Running { return false; }
        self.slots[index].state = next;
        self.slots[index].wake_deadline = None;
        self.current = None;
        true
    }

    /// Release an exited task slot and its stack ownership.
    ///
    /// # Safety
    /// The caller must have completed a context switch away from this task's
    /// stack. No CPU, interrupt frame, saved context, or other execution path
    /// may still reference or execute on the registered stack interval.
    /// Calling this immediately after `exit_current` on the exiting stack is
    /// unsound; perform reaping only from a distinct scheduler/reaper stack.
    pub unsafe fn reap_exited(&mut self, id: TaskId) -> Result<(), SchedulerError> {
        // Validate the complete ownership graph before releasing any stack.
        // A locally valid handle is not enough if another slot aliases its
        // range or the scheduler/pool metadata is otherwise inconsistent.
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        let index = self.index_of(id)?;
        if self.current == Some(id) {
            return Err(SchedulerError::CurrentTaskActive);
        }
        if self.slots[index].state != TaskState::Exited {
            return Err(SchedulerError::InvalidTransition);
        }
        if let Some(handle) = self.slots[index].stack_handle {
            if !crate::task_stack::release_reaped_task_stack(handle) {
                return Err(SchedulerError::StackReleaseFailed);
            }
        }
        self.slots[index] = TaskSlot::EMPTY;
        Ok(())
    }

    /// Retry reclamation for every Exited task, including rollback records
    /// retained after a failed pool-stack release.
    ///
    /// Successfully reaped slots are cleared immediately. If one pool release
    /// fails, that slot keeps its handle and remains Exited for a later retry;
    /// reclamation continues for the remaining independent Exited slots.
    pub unsafe fn reap_all_exited(&mut self) -> Result<usize, SchedulerError> {
        // Preflight the entire scheduler before the first release. This keeps
        // a corrupted unrelated slot from causing a partial reclamation batch.
        if !self.invariants_hold() {
            return Err(SchedulerError::InvalidTransition);
        }
        let mut reaped = 0usize;
        let mut release_failed = false;
        for index in 0..MAX_TASKS {
            let slot = self.slots[index];
            if slot.state != TaskState::Exited {
                continue;
            }
            if self.current.map_or(false, |id| {
                id.slot as usize == index && id.generation == slot.generation
            }) {
                return Err(SchedulerError::CurrentTaskActive);
            }
            if let Some(handle) = slot.stack_handle {
                if !crate::task_stack::release_reaped_task_stack(handle) {
                    // Keep this slot intact, but do not let one damaged or
                    // stale handle prevent reclamation of other exited tasks.
                    release_failed = true;
                    continue;
                }
            }
            self.slots[index] = TaskSlot::EMPTY;
            reaped += 1;
        }
        if release_failed {
            Err(SchedulerError::StackReleaseFailed)
        } else {
            Ok(reaped)
        }
    }

    /// Make a blocked task runnable and notify the scheduler safe point.
    ///
    /// The request is deferred: callers in interrupt context never trigger a
    /// context switch here. The runtime consumes it after returning to a safe
    /// scheduling boundary.
    pub fn wake(&mut self, id: TaskId) -> bool {
        // Waking a task changes the runnable set and publishes a deferred
        // reschedule request. Refuse both effects if any unrelated task or
        // stack-pool ownership metadata is already inconsistent.
        if !self.invariants_hold() {
            return false;
        }
        let Ok(index) = self.index_of(id) else { return false; };
        let slot = &self.slots[index];
        // A task is not runnable until its complete saved context is present
        // in its owned stack. Never publish an un-restorable Ready task.
        if slot.state != TaskState::Blocked
            || !Self::stack_frame_is_valid(slot, slot.context.esp)
        {
            return false;
        }
        self.slots[index].state = TaskState::Ready;
        self.slots[index].wake_deadline = None;
        request_reschedule();
        true
    }

    /// Check whether a non-empty byte range belongs entirely to the current
    /// task's registered kernel stack.
    ///
    /// This is a prerequisite for safely borrowing an IRQ frame from the
    /// interrupted task stack. It validates address arithmetic and ownership
    /// only; it does not dereference the range or make IRQ-frame switching safe.
    pub fn current_task_owns_stack_range(&self, start: u32, length: u32) -> bool {
        // This predicate is used before borrowing an interrupt frame. Validate
        // the complete scheduler/pool ownership graph first so a locally
        // plausible current-slot range cannot mask unrelated metadata damage.
        if length == 0 || !self.invariants_hold() {
            return false;
        }
        let Some(id) = self.current else { return false; };
        let Ok(index) = self.index_of(id) else { return false; };
        let slot = &self.slots[index];
        // Treat stack bounds as untrusted metadata at this boundary. This
        // predicate is used before borrowing an IRQ frame, so reject malformed
        // intervals locally rather than relying on a separate diagnostic pass.
        if slot.state != TaskState::Running
            || !kernel_stack_bounds_valid(slot.stack_bottom, slot.stack_top)
        {
            return false;
        }
        let Some(end) = start.checked_add(length) else { return false; };
        start >= slot.stack_bottom && end <= slot.stack_top
    }

    /// Check whether a complete normalized IRQ frame belongs to the current task.
    ///
    /// The frame address is checked against trusted task-stack metadata using
    /// the architecture-defined 52-byte IRQ ABI. This proves containment and
    /// alignment only; it does not dereference the frame or validate its
    /// contents. Idle context is deliberately excluded.
    pub fn current_task_owns_interrupt_frame(&self, frame_address: u32) -> bool {
        // Keep the architecture-specific alignment and frame size here, but
        // route ownership through the same checked range primitive used by
        // other stack borrows. This avoids maintaining two bounds algorithms.
        frame_address & 0x3 == 0
            && self.current_task_owns_stack_range(
                frame_address,
                crate::arch::idt::INTERRUPT_CONTEXT_FRAME_BYTES as u32,
            )
    }

    /// Return trusted bounds for the stack currently executing kernel code.
    ///
    /// This covers either the sole Running task or the registered idle context.
    /// Bootstrap execution is deliberately excluded so its bounds must be
    /// supplied by the architecture entry code instead.
    pub fn active_stack_bounds(&self) -> Option<(u32, u32)> {
        if !self.invariants_hold() {
            return None;
        }
        if let Some(id) = self.current {
            let index = self.index_of(id).ok()?;
            let slot = &self.slots[index];
            if slot.state != TaskState::Running {
                return None;
            }
            return Some((slot.stack_bottom, slot.stack_top));
        }
        if self.idle_running {
            let idle = self.idle_context?;
            return Some((idle.stack_bottom, idle.stack_top));
        }
        None
    }

    /// Identify the scheduler context that currently owns the CPU stack.
    ///
    /// Pool-backed tasks expose their generation-bearing stack handle so an
    /// interrupt-frame consumer can bind later validation to allocation
    /// identity, not merely to a reusable address interval. The returned value
    /// is a snapshot and must be revalidated under the scheduler/pool lock
    /// protocol before any deferred restore operation.
    pub fn active_stack_owner(&self) -> Option<ActiveStackOwner> {
        if !self.invariants_hold() {
            return None;
        }
        if let Some(id) = self.current {
            let index = self.index_of(id).ok()?;
            let slot = &self.slots[index];
            if slot.state != TaskState::Running {
                return None;
            }
            return Some(ActiveStackOwner::Task {
                id,
                stack_handle: slot.stack_handle,
            });
        }
        if self.idle_running {
            return self.idle_context.map(|_| ActiveStackOwner::Idle);
        }
        None
    }

    /// Validate an IRQ frame against both the normalized IRQ ABI and the
    /// currently Running task's registered stack.
    ///
    /// The returned view borrows the caller's frame; this method never moves
    /// or retains it. The scheduler check proves numeric stack containment,
    /// while KernelIrqFrame validates the IRQ fields and PUSHAD saved-ESP
    /// relationship. Idle context is intentionally not accepted.
    pub fn current_task_irq_frame<'a>(
        &self,
        frame: &'a crate::arch::idt::InterruptContextFrame,
        irq: u8,
    ) -> Option<crate::arch::idt::KernelIrqFrame<'a>> {
        // Establish that the complete frame is on the currently Running
        // task's stack before inspecting any of its saved register/return data.
        let frame_address = frame as *const crate::arch::idt::InterruptContextFrame as usize;
        if frame_address > u32::MAX as usize
            || !self.current_task_owns_interrupt_frame(frame_address as u32)
        {
            return None;
        }
        crate::arch::idt::KernelIrqFrame::validate_stack_frame(frame, irq)
    }

    /// Obtain the stable saved-ESP slot for the currently Running task.
    ///
    /// The returned raw pointer remains valid only while this task slot is
    /// allocated. Runtime exit code may use it to save the final stack pointer
    /// during the switch away from the task, then reap only from another stack.
    pub(crate) fn current_saved_esp_ptr(&mut self) -> Option<*mut u32> {
        // A raw ESP-slot pointer is consumed by the architecture switch path.
        // Validate the complete task/stack ownership graph before exposing it.
        if !self.invariants_hold() {
            return None;
        }
        let id = self.current?;
        let index = self.index_of(id).ok()?;
        if self.slots[index].state != TaskState::Running {
            return None;
        }
        Some(core::ptr::addr_of_mut!(self.slots[index].context.esp))
    }

    /// Obtain the saved-ESP slot for the context currently executing on the CPU.
    ///
    /// This is the handoff counterpart to `current_saved_esp_ptr`: it returns
    /// the task slot while a task is Running, or the dedicated idle frame while
    /// the idle context is active. The returned pointer is stable because the
    /// scheduler is statically owned by its lock; callers must keep the context
    /// active and must not mutate or reap its owner until the stack switch has
    /// completed.
    pub(crate) fn current_execution_saved_esp_ptr(&mut self) -> Option<*mut u32> {
        // The returned pointer may target either a task slot or the idle frame.
        // Validate both ownership domains before allowing an assembly handoff.
        if !self.invariants_hold() {
            return None;
        }
        if let Some(id) = self.current {
            let index = self.index_of(id).ok()?;
            if self.slots[index].state != TaskState::Running {
                return None;
            }
            return Some(core::ptr::addr_of_mut!(self.slots[index].context.esp));
        }

        if !self.idle_running {
            return None;
        }
        let idle = self.idle_context.as_mut()?;
        Some(core::ptr::addr_of_mut!(idle.saved_esp))
    }

    pub fn current(&self) -> Option<TaskId> { self.current }
    pub fn state(&self, id: TaskId) -> Option<TaskState> {
        self.index_of(id).ok().map(|index| self.slots[index].state)
    }
    /// Count tasks that are Ready and have a complete, restorable stack frame.
    ///
    /// Returns None when scheduler metadata or stack ownership is inconsistent.
    /// This is a diagnostic snapshot; callers must still use the dispatch planner
    /// under the scheduler lock before performing a context switch.
    pub fn runnable_task_count(&self) -> Option<usize> {
        if !self.invariants_hold() {
            return None;
        }

        let mut count = 0usize;
        for (index, slot) in self.slots.iter().enumerate() {
            if slot.state != TaskState::Ready {
                continue;
            }
            let id = TaskId {
                slot: index as u8,
                generation: slot.generation,
            };
            if self.saved_stack_is_valid(id) {
                count += 1;
            }
        }
        Some(count)
    }
    pub fn context(&self, id: TaskId) -> Option<TaskContext> {
        self.index_of(id).ok().map(|index| self.slots[index].context)
    }
    /// Check scheduler-wide lifecycle and stack-ownership invariants.
    ///
    /// This is intended for diagnostics and validation before enabling any
    /// architecture dispatch path. It does not make the scheduler SMP-aware:
    /// the current-task model still represents one logical CPU.
    pub fn invariants_hold(&self) -> bool {
        let mut running_count = 0usize;
        let mut running_id = None;

        // The round-robin cursor and generation allocator are part of the
        // scheduler's trusted metadata. Reject corrupted values before using
        // either in indexing or issuing another TaskId.
        if self.cursor >= MAX_TASKS || self.next_generation == 0 {
            return false;
        }
        // Every slot retains its most recently issued generation, even while
        // Empty. This history must be unique and strictly behind the allocator
        // cursor; active records must match their slot's historical identity.
        for index in 0..MAX_TASKS {
            let generation = self.generation_history[index];
            let issued = self.generation_issued[index];
            if (issued && generation == 0)
                || (!issued && generation != 0)
                || generation >= self.next_generation
                || (generation != 0
                    && self.generation_history[..index].iter().any(|prior| *prior == generation))
                || (self.slots[index].state != TaskState::Empty
                    && (!issued || self.slots[index].generation != generation))
            {
                return false;
            }
        }
        if self.idle_running && self.idle_context.is_none() { return false; }
        // Every live idle registration must carry a nonzero lifetime identity.
        if self.idle_context.is_some() && self.idle_generation == 0 { return false; }
        if let Some(idle) = self.idle_context {
            if !Self::idle_frame_is_valid(&idle)
                || !kernel_stack_bounds_valid(idle.stack_bottom, idle.stack_top)
                || idle.saved_esp & 0x3 != 0
                || idle.saved_esp.checked_add(INITIAL_CONTEXT_BYTES)
                    .map_or(true, |end| idle.saved_esp < idle.stack_bottom || end > idle.stack_top)
                || !idle_context_eflags_valid(idle.eflags)
            {
                return false;
            }
        }

        for index in 0..MAX_TASKS {
            let slot = &self.slots[index];
            if slot.state == TaskState::Empty {
                // Empty is a fully retired record, not merely a state tag.
                // Stale stack bounds or a retained pool handle here could be
                // overwritten by the next create_task call and leak ownership.
                if slot.generation != 0
                    || slot.context.esp != 0
                    || slot.context.eip != 0
                    || slot.context.ebx != 0
                    || slot.context.esi != 0
                    || slot.context.edi != 0
                    || slot.context.ebp != 0
                    || slot.context.eflags != 0x2
                    || slot.stack_bottom != 0
                    || slot.stack_top != 0
                    || slot.stack_handle.is_some()
                    || slot.stack_pool_owned
                    || slot.wake_deadline.is_some()
                {
                    return false;
                }
                continue;
            }

            // Every allocated slot must carry a live, previously-issued
            // generation. This prevents stale TaskIds from becoming valid
            // again if slot metadata is accidentally corrupted or reused.
            if slot.generation == 0
                || slot.generation >= self.next_generation
                || self.generation_history[index] != slot.generation
            {
                return false;
            }

            if !kernel_stack_bounds_valid(slot.stack_bottom, slot.stack_top)
                || slot.stack_pool_owned != slot.stack_handle.is_some()
                || !task_context_eflags_valid(slot.context.eflags)
                || (slot.wake_deadline.is_some() && slot.state != TaskState::Blocked)
            {
                return false;
            }

            // Pool-backed tasks must retain a live handle for this exact
            // storage range. SchedulerLock is acquired before the pool lock.
            if let Some(handle) = slot.stack_handle {
                if !crate::task_stack::owns_task_stack(
                    handle, slot.stack_bottom, slot.stack_top,
                ) {
                    return false;
                }
            }

            if slot.context.esp != 0
                && !Self::stack_frame_is_valid(slot, slot.context.esp)
            {
                return false;
            }

            if slot.state == TaskState::Running {
                running_count += 1;
                running_id = Some(TaskId {
                    slot: index as u8,
                    generation: slot.generation,
                });
            }

            if let Some(idle) = self.idle_context {
                if stack_ranges_overlap(slot.stack_bottom, slot.stack_top, idle.stack_bottom, idle.stack_top)
                {
                    return false;
                }
            }

            for other_index in (index + 1)..MAX_TASKS {
                let other = &self.slots[other_index];
                if other.state == TaskState::Empty {
                    continue;
                }
                if slot.generation == other.generation
                    || (stack_ranges_overlap(slot.stack_bottom, slot.stack_top, other.stack_bottom, other.stack_top))
                {
                    return false;
                }
            }
        }

        match self.current {
            Some(id) => {
                !self.idle_running && running_count == 1
                    && running_id == Some(id)
                    && self.index_of(id).is_ok()
            }
            None => running_count == 0,
        }
    }

    /// Active stack metadata must resolve to exactly one execution owner.
    fn active_stack_bounds_self_test() -> bool {
        let mut task_scheduler = Self::new();
        let task = match task_scheduler.create_task(0x1000, 0x2000, 0x3000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { task_scheduler.set_initial_stack(task, 0x2FE8) }.is_err()
            || task_scheduler.active_stack_bounds().is_some()
            || task_scheduler.select_next_runnable() != Ok(task)
            || task_scheduler.active_stack_bounds() != Some((0x2000, 0x3000))
            || task_scheduler.active_stack_owner()
                != Some(ActiveStackOwner::Task { id: task, stack_handle: None })
            || !task_scheduler.invariants_hold()
        {
            return false;
        }

        let mut idle_scheduler = Self::new();
        if unsafe {
            idle_scheduler.register_idle_context(0x6000, 0x7000, 0x6FE8, 0x202)
        }.is_err()
            || idle_scheduler.active_stack_bounds().is_some()
        {
            return false;
        }
        let idle_plan = match idle_scheduler.plan_idle_dispatch() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        if idle_scheduler.commit_idle_dispatch_plan(idle_plan).is_err()
            || idle_scheduler.current().is_some()
            || !idle_scheduler.idle_is_running()
            || idle_scheduler.active_stack_bounds() != Some((0x6000, 0x7000))
            || idle_scheduler.active_stack_owner() != Some(ActiveStackOwner::Idle)
            || !idle_scheduler.invariants_hold()
        {
            return false;
        }
        true
    }

    /// Verify that a retired TaskId cannot become valid when its slot is reused.
    ///
    /// This metadata-only test uses the unchecked selector and never executes
    /// either caller-owned stack. Reaping therefore follows a simulated task
    /// retirement with no CPU context referencing the registered stack.
    fn stale_task_id_rejected_after_slot_reuse_self_test() -> bool {
        let mut scheduler = Self::new();
        let stale = match scheduler.create_task(0x1000, 0x2000, 0x3000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { scheduler.select_next_unchecked() } != Ok(stale)
            || !scheduler.exit_current()
            || unsafe { scheduler.reap_exited(stale) }.is_err()
        {
            return false;
        }

        let replacement = match scheduler.create_task(0x1100, 0x4000, 0x5000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        // Give the replacement a complete synthetic frame and block it.
        // This is metadata-only: the test never dispatches this stack.
        let replacement_esp = 0x5000 - INITIAL_CONTEXT_BYTES;
        if unsafe { scheduler.set_initial_stack(replacement, replacement_esp) }.is_err()
            || unsafe { scheduler.select_next_unchecked() } != Ok(replacement)
            || scheduler.block_current_with_stack(replacement_esp) != Ok(replacement)
        {
            return false;
        }

        // A retired identity must not wake the blocked replacement or publish
        // a deferred reschedule request using the stale generation.
        let reschedule_pending_before = reschedule_pending();
        let stale_wake_rejected = !scheduler.wake(stale);
        stale_wake_rejected
            && reschedule_pending() == reschedule_pending_before
            && replacement.slot == stale.slot
            && replacement.generation != stale.generation
            && scheduler.current().is_none()
            && scheduler.state(replacement) == Some(TaskState::Blocked)
            && scheduler.state(stale).is_none()
            && scheduler.context(stale).is_none()
            && scheduler.stack_bounds(stale).is_none()
            && scheduler.invariants_hold()
    }

    /// Reset and borrow the BSS-backed scheduler workspace.
    /// Callers are serialized during boot and must not retain this reference
    /// across another block/wake self-test case.
    fn reset_block_wake_test_scheduler() -> &'static mut Self {
        let scheduler = core::ptr::addr_of_mut!(BLOCK_WAKE_TEST_SCHEDULER);
        unsafe {
            core::ptr::write(scheduler, Self::new());
            &mut *scheduler
        }
    }

    /// Run the valid block/wake lifecycle in an isolated stack frame.
    #[inline(never)]
    fn block_wake_valid_round_trip_case() -> bool {
        let _ = crate::serial_write("[TRACE] block/wake valid case entered\n");
        let scheduler = Self::reset_block_wake_test_scheduler();
        let task = match scheduler.create_task(0x1000, 0x2000, 0x3000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        let _ = crate::serial_write("[TRACE] block/wake valid task created\n");
        if unsafe { scheduler.set_initial_stack(task, 0x2FE8) }.is_err()
            || scheduler.select_next_runnable() != Ok(task)
            || scheduler.current != Some(task)
            || scheduler.state(task) != Some(TaskState::Running)
            || !scheduler.invariants_hold()
        {
            return false;
        }
        let _ = crate::serial_write("[TRACE] block/wake valid task dispatched\n");

        if scheduler.block_current_with_stack(0x2FD8) != Ok(task)
            || scheduler.current.is_some()
            || scheduler.state(task) != Some(TaskState::Blocked)
            || !scheduler.invariants_hold()
            || scheduler.select_next_runnable() != Err(SchedulerError::NoRunnableTask)
        {
            return false;
        }
        let _ = crate::serial_write("[TRACE] block/wake valid task blocked\n");

        if !scheduler.wake(task)
            || !reschedule_pending()
            || scheduler.current.is_some()
            || scheduler.state(task) != Some(TaskState::Ready)
            || !scheduler.invariants_hold()
        {
            return false;
        }
        let _ = crate::serial_write("[TRACE] block/wake valid task awakened\n");

        // Wake changes state and requests a later safe-point dispatch; it
        // never performs a context switch from the wake path.
        let deferred_dispatch_preserved =
            scheduler.select_next_runnable() == Ok(task)
                && scheduler.current == Some(task)
                && scheduler.state(task) == Some(TaskState::Running)
                && !scheduler.wake(task)
                && reschedule_pending()
                && scheduler.invariants_hold();
        let _ = crate::serial_write("[TRACE] block/wake valid dispatch selected\n");
        deferred_dispatch_preserved
            && take_reschedule_request()
            && !reschedule_pending()
    }

    /// Reject waking a blocked task that has no restorable stack frame.
    #[inline(never)]
    fn block_wake_unprepared_case() -> bool {
        let _ = crate::serial_write("[TRACE] block/wake unprepared case entered\n");
        let scheduler = Self::reset_block_wake_test_scheduler();
        let task = match scheduler.create_task(0x1100, 0x4000, 0x5000) {
            Ok(id) => id,
            Err(_) => return false,
        };

        // A Ready task without a complete saved frame is not dispatchable.
        if scheduler.select_next_runnable() != Err(SchedulerError::NoRunnableTask)
            || scheduler.current.is_some()
            || scheduler.state(task) != Some(TaskState::Ready)
            || reschedule_pending()
            || !scheduler.invariants_hold()
        {
            return false;
        }
        if unsafe { scheduler.select_next_unchecked() } != Ok(task)
            || !scheduler.block_current()
            || scheduler.state(task) != Some(TaskState::Blocked)
            || scheduler.saved_stack_is_valid(task)
            || scheduler.wake(task)
            || reschedule_pending()
            || scheduler.state(task) != Some(TaskState::Blocked)
        {
            return false;
        }
        scheduler.invariants_hold()
    }

    /// Ensure a retired generation cannot wake a replacement task in its slot.
    #[inline(never)]
    fn block_wake_stale_generation_case() -> bool {
        let _ = crate::serial_write("[TRACE] block/wake stale-generation case entered\n");
        let scheduler = Self::reset_block_wake_test_scheduler();
        let stale = match scheduler.create_task(0x1200, 0x6000, 0x7000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { scheduler.set_initial_stack(stale, 0x6FE8) }.is_err()
            || scheduler.select_next_runnable() != Ok(stale)
            || !scheduler.block_current()
            || !scheduler.wake(stale)
            || !take_reschedule_request()
            || scheduler.select_next_runnable() != Ok(stale)
            || !scheduler.exit_current()
            || unsafe { scheduler.reap_exited(stale) }.is_err()
        {
            return false;
        }

        let replacement = match scheduler.create_task(0x1300, 0x8000, 0x9000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        replacement.shares_slot_with(stale)
            && replacement != stale
            && unsafe { scheduler.set_initial_stack(replacement, 0x8FE8) }.is_ok()
            && scheduler.select_next_runnable() == Ok(replacement)
            && scheduler.block_current()
            && !scheduler.wake(stale)
            && !reschedule_pending()
            && scheduler.state(stale).is_none()
            && scheduler.state(replacement) == Some(TaskState::Blocked)
            && scheduler.invariants_hold()
    }

    /// Verify blocked tasks become runnable only after wake and dispatch at a
    /// scheduler-safe point. Each case is a separate call frame so its large,
    /// fixed-capacity Scheduler value cannot inflate this coordinator's frame.
    pub fn block_wake_round_trip_self_test() -> bool {
        let _ = crate::serial_write("[TRACE] block/wake coordinator entered\n");
        let pending_before = take_reschedule_request();
        let valid = Self::block_wake_valid_round_trip_case();
        let _ = crate::serial_write("[TRACE] block/wake valid case returned\n");
        let unprepared = valid && Self::block_wake_unprepared_case();
        let _ = crate::serial_write("[TRACE] block/wake unprepared case returned\n");
        let stale_generation = unprepared && Self::block_wake_stale_generation_case();
        let timed_deadlines = stale_generation && Self::timed_block_deadline_self_test();
        if timed_deadlines {
            let _ = crate::serial_write("[ OK ] Scheduler timed-block deadlines reject ambiguity, expire wrap-safe and coalesce deferred wakeups\n");
        }
        let _ = crate::serial_write("[TRACE] block/wake stale-generation case returned\n");
        let _ = take_reschedule_request();
        if pending_before {
            request_reschedule();
        }
        valid && unprepared && stale_generation && timed_deadlines
    }

    /// Validate timed blocking, wraparound expiry and manual wake cancellation.
    #[inline(never)]
    fn timed_block_deadline_self_test() -> bool {
        let _ = take_reschedule_request();

        // A damaged unrelated scheduler field must be rejected before the
        // deadline API changes the current task from Running to Blocked.
        let mut corrupted = Self::new();
        let corrupted_task = match corrupted.create_task(0x1380, 0x9000, 0xA000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { corrupted.set_initial_stack(corrupted_task, 0x9FE8) }.is_err()
            || corrupted.select_next_runnable() != Ok(corrupted_task)
        {
            return false;
        }
        let original_cursor = corrupted.cursor;
        corrupted.cursor = MAX_TASKS;
        let rejected_without_mutation =
            corrupted.block_current_until(100, 105) == Err(SchedulerError::InvalidTransition)
                && corrupted.current() == Some(corrupted_task)
                && corrupted.state(corrupted_task) == Some(TaskState::Running)
                && corrupted.slots[corrupted_task.slot as usize].wake_deadline.is_none();
        corrupted.cursor = original_cursor;
        if !rejected_without_mutation || !corrupted.invariants_hold() {
            return false;
        }

        // The saved-stack timed variant must reject unrelated scheduler
        // corruption before publishing a new ESP or changing task state.
        let mut corrupted_with_stack = Self::new();
        let corrupted_stack_task = match corrupted_with_stack.create_task(0x13A0, 0xA000, 0xB000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { corrupted_with_stack.set_initial_stack(corrupted_stack_task, 0xAFE8) }.is_err()
            || corrupted_with_stack.select_next_runnable() != Ok(corrupted_stack_task)
        {
            return false;
        }
        let original_esp = corrupted_with_stack.context(corrupted_stack_task).map(|context| context.esp);
        corrupted_with_stack.cursor = MAX_TASKS;
        let stack_variant_rejected_without_mutation =
            corrupted_with_stack.block_current_until_with_stack(0xAFD8, 100, 105)
                == Err(SchedulerError::InvalidTransition)
                && corrupted_with_stack.current() == Some(corrupted_stack_task)
                && corrupted_with_stack.state(corrupted_stack_task) == Some(TaskState::Running)
                && corrupted_with_stack.context(corrupted_stack_task).map(|context| context.esp) == original_esp
                && corrupted_with_stack.slots[corrupted_stack_task.slot as usize].wake_deadline.is_none();
        corrupted_with_stack.cursor = 0;
        if !stack_variant_rejected_without_mutation || !corrupted_with_stack.invariants_hold() {
            return false;
        }

        // The metadata-only timed-block API must preserve the prior saved ESP:
        // the live ESP is published later by the architecture switch path.
        let scheduler = Self::reset_block_wake_test_scheduler();
        let metadata_only_task = match scheduler.create_task(0x13B0, 0xB000, 0xC000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { scheduler.set_initial_stack(metadata_only_task, 0xBFE8) }.is_err()
            || scheduler.select_next_runnable() != Ok(metadata_only_task)
        {
            return false;
        }
        let metadata_only_esp = scheduler.context(metadata_only_task).map(|context| context.esp);
        if scheduler.block_current_until(200, 205) != Ok(metadata_only_task)
            || scheduler.state(metadata_only_task) != Some(TaskState::Blocked)
            || scheduler.context(metadata_only_task).map(|context| context.esp) != metadata_only_esp
            || scheduler.wake_expired(204) != Ok(0)
            || scheduler.state(metadata_only_task) != Some(TaskState::Blocked)
            || scheduler.wake_expired(205) != Ok(1)
            || scheduler.state(metadata_only_task) != Some(TaskState::Ready)
            || !reschedule_pending()
            || !scheduler.invariants_hold()
            || !take_reschedule_request()
        {
            return false;
        }

        let scheduler = Self::reset_block_wake_test_scheduler();
        let task = match scheduler.create_task(0x1400, 0xA000, 0xB000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { scheduler.set_initial_stack(task, 0xAFE8) }.is_err()
            || scheduler.select_next_runnable() != Ok(task)
        {
            return false;
        }
        let before_esp = scheduler.context(task).map(|context| context.esp);
        if scheduler.block_current_until_with_stack(0xAFD8, 100, 100)
                != Err(SchedulerError::InvalidTransition)
            || scheduler.block_current_until_with_stack(0xAFD8, 100, 0x8000_0064)
                != Err(SchedulerError::InvalidTransition)
            // Invalid saved-stack input must be rejected before the Running
            // task's context or lifecycle state is modified.
            || scheduler.block_current_until_with_stack(0xDEAD, 100, 105)
                != Err(SchedulerError::InvalidStack)
            || scheduler.current() != Some(task)
            || scheduler.state(task) != Some(TaskState::Running)
            || scheduler.context(task).map(|context| context.esp) != before_esp
            || !scheduler.invariants_hold()
        {
            return false;
        }
        if scheduler.block_current_until_with_stack(0xAFD8, 100, 105) != Ok(task)
            || scheduler.state(task) != Some(TaskState::Blocked)
            || scheduler.wake_expired(104) != Ok(0)
            || scheduler.state(task) != Some(TaskState::Blocked)
            || reschedule_pending()
            || scheduler.wake_expired(105) != Ok(1)
            || scheduler.state(task) != Some(TaskState::Ready)
            || scheduler.wake_expired(106) != Ok(0)
            || !reschedule_pending()
            || !scheduler.invariants_hold()
        {
            return false;
        }
        if !take_reschedule_request()
            || scheduler.select_next_runnable() != Ok(task)
            || scheduler.block_current_until_with_stack(0xAFD8, u32::MAX - 2, 2) != Ok(task)
            || scheduler.wake_expired(1) != Ok(0)
            || scheduler.wake_expired(2) != Ok(1)
            || scheduler.state(task) != Some(TaskState::Ready)
            || !take_reschedule_request()
            || !scheduler.invariants_hold()
        {
            return false;
        }
        if scheduler.select_next_runnable() != Ok(task)
            || scheduler.block_current_until_with_stack(0xAFD8, 10, 20) != Ok(task)
            || !scheduler.wake(task)
            || scheduler.state(task) != Some(TaskState::Ready)
            || scheduler.wake_expired(30) != Ok(0)
            || !reschedule_pending()
            || !scheduler.invariants_hold()
        {
            return false;
        }
        if !take_reschedule_request() {
            return false;
        }

        // Multiple timed sleepers must expire as one safe-point batch. A
        // deadline that is still in the future must remain Blocked, and the
        // batch must publish only one coalesced deferred-reschedule signal.
        let scheduler = Self::reset_block_wake_test_scheduler();
        let first = match scheduler.create_task(0x1500, 0xC000, 0xD000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        let second = match scheduler.create_task(0x1600, 0xD000, 0xE000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        let third = match scheduler.create_task(0x1700, 0xE000, 0xF000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { scheduler.set_initial_stack(first, 0xCFE8) }.is_err()
            || unsafe { scheduler.set_initial_stack(second, 0xDFE8) }.is_err()
            || unsafe { scheduler.set_initial_stack(third, 0xEFE8) }.is_err()
        {
            return false;
        }

        for (expected, saved_esp, deadline) in [
            (first, 0xCFD8, 10),
            (second, 0xDFD8, 20),
            (third, 0xEFD8, 30),
        ] {
            if scheduler.select_next_runnable() != Ok(expected)
                || scheduler.block_current_until_with_stack(saved_esp, 0, deadline)
                    != Ok(expected)
                || scheduler.state(expected) != Some(TaskState::Blocked)
                || !scheduler.invariants_hold()
            {
                return false;
            }
        }

        if scheduler.current().is_some()
            || reschedule_pending()
            || scheduler.wake_expired(20) != Ok(2)
            || scheduler.state(first) != Some(TaskState::Ready)
            || scheduler.state(second) != Some(TaskState::Ready)
            || scheduler.state(third) != Some(TaskState::Blocked)
            || !reschedule_pending()
            || scheduler.wake_expired(29) != Ok(0)
            || scheduler.state(third) != Some(TaskState::Blocked)
            || !take_reschedule_request()
            || scheduler.wake_expired(30) != Ok(1)
            || scheduler.state(third) != Some(TaskState::Ready)
            || !reschedule_pending()
            || !scheduler.invariants_hold()
        {
            return false;
        }

        if !take_reschedule_request() {
            return false;
        }

        // Expiry is an all-or-nothing batch: a malformed saved frame in any
        // due sleeper must prevent earlier valid sleepers from being published
        // Ready. Restore the fixture afterwards and verify the whole batch.
        let scheduler = Self::reset_block_wake_test_scheduler();
        let first = match scheduler.create_task(0x1800, 0x11000, 0x12000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        let second = match scheduler.create_task(0x1900, 0x12000, 0x13000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { scheduler.set_initial_stack(first, 0x11FE8) }.is_err()
            || unsafe { scheduler.set_initial_stack(second, 0x12FE8) }.is_err()
            || scheduler.select_next_runnable() != Ok(first)
            || scheduler.block_current_until_with_stack(0x11FD8, 0, 10) != Ok(first)
            || scheduler.select_next_runnable() != Ok(second)
            || scheduler.block_current_until_with_stack(0x12FD8, 0, 20) != Ok(second)
        {
            return false;
        }
        let second_index = second.slot as usize;
        let second_saved_esp = scheduler.slots[second_index].context.esp;
        scheduler.slots[second_index].context.esp = 0xDEAD;
        if scheduler.wake_expired(20) != Err(SchedulerError::InvalidTransition)
            || scheduler.state(first) != Some(TaskState::Blocked)
            || scheduler.state(second) != Some(TaskState::Blocked)
            || reschedule_pending()
        {
            return false;
        }
        scheduler.slots[second_index].context.esp = second_saved_esp;
        if !scheduler.invariants_hold()
            || scheduler.wake_expired(20) != Ok(2)
            || scheduler.state(first) != Some(TaskState::Ready)
            || scheduler.state(second) != Some(TaskState::Ready)
            || !reschedule_pending()
            || !scheduler.invariants_hold()
        {
            return false;
        }

        if !take_reschedule_request() {
            return false;
        }

        // Multiple deadlines that straddle u32::MAX must retain their order.
        // Expiring the first must not wake the second early after wraparound.
        let scheduler = Self::reset_block_wake_test_scheduler();
        let before_wrap = match scheduler.create_task(0x1A00, 0x14000, 0x15000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        let after_wrap = match scheduler.create_task(0x1B00, 0x15000, 0x16000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { scheduler.set_initial_stack(before_wrap, 0x14FE8) }.is_err()
            || unsafe { scheduler.set_initial_stack(after_wrap, 0x15FE8) }.is_err()
            || scheduler.select_next_runnable() != Ok(before_wrap)
            || scheduler.block_current_until_with_stack(
                0x14FD8, u32::MAX - 3, u32::MAX - 1,
            ) != Ok(before_wrap)
            || scheduler.select_next_runnable() != Ok(after_wrap)
            || scheduler.block_current_until_with_stack(
                0x15FD8, u32::MAX - 3, 1,
            ) != Ok(after_wrap)
            || scheduler.wake_expired(u32::MAX - 2) != Ok(0)
            || scheduler.state(before_wrap) != Some(TaskState::Blocked)
            || scheduler.state(after_wrap) != Some(TaskState::Blocked)
            || scheduler.wake_expired(u32::MAX - 1) != Ok(1)
            || scheduler.state(before_wrap) != Some(TaskState::Ready)
            || scheduler.state(after_wrap) != Some(TaskState::Blocked)
            || !take_reschedule_request()
            || scheduler.wake_expired(0) != Ok(0)
            || scheduler.state(after_wrap) != Some(TaskState::Blocked)
            || scheduler.wake_expired(1) != Ok(1)
            || scheduler.state(after_wrap) != Some(TaskState::Ready)
            || !reschedule_pending()
            || !scheduler.invariants_hold()
        {
            return false;
        }

        if !take_reschedule_request() {
            return false;
        }

        // The scheduler accepts the largest unambiguous future interval and
        // rejects the first ambiguous one without mutating the Running task.
        let scheduler = Self::reset_block_wake_test_scheduler();
        let boundary_task = match scheduler.create_task(0x1C00, 0x16000, 0x17000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { scheduler.set_initial_stack(boundary_task, 0x16FE8) }.is_err()
            || scheduler.select_next_runnable() != Ok(boundary_task)
        {
            return false;
        }
        let boundary_esp = scheduler.context(boundary_task).map(|context| context.esp);
        let ambiguous_deadline = 100u32.wrapping_add(i32::MAX as u32).wrapping_add(1);
        if scheduler.block_current_until_with_stack(
            0x16FD8, 100, ambiguous_deadline,
        ) != Err(SchedulerError::InvalidTransition)
            || scheduler.current() != Some(boundary_task)
            || scheduler.state(boundary_task) != Some(TaskState::Running)
            || scheduler.context(boundary_task).map(|context| context.esp) != boundary_esp
            || scheduler.slots[boundary_task.slot as usize].wake_deadline.is_some()
            || !scheduler.invariants_hold()
        {
            return false;
        }
        let maximum_deadline = 100u32.wrapping_add(i32::MAX as u32);
        if scheduler.block_current_until_with_stack(
            0x16FD8, 100, maximum_deadline,
        ) != Ok(boundary_task)
            || scheduler.state(boundary_task) != Some(TaskState::Blocked)
            || scheduler.wake_expired(maximum_deadline.wrapping_sub(1)) != Ok(0)
            || scheduler.state(boundary_task) != Some(TaskState::Blocked)
            || scheduler.wake_expired(maximum_deadline) != Ok(1)
            || scheduler.state(boundary_task) != Some(TaskState::Ready)
            || !reschedule_pending()
            || !scheduler.invariants_hold()
        {
            return false;
        }

        take_reschedule_request()
    }

    /// Ensure an active task cannot be reaped while it still owns the CPU.
    ///
    /// This metadata-only test selects a caller-owned task without executing
    /// its stack, then verifies reaping rejects the current ID without
    /// modifying scheduler state.
    pub fn current_task_cannot_be_reaped_self_test() -> bool {
        let mut scheduler = Self::new();
        let task = match scheduler.create_task(0x1000, 0x2000, 0x3000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { scheduler.select_next_unchecked() } != Ok(task) {
            return false;
        }

        let rejected = unsafe { scheduler.reap_exited(task) }
            == Err(SchedulerError::CurrentTaskActive);
        rejected
            && scheduler.current == Some(task)
            && scheduler.state(task) == Some(TaskState::Running)
            && scheduler.context(task).is_some()
            && scheduler.stack_bounds(task) == Some((0x2000, 0x3000))
            && scheduler.invariants_hold()
    }

    /// Verify a batch reap retires every exited caller-owned task exactly once.
    ///
    /// The test uses synthetic stack addresses and metadata-only selection;
    /// no task stack is executed or dereferenced by the scheduler test.
    pub fn reap_all_exited_self_test() -> bool {
        let mut scheduler = Self::new();
        let specs = [
            (0x1000, 0x2000, 0x3000, 0x2FE8),
            (0x1100, 0x4000, 0x5000, 0x4FE8),
            (0x1200, 0x6000, 0x7000, 0x6FE8),
            (0x1300, 0x8000, 0x9000, 0x8FE8),
        ];
        let mut ids = [None; 4];

        for (index, (entry, bottom, top, saved_esp)) in specs.iter().copied().enumerate() {
            let id = match scheduler.create_task(entry, bottom, top) {
                Ok(id) => id,
                Err(_) => return false,
            };
            if unsafe { scheduler.set_initial_stack(id, saved_esp) }.is_err() {
                return false;
            }
            ids[index] = Some(id);
        }

        // Retire the first three tasks, then leave the fourth Running while
        // the batch reaper releases only the Exited records.
        for expected in ids[..3].iter().flatten().copied() {
            if unsafe { scheduler.select_next_unchecked() } != Ok(expected)
                || !scheduler.exit_current()
                || !scheduler.invariants_hold()
            {
                return false;
            }
        }

        let survivor = match ids[3] {
            Some(id) => id,
            None => return false,
        };
        if unsafe { scheduler.select_next_unchecked() } != Ok(survivor)
            || scheduler.state(survivor) != Some(TaskState::Running)
            || scheduler.current != Some(survivor)
            || !scheduler.invariants_hold()
        {
            return false;
        }

        let reaped = unsafe { scheduler.reap_all_exited() };
        if reaped != Ok(3)
            || scheduler.slots.iter().filter(|slot| slot.state == TaskState::Empty).count()
                != MAX_TASKS - 1
            || scheduler.state(survivor) != Some(TaskState::Running)
            || scheduler.current != Some(survivor)
            || !scheduler.saved_stack_is_valid(survivor)
            || scheduler.stack_bounds(survivor) != Some((0x8000, 0x9000))
            || !ids[..3].iter().flatten().all(|id| {
                scheduler.state(*id).is_none()
                    && scheduler.context(*id).is_none()
                    && scheduler.stack_bounds(*id).is_none()
            })
            || !scheduler.invariants_hold()
            || unsafe { scheduler.reap_all_exited() } != Ok(0)
            || scheduler.state(survivor) != Some(TaskState::Running)
            || scheduler.current != Some(survivor)
            || !scheduler.invariants_hold()
        {
            return false;
        }

        // Reuse the first reclaimed slot and prove its new generation cannot
        // be reached or reaped through any stale ID from the completed batch.
        let replacement = match scheduler.create_task(0x1400, 0xA000, 0xB000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { scheduler.set_initial_stack(replacement, 0xAFE8) }.is_err() {
            return false;
        }
        let stale = match ids[0] {
            Some(id) => id,
            None => return false,
        };
        if !replacement.shares_slot_with(stale)
            || replacement == stale
            || scheduler.state(stale).is_some()
            || scheduler.context(stale).is_some()
            || scheduler.stack_bounds(stale).is_some()
            || unsafe { scheduler.reap_exited(stale) } != Err(SchedulerError::InvalidTask)
            || scheduler.state(replacement) != Some(TaskState::Ready)
            || !scheduler.saved_stack_is_valid(replacement)
            || scheduler.stack_bounds(replacement) != Some((0xA000, 0xB000))
            || scheduler.state(survivor) != Some(TaskState::Running)
            || scheduler.current != Some(survivor)
            || !scheduler.invariants_hold()
        {
            return false;
        }

        // The metadata-only test has finished observing the active survivor.
        // Yield it before asserting the final dormant scheduler state.
        scheduler.yield_current()
            && scheduler.state(survivor) == Some(TaskState::Ready)
            && scheduler.current.is_none()
            && scheduler.invariants_hold()
    }

    /// A failed batch preflight must not partially clear otherwise valid Exited slots.
    /// Corrupting the round-robin cursor makes the scheduler invalid before any
    /// stack release or slot mutation is allowed to begin.
    pub fn reap_all_exited_preflight_self_test() -> bool {
        let mut scheduler = Self::new();
        let specs = [
            (0x1000, 0x2000, 0x3000, 0x2FE8),
            (0x1100, 0x4000, 0x5000, 0x4FE8),
        ];
        let mut ids = [None; 2];

        for (index, (entry, bottom, top, saved_esp)) in specs.iter().copied().enumerate() {
            let id = match scheduler.create_task(entry, bottom, top) {
                Ok(id) => id,
                Err(_) => return false,
            };
            if unsafe { scheduler.set_initial_stack(id, saved_esp) }.is_err() {
                return false;
            }
            ids[index] = Some(id);
        }

        // Metadata-only selection is safe here because no synthetic stack is
        // ever passed to the architecture context-switch routine.
        for expected in ids.iter().flatten().copied() {
            if unsafe { scheduler.select_next_unchecked() } != Ok(expected)
                || !scheduler.exit_current()
            {
                return false;
            }
        }

        // First corrupt one Exited task's saved ESP while keeping the other
        // task valid. The whole batch must fail preflight before clearing either
        // slot; restoring the frame must make the same batch reclaimable.
        let first = match ids[0] {
            Some(id) => id,
            None => return false,
        };
        let second = match ids[1] {
            Some(id) => id,
            None => return false,
        };
        let first_index = first.slot as usize;
        let second_index = second.slot as usize;
        let original_first_esp = scheduler.slots[first_index].context.esp;
        let original_second_esp = scheduler.slots[second_index].context.esp;
        let invalid_esp = scheduler.slots[first_index].stack_bottom
            .saturating_sub(INITIAL_CONTEXT_BYTES);
        scheduler.slots[first_index].context.esp = invalid_esp;
        let invalid_frame_rejected_without_mutation = !scheduler.invariants_hold()
            && unsafe { scheduler.reap_all_exited() }
                == Err(SchedulerError::InvalidTransition)
            && scheduler.current.is_none()
            && scheduler.state(first) == Some(TaskState::Exited)
            && scheduler.state(second) == Some(TaskState::Exited)
            && scheduler.context(first).map_or(false, |context| context.esp == invalid_esp)
            && scheduler.context(second).map_or(false, |context| {
                context.esp == original_second_esp
            })
            && scheduler.stack_bounds(first).is_some()
            && scheduler.stack_bounds(second).is_some();
        scheduler.slots[first_index].context.esp = original_first_esp;

        let original_cursor = scheduler.cursor;
        scheduler.cursor = MAX_TASKS;
        let invalid_cursor_rejected_without_mutation = unsafe { scheduler.reap_all_exited() }
            == Err(SchedulerError::InvalidTransition)
            && ids.iter().flatten().all(|id| {
                scheduler.state(*id) == Some(TaskState::Exited)
                    && scheduler.context(*id).is_some()
                    && scheduler.stack_bounds(*id).is_some()
            })
            && scheduler.current.is_none();

        scheduler.cursor = original_cursor;
        invalid_frame_rejected_without_mutation
            && invalid_cursor_rejected_without_mutation
            && scheduler.invariants_hold()
            && unsafe { scheduler.reap_all_exited() } == Ok(2)
            && ids.iter().flatten().all(|id| {
                scheduler.state(*id).is_none()
                    && scheduler.context(*id).is_none()
                    && scheduler.stack_bounds(*id).is_none()
            })
            && scheduler.invariants_hold()
    }

    /// A lost pool handle must be detected before batch reaping can leak its stack.
    /// The ownership tag is independent of the handle so a corrupted None cannot
    /// make a pool allocation look like a caller-owned stack.
    pub fn reap_all_exited_pool_handle_preflight_self_test() -> bool {
        let pool_count_before = crate::task_stack::in_use_count();
        if pool_count_before > crate::task_stack::STACK_CAPACITY - 2
            || !crate::task_stack::invariants_hold()
        {
            return false;
        }
        let mut scheduler = Self::new();
        let first = match unsafe { scheduler.create_task_with_pool_stack(0x1000) } {
            Ok(id) => id,
            Err(_) => return false,
        };
        let second = match unsafe { scheduler.create_task_with_pool_stack(0x1100) } {
            Ok(id) => id,
            Err(_) => return false,
        };
        if crate::task_stack::in_use_count() != pool_count_before + 2
            || !scheduler.invariants_hold()
        {
            return false;
        }
        // This is a metadata-only reclamation test: mark both prepared records
        // Exited directly instead of dispatching their stacks or modeling a
        // context switch that the self-test does not actually perform.
        scheduler.slots[first.slot as usize].state = TaskState::Exited;
        scheduler.slots[second.slot as usize].state = TaskState::Exited;
        if !scheduler.invariants_hold() {
            return false;
        }

        let first_index = first.slot as usize;
        let original_handle = scheduler.slots[first_index].stack_handle;
        if original_handle.is_none() || !scheduler.slots[first_index].stack_pool_owned {
            return false;
        }
        scheduler.slots[first_index].stack_handle = None;
        let missing_handle_rejected_atomically = !scheduler.invariants_hold()
            && unsafe { scheduler.reap_all_exited() }
                == Err(SchedulerError::InvalidTransition)
            && scheduler.state(first) == Some(TaskState::Exited)
            && scheduler.state(second) == Some(TaskState::Exited)
            && scheduler.slots[first_index].stack_pool_owned
            && crate::task_stack::in_use_count() == pool_count_before + 2
            && crate::task_stack::invariants_hold();
        scheduler.slots[first_index].stack_handle = original_handle;

        missing_handle_rejected_atomically
            && scheduler.invariants_hold()
            && unsafe { scheduler.reap_all_exited() } == Ok(2)
            && scheduler.state(first).is_none()
            && scheduler.state(second).is_none()
            && crate::task_stack::in_use_count() == pool_count_before
            && crate::task_stack::invariants_hold()
            && scheduler.invariants_hold()
    }

    /// Verify dispatch proposals are rejected after their saved frame changes,
    /// and that a successfully committed proposal cannot be replayed.
    pub fn dispatch_plan_revalidation_self_test() -> bool {
        let mut stale_scheduler = Self::new();
        let stale_task = match stale_scheduler.create_task(0x1000, 0x2000, 0x3000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { stale_scheduler.set_initial_stack(stale_task, 0x2FE8) }.is_err() {
            return false;
        }
        let stale_plan = match stale_scheduler.plan_next_runnable() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        // Keep the replacement frame in the same owned stack interval while
        // invalidating the snapshot captured by the original proposal.
        if unsafe { stale_scheduler.set_initial_stack(stale_task, 0x2FD8) }.is_err()
            || stale_scheduler.commit_dispatch_plan(stale_plan)
                != Err(SchedulerError::InvalidTransition)
            || stale_scheduler.current.is_some()
            || stale_scheduler.state(stale_task) != Some(TaskState::Ready)
            || stale_scheduler.context(stale_task).map_or(true, |context| context.esp != 0x2FD8)
            || !stale_scheduler.invariants_hold()
        {
            return false;
        }

        // A Ready task can become Blocked after a proposal is prepared.
        // The scheduler remains internally valid, but the stale proposal must
        // not revive a task whose lifecycle state has changed.
        let mut blocked_scheduler = Self::new();
        let blocked_task = match blocked_scheduler.create_task(0x1040, 0x2400, 0x3400) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { blocked_scheduler.set_initial_stack(blocked_task, 0x33E8) }.is_err() {
            return false;
        }
        let blocked_plan = match blocked_scheduler.plan_next_runnable() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        let blocked_index = blocked_task.slot as usize;
        blocked_scheduler.slots[blocked_index].state = TaskState::Blocked;
        let blocked_plan_rejected = blocked_scheduler.invariants_hold()
            && blocked_scheduler.commit_dispatch_plan(blocked_plan)
                == Err(SchedulerError::InvalidTransition)
            && blocked_scheduler.current.is_none()
            && blocked_scheduler.state(blocked_task) == Some(TaskState::Blocked)
            && blocked_scheduler.invariants_hold();
        if !blocked_plan_rejected {
            return false;
        }

        // EFLAGS is part of the saved-context snapshot too. Changing only IF
        // to another ABI-valid value must invalidate the original proposal.
        let mut flags_scheduler = Self::new();
        let flags_task = match flags_scheduler.create_task(0x1060, 0x2600, 0x3600) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { flags_scheduler.set_initial_stack(flags_task, 0x35E8) }.is_err() {
            return false;
        }
        let flags_plan = match flags_scheduler.plan_next_runnable() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        let flags_index = flags_task.slot as usize;
        flags_scheduler.slots[flags_index].context.eflags ^= 0x200;
        if !flags_scheduler.invariants_hold()
            || flags_scheduler.commit_dispatch_plan(flags_plan)
                != Err(SchedulerError::InvalidTransition)
            || flags_scheduler.current.is_some()
            || flags_scheduler.state(flags_task) != Some(TaskState::Ready)
            || flags_scheduler.context(flags_task).map_or(true, |context| context.eflags != 0x202)
            || !flags_scheduler.invariants_hold()
        {
            return false;
        }

        // A plan is bound to the round-robin cursor that selected it. If the
        // cursor advances after planning, the old proposal must not commit.
        let mut cursor_scheduler = Self::new();
        let cursor_task = match cursor_scheduler.create_task(0x1080, 0x2200, 0x3200) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { cursor_scheduler.set_initial_stack(cursor_task, 0x31E8) }.is_err() {
            return false;
        }
        let cursor_plan = match cursor_scheduler.plan_next_runnable() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        cursor_scheduler.cursor = (cursor_scheduler.cursor + 1) % MAX_TASKS;
        if cursor_scheduler.commit_dispatch_plan(cursor_plan)
                != Err(SchedulerError::InvalidTransition)
            || cursor_scheduler.current.is_some()
            || cursor_scheduler.state(cursor_task) != Some(TaskState::Ready)
            || !cursor_scheduler.invariants_hold()
        {
            return false;
        }

        let mut replay_scheduler = Self::new();
        let replay_task = match replay_scheduler.create_task(0x1100, 0x4000, 0x5000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { replay_scheduler.set_initial_stack(replay_task, 0x4FE8) }.is_err() {
            return false;
        }
        let replay_plan = match replay_scheduler.plan_next_runnable() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        if replay_scheduler.commit_dispatch_plan(replay_plan) != Ok(replay_task)
            || replay_scheduler.commit_dispatch_plan(replay_plan)
                != Err(SchedulerError::InvalidTransition)
            || replay_scheduler.current != Some(replay_task)
            || replay_scheduler.state(replay_task) != Some(TaskState::Running)
            || !replay_scheduler.invariants_hold()
        {
            return false;
        }

        // Even identical task IDs and stack metadata must not let a dispatch
        // proposal created by one Scheduler instance commit on another.
        let mut source_scheduler = Self::new();
        let source_task = match source_scheduler.create_task(0x1200, 0x6000, 0x7000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { source_scheduler.set_initial_stack(source_task, 0x6FE8) }.is_err() {
            return false;
        }
        let foreign_plan = match source_scheduler.plan_next_runnable() {
            Ok(plan) => plan,
            Err(_) => return false,
        };

        let mut target_scheduler = Self::new();
        let target_task = match target_scheduler.create_task(0x1200, 0x6000, 0x7000) {
            Ok(id) if id == source_task => id,
            _ => return false,
        };
        if unsafe { target_scheduler.set_initial_stack(target_task, 0x6FE8) }.is_err() {
            return false;
        }

        let foreign_plan_rejected = target_scheduler.commit_dispatch_plan(foreign_plan)
            == Err(SchedulerError::InvalidTransition)
            && target_scheduler.current.is_none()
            && target_scheduler.state(target_task) == Some(TaskState::Ready)
            && target_scheduler.context(target_task).map_or(false, |context| context.esp == 0x6FE8)
            && target_scheduler.invariants_hold()
            && source_scheduler.current.is_none()
            && source_scheduler.state(source_task) == Some(TaskState::Ready)
            && source_scheduler.invariants_hold();
        if !foreign_plan_rejected {
            return false;
        }

        // An idle fallback proposal becomes stale if a task becomes runnable
        // before commit. The failed commit must leave both execution domains
        // untouched so the caller can prepare a normal task dispatch instead.
        let mut idle_scheduler = Self::new();
        if unsafe {
            idle_scheduler.register_idle_context(0x8000, 0x9000, 0x8FE8, 0x202)
        }.is_err() {
            return false;
        }
        let idle_plan = match idle_scheduler.plan_idle_dispatch() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        let runnable_task = match idle_scheduler.create_task(0x1300, 0xA000, 0xB000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { idle_scheduler.set_initial_stack(runnable_task, 0xAFE8) }.is_err()
            || idle_scheduler.commit_idle_dispatch_plan(idle_plan)
                != Err(SchedulerError::InvalidTransition)
            || idle_scheduler.current.is_some()
            || idle_scheduler.idle_running
            || idle_scheduler.state(runnable_task) != Some(TaskState::Ready)
            || !idle_scheduler.invariants_hold()
        {
            return false;
        }

        // Idle proposals are also bound to the Scheduler instance that
        // created them, even when another instance has identical idle metadata.
        let mut idle_source = Self::new();
        if unsafe { idle_source.register_idle_context(0xC000, 0xD000, 0xCFE8, 0x202) }.is_err() {
            return false;
        }
        let foreign_idle_plan = match idle_source.plan_idle_dispatch() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        let mut idle_target = Self::new();
        if unsafe { idle_target.register_idle_context(0xC000, 0xD000, 0xCFE8, 0x202) }.is_err()
            || idle_target.commit_idle_dispatch_plan(foreign_idle_plan)
                != Err(SchedulerError::InvalidTransition)
            || idle_target.idle_running
            || idle_target.current.is_some()
            || !idle_target.invariants_hold()
            || idle_source.idle_running
            || !idle_source.invariants_hold()
        {
            return false;
        }

        // Once idle execution has been committed and then safely unregistered,
        // a previously issued plan must not resurrect the removed stack.
        let mut retired_idle_scheduler = Self::new();
        if unsafe {
            retired_idle_scheduler.register_idle_context(0xE000, 0xF000, 0xEFE8, 0x202)
        }.is_err() {
            return false;
        }
        let retired_idle_plan = match retired_idle_scheduler.plan_idle_dispatch() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        if retired_idle_scheduler.commit_idle_dispatch_plan(retired_idle_plan) != Ok(0xEFE8)
            || unsafe { retired_idle_scheduler.unregister_idle_context() }.is_err()
            || retired_idle_scheduler.idle_context.is_some()
            || retired_idle_scheduler.idle_running
            || retired_idle_scheduler.commit_idle_dispatch_plan(retired_idle_plan)
                != Err(SchedulerError::InvalidTransition)
            || retired_idle_scheduler.current.is_some()
            || !retired_idle_scheduler.invariants_hold()
        {
            return false;
        }
        // Re-register the exact same metadata to exercise the ABA case: field
        // equality and scheduler identity alone must not revive the old plan.
        if unsafe {
            retired_idle_scheduler.register_idle_context(0xE000, 0xF000, 0xEFE8, 0x202)
        }.is_err()
            || retired_idle_scheduler.commit_idle_dispatch_plan(retired_idle_plan)
                != Err(SchedulerError::InvalidTransition)
            || retired_idle_scheduler.idle_running
            || retired_idle_scheduler.current.is_some()
            || !retired_idle_scheduler.invariants_hold()
        {
            return false;
        }
        let replacement_idle_plan = match retired_idle_scheduler.plan_idle_dispatch() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        if retired_idle_scheduler.commit_idle_dispatch_plan(replacement_idle_plan) != Ok(0xEFE8)
            || !retired_idle_scheduler.idle_running
            || !retired_idle_scheduler.invariants_hold()
        {
            return false;
        }

        // A still-registered idle context may be rebuilt at a different
        // valid frame address after a plan was issued. The old proposal must
        // not commit against the replacement frame, even on the same
        // Scheduler instance and within the same stack allocation.
        let mut changed_idle_scheduler = Self::new();
        if unsafe {
            changed_idle_scheduler.register_idle_context(0xE000, 0xF000, 0xEFE8, 0x202)
        }.is_err() {
            return false;
        }
        let changed_idle_plan = match changed_idle_scheduler.plan_idle_dispatch() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        changed_idle_scheduler.idle_context = Some(IdleContext {
            saved_esp: 0xEFD8,
            stack_bottom: 0xE000,
            stack_top: 0xF000,
            eflags: 0x202,
        });
        if !changed_idle_scheduler.invariants_hold()
            || changed_idle_scheduler.commit_idle_dispatch_plan(changed_idle_plan)
                != Err(SchedulerError::InvalidTransition)
            || changed_idle_scheduler.idle_running
            || changed_idle_scheduler.current.is_some()
            || changed_idle_scheduler.idle_context.map_or(true, |idle| idle.saved_esp != 0xEFD8)
            || !changed_idle_scheduler.invariants_hold()
        {
            return false;
        }

        // A live registration with a zeroed generation is corrupted metadata:
        // fail closed rather than allowing a plan to commit under the sentinel.
        let mut zero_generation_scheduler = Self::new();
        if unsafe {
            zero_generation_scheduler.register_idle_context(0xE000, 0xF000, 0xEFE8, 0x202)
        }.is_err() {
            return false;
        }
        let zero_generation_plan = match zero_generation_scheduler.plan_idle_dispatch() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        zero_generation_scheduler.idle_generation = 0;
        if zero_generation_scheduler.invariants_hold()
            || zero_generation_scheduler.commit_idle_dispatch_plan(zero_generation_plan)
                != Err(SchedulerError::InvalidTransition)
            || zero_generation_scheduler.idle_running
            || zero_generation_scheduler.current.is_some()
        {
            return false;
        }

        // Exhaustion must reject registration before publishing any context.
        let mut exhausted_idle_scheduler = Self::new();
        exhausted_idle_scheduler.idle_generation = u64::MAX;
        if unsafe {
            exhausted_idle_scheduler.register_idle_context(0xE000, 0xF000, 0xEFE8, 0x202)
        } != Err(SchedulerError::GenerationExhausted)
            || exhausted_idle_scheduler.idle_context.is_some()
            || exhausted_idle_scheduler.idle_running
            || exhausted_idle_scheduler.idle_generation != u64::MAX
            || !exhausted_idle_scheduler.invariants_hold()
        {
            return false;
        }
        true
    }

    /// Verify that scheduler-wide invariants fail closed on corrupted task metadata.
    pub fn metadata_corruption_self_test() -> bool {
        let mut scheduler = Self::new();
        let first = match scheduler.create_task(0x1000, 0x2000, 0x3000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        let second = match scheduler.create_task(0x1100, 0x4000, 0x5000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if !scheduler.invariants_hold() {
            return false;
        }

        // Live generations must be unique even when both slots are otherwise
        // valid and the allocator's next generation remains ahead of them.
        let second_index = second.slot as usize;
        scheduler.slots[second_index].generation = first.generation;
        let duplicate_generation_rejected = !scheduler.invariants_hold();
        scheduler.slots[second_index].generation = second.generation;
        if !duplicate_generation_rejected || !scheduler.invariants_hold() {
            return false;
        }

        // Two live task stacks may never overlap, including when corruption
        // changes only one endpoint while leaving each interval well-formed.
        let original_bottom = scheduler.slots[second_index].stack_bottom;
        scheduler.slots[second_index].stack_bottom = 0x2800;
        let overlapping_stack_rejected = !scheduler.invariants_hold();
        scheduler.slots[second_index].stack_bottom = original_bottom;
        if !overlapping_stack_rejected || !scheduler.invariants_hold() {
            return false;
        }

        // A live slot cannot claim a generation that the allocator has not
        // issued yet; restoring the authentic value must recover validity.
        scheduler.slots[second_index].generation = scheduler.next_generation;
        let future_generation_rejected = !scheduler.invariants_hold();
        scheduler.slots[second_index].generation = second.generation;
        if !future_generation_rejected || !scheduler.invariants_hold() {
            return false;
        }

        // Prepare a valid saved frame so corruption of the saved ESP can
        // be tested independently from an uninitialized task context.
        let valid_esp = 0x5000 - INITIAL_CONTEXT_BYTES;
        if unsafe { scheduler.set_initial_stack(second, valid_esp) }.is_err()
            || !scheduler.invariants_hold()
        {
            return false;
        }

        // A saved context frame must remain aligned and fully contained in
        // its owning stack interval.
        scheduler.slots[second_index].context.esp = valid_esp + 1;
        let misaligned_saved_stack_rejected = !scheduler.invariants_hold();
        scheduler.slots[second_index].context.esp = valid_esp;
        if !misaligned_saved_stack_rejected || !scheduler.invariants_hold() {
            return false;
        }

        // EFLAGS reserved/forbidden bits must never enter a dispatchable
        // task context, even when its stack frame is otherwise valid.
        let original_eflags = scheduler.slots[second_index].context.eflags;
        scheduler.slots[second_index].context.eflags = original_eflags | 0x400;
        let forbidden_eflags_rejected = !scheduler.invariants_hold();
        scheduler.slots[second_index].context.eflags = original_eflags;
        if !forbidden_eflags_rejected || !scheduler.invariants_hold() {
            return false;
        }

        // The stack interval itself must remain non-empty and non-overflowing.
        let original_top = scheduler.slots[second_index].stack_top;
        scheduler.slots[second_index].stack_top = scheduler.slots[second_index].stack_bottom;
        let malformed_bounds_rejected = !scheduler.invariants_hold();
        scheduler.slots[second_index].stack_top = original_top;
        if !malformed_bounds_rejected || !scheduler.invariants_hold() {
            return false;
        }

        // The round-robin cursor is trusted indexing metadata and must be
        // rejected before any scheduler operation can use it.
        let original_cursor = scheduler.cursor;
        scheduler.cursor = MAX_TASKS;
        let invalid_cursor_rejected = !scheduler.invariants_hold();
        scheduler.cursor = original_cursor;
        if !invalid_cursor_rejected || !scheduler.invariants_hold() {
            return false;
        }

        // An empty slot that was previously used must not be mistaken for a
        // never-used slot if corruption erases its retained generation.
        let mut history_scheduler = Self::new();
        let retired = match history_scheduler.create_task(0x1200, 0x6000, 0x7000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { history_scheduler.set_initial_stack(retired, 0x6FE8) }.is_err()
            || history_scheduler.select_next_runnable() != Ok(retired)
            || !history_scheduler.exit_current()
            || unsafe { history_scheduler.reap_exited(retired) }.is_err()
        {
            return false;
        }
        let retired_index = retired.slot as usize;
        if history_scheduler.state(retired).is_some()
            || !history_scheduler.generation_issued[retired_index]
            || history_scheduler.generation_history[retired_index] != retired.generation
            || !history_scheduler.invariants_hold()
        {
            return false;
        }
        history_scheduler.generation_history[retired_index] = 0;
        let erased_history_rejected = !history_scheduler.invariants_hold();
        history_scheduler.generation_history[retired_index] = retired.generation;
        if !erased_history_rejected || !history_scheduler.invariants_hold() {
            return false;
        }

        // Conversely, a nonzero historical generation must never be accepted
        // if its issued marker is cleared or if it aliases another slot.
        history_scheduler.generation_issued[retired_index] = false;
        let missing_issued_marker_rejected = !history_scheduler.invariants_hold();
        history_scheduler.generation_issued[retired_index] = true;
        if !missing_issued_marker_rejected || !history_scheduler.invariants_hold() {
            return false;
        }

        let replacement = match history_scheduler.create_task(0x1210, 0x8000, 0x9000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if !replacement.shares_slot_with(retired)
            || replacement.generation == retired.generation
            || !history_scheduler.invariants_hold()
        {
            return false;
        }
        true
    }

    /// Distinguish an empty runnable set from corrupted scheduler metadata.
    pub fn dispatch_planning_error_self_test() -> bool {
        let mut scheduler = Self::new();
        if scheduler.plan_next_runnable() != Err(SchedulerError::NoRunnableTask)
            || scheduler.select_next_runnable() != Err(SchedulerError::NoRunnableTask)
            || scheduler.current.is_some()
            || !scheduler.invariants_hold()
        {
            return false;
        }

        // A Ready task without a complete saved frame is not dispatchable.
        // Both planning and selection must report an empty runnable set while
        // preserving the task's Ready state and the scheduler's ownership.
        let unprepared = match scheduler.create_task(0x1000, 0x2000, 0x3000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if scheduler.plan_next_runnable() != Err(SchedulerError::NoRunnableTask)
            || scheduler.select_next_runnable() != Err(SchedulerError::NoRunnableTask)
            || scheduler.current.is_some()
            || scheduler.state(unprepared) != Some(TaskState::Ready)
            || scheduler.context(unprepared).map_or(true, |context| context.esp != 0)
            || !scheduler.invariants_hold()
        {
            return false;
        }

        // Deliberately corrupt only the round-robin cursor. Planning and
        // selection must not misreport an invariant violation as idle.
        scheduler.cursor = MAX_TASKS;
        scheduler.plan_next_runnable() == Err(SchedulerError::InvalidTransition)
            && scheduler.select_next_runnable() == Err(SchedulerError::InvalidTransition)
            && scheduler.current.is_none()
            && scheduler.state(unprepared) == Some(TaskState::Ready)
    }

    /// Verify the live ESP-slot accessor follows the active execution owner.
    pub fn current_execution_saved_esp_ptr_self_test() -> bool {
        let mut idle_scheduler = Self::new();
        if idle_scheduler.current_execution_saved_esp_ptr().is_some()
            || idle_scheduler.current_saved_esp_ptr().is_some()
            || unsafe { idle_scheduler.register_idle_context(0x8000, 0x9000, 0x8FE8, 0x202) }.is_err()
            || idle_scheduler.current_execution_saved_esp_ptr().is_some()
            || idle_scheduler.current_saved_esp_ptr().is_some()
        {
            return false;
        }
        let idle_plan = match idle_scheduler.plan_idle_dispatch() {
            Ok(plan) => plan,
            Err(_) => return false,
        };
        if idle_scheduler.commit_idle_dispatch_plan(idle_plan) != Ok(0x8FE8) {
            return false;
        }
        let idle_ptr = match idle_scheduler.current_execution_saved_esp_ptr() {
            Some(ptr) => ptr,
            None => return false,
        };
        let expected_idle_ptr = match idle_scheduler.idle_context.as_mut() {
            Some(idle) => core::ptr::addr_of_mut!(idle.saved_esp),
            None => return false,
        };
        if idle_ptr != expected_idle_ptr || unsafe { core::ptr::read_volatile(idle_ptr) } != 0x8FE8
            || !idle_scheduler.invariants_hold()
        {
            return false;
        }

        let mut task_scheduler = Self::new();
        let task = match task_scheduler.create_task(0x1000, 0xA000, 0xB000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { task_scheduler.set_initial_stack(task, 0xAFE8) }.is_err()
            || task_scheduler.select_next_runnable() != Ok(task)
        {
            return false;
        }
        let task_ptr = match task_scheduler.current_execution_saved_esp_ptr() {
            Some(ptr) => ptr,
            None => return false,
        };
        let task_index = task.slot as usize;
        let expected_task_ptr = core::ptr::addr_of_mut!(task_scheduler.slots[task_index].context.esp);
        let task_only_ptr = match task_scheduler.current_saved_esp_ptr() {
            Some(ptr) => ptr,
            None => return false,
        };
        if task_ptr != expected_task_ptr
            || task_only_ptr != expected_task_ptr
            || unsafe { core::ptr::read_volatile(task_ptr) } != 0xAFE8
            || !task_scheduler.invariants_hold()
        {
            return false;
        }

        // Once the task exits, neither accessor may expose its retired ESP slot.
        if !task_scheduler.exit_current()
            || task_scheduler.current_saved_esp_ptr().is_some()
            || task_scheduler.current_execution_saved_esp_ptr().is_some()
            || !task_scheduler.invariants_hold()
        {
            return false;
        }

        task_scheduler.cursor = MAX_TASKS;
        task_scheduler.current_execution_saved_esp_ptr().is_none()
            && task_scheduler.current_saved_esp_ptr().is_none()
    }

    /// Count only Ready tasks whose complete saved stack frame can be restored.
    /// Invalid or non-runnable states must not inflate the diagnostic snapshot.
    pub fn runnable_task_count_self_test() -> bool {
        // Preserve the shared signal owned by other boot-time subsystems.
        let pending_before = take_reschedule_request();
        let result = (|| {
            let mut scheduler = Self::new();
            if scheduler.runnable_task_count() != Some(0) {
                return false;
            }

            let prepared = match scheduler.create_task(0x1000, 0x2000, 0x3000) {
                Ok(id) => id,
                Err(_) => return false,
            };
            if unsafe { scheduler.set_initial_stack(prepared, 0x2FE8) }.is_err() {
                return false;
            }
            let unprepared = match scheduler.create_task(0x1100, 0x4000, 0x5000) {
                Ok(id) => id,
                Err(_) => return false,
            };

            // Both tasks are Ready, but only the prepared task has a restorable frame.
            if scheduler.runnable_task_count() != Some(1)
                || scheduler.state(unprepared) != Some(TaskState::Ready)
                || scheduler.select_next_runnable() != Ok(prepared)
                || scheduler.runnable_task_count() != Some(0)
            {
                return false;
            }

            if !scheduler.block_current()
                || scheduler.runnable_task_count() != Some(0)
                || !scheduler.wake(prepared)
                || scheduler.runnable_task_count() != Some(1)
                || !take_reschedule_request()
                || reschedule_pending()
                // The safe selector must skip the still-Ready task with no frame.
                || scheduler.select_next_runnable() != Ok(prepared)
                || !scheduler.exit_current()
                || scheduler.runnable_task_count() != Some(0)
                || !scheduler.invariants_hold()
            {
                return false;
            }

            let original_cursor = scheduler.cursor;
            scheduler.cursor = MAX_TASKS;
            let corruption_rejected = scheduler.runnable_task_count().is_none();
            scheduler.cursor = original_cursor;

            corruption_rejected
                && scheduler.runnable_task_count() == Some(0)
                && scheduler.state(unprepared) == Some(TaskState::Ready)
                && scheduler.invariants_hold()
        })();

        // Do not leak or consume another subsystem's deferred request.
        let _ = take_reschedule_request();
        if pending_before {
            request_reschedule();
        }
        result
    }

    /// Verify generation exhaustion for both direct and stack-pool task creation.
    /// The pooled path must reject before allocating or publishing any stack.
    pub fn generation_exhaustion_self_test() -> bool {
        if !Self::stale_task_id_rejected_after_slot_reuse_self_test()
            || !Self::active_stack_bounds_self_test()
        {
            return false;
        }

        // Reaping clears the live TaskSlot, but must not erase the last issued
        // generation for that slot. Simulate allocator-counter rollback and
        // prove it is rejected before a stale TaskId can be recreated.
        let mut history_scheduler = Self::new();
        let stale = match history_scheduler.create_task(0x1000, 0x2000, 0x3000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if unsafe { history_scheduler.set_initial_stack(stale, 0x2FE8) }.is_err()
            || history_scheduler.select_next_runnable() != Ok(stale)
            || !history_scheduler.exit_current()
            || unsafe { history_scheduler.reap_exited(stale) }.is_err()
        {
            return false;
        }
        let stale_index = stale.slot as usize;
        let allocator_after_reap = history_scheduler.next_generation;
        let history_survived_reap = history_scheduler.state(stale).is_none()
            && history_scheduler.generation_history[stale_index] == stale.generation
            && history_scheduler.invariants_hold();
        history_scheduler.next_generation = stale.generation;
        let rollback_rejected = !history_scheduler.invariants_hold()
            && history_scheduler.create_task(0x1010, 0x4000, 0x5000)
                == Err(SchedulerError::InvalidTransition)
            && history_scheduler.generation_history[stale_index] == stale.generation;
        history_scheduler.next_generation = allocator_after_reap;
        let replacement = match history_scheduler.create_task(0x1010, 0x4000, 0x5000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if !history_survived_reap
            || !rollback_rejected
            || !replacement.shares_slot_with(stale)
            || replacement.generation == stale.generation
            || history_scheduler.state(stale).is_some()
            || !history_scheduler.invariants_hold()
        {
            return false;
        }

        let mut scheduler = Self::new();
        scheduler.next_generation = u64::MAX - 1;

        let final_id = match scheduler.create_task(0x1000, 0x2000, 0x3000) {
            Ok(id) => id,
            Err(_) => return false,
        };
        if final_id.generation != u64::MAX - 1
            || scheduler.next_generation != u64::MAX
            || scheduler.state(final_id) != Some(TaskState::Ready)
            || !scheduler.invariants_hold()
        {
            return false;
        }

        let exhausted = scheduler.create_task(0x1010, 0x4000, 0x5000);
        let direct_rejection_preserved_state =
            exhausted == Err(SchedulerError::GenerationExhausted)
                && scheduler.next_generation == u64::MAX
                && scheduler.state(final_id) == Some(TaskState::Ready)
                && scheduler.slots.iter().filter(|slot| slot.state != TaskState::Empty).count() == 1
                && scheduler.slots.iter().enumerate().all(|(index, slot)| {
                    if index == final_id.slot as usize {
                        slot.generation == u64::MAX - 1
                            && slot.context.eip == 0x1000
                            && slot.stack_bottom == 0x2000
                            && slot.stack_top == 0x3000
                    } else {
                        slot.state == TaskState::Empty
                            && slot.generation == 0
                            && slot.context.esp == 0
                            && slot.context.eip == 0
                            && slot.stack_bottom == 0
                            && slot.stack_top == 0
                            && slot.stack_handle.is_none()
                    }
                })
                && scheduler.current.is_none()
                && scheduler.idle_context.is_none()
                && !scheduler.idle_running
                && scheduler.invariants_hold();
        if !direct_rejection_preserved_state {
            return false;
        }

        // This path must fail its generation preflight before asking the
        // global pool for a stack, leaving both ownership domains unchanged.
        let mut pooled_scheduler = Self::new();
        pooled_scheduler.next_generation = u64::MAX;
        let stacks_before = crate::task_stack::in_use_count();
        // The caller fills the pool before running this test. If the pooled
        // path allocates before checking generation exhaustion, it reports
        // CapacityExhausted instead, making the ordering regression visible.
        if stacks_before != crate::task_stack::STACK_CAPACITY {
            return false;
        }
        let pooled_result = unsafe {
            pooled_scheduler.create_task_with_pool_stack(0x1020)
        };
        matches!(pooled_result, Err(SchedulerError::GenerationExhausted))
            && pooled_scheduler.next_generation == u64::MAX
            && pooled_scheduler.slots.iter().all(|slot| {
                slot.state == TaskState::Empty
                    && slot.generation == 0
                    && slot.context.esp == 0
                    && slot.context.eip == 0
                    && slot.stack_bottom == 0
                    && slot.stack_top == 0
                    && slot.stack_handle.is_none()
            })
            && pooled_scheduler.current.is_none()
            && pooled_scheduler.idle_context.is_none()
            && !pooled_scheduler.idle_running
            && pooled_scheduler.invariants_hold()
            && crate::task_stack::in_use_count() == stacks_before
            && crate::task_stack::invariants_hold()
    }

    pub fn stack_bounds(&self, id: TaskId) -> Option<(u32, u32)> {
        self.index_of(id).ok().map(|index| {
            (self.slots[index].stack_bottom, self.slots[index].stack_top)
        })
    }

    /// Return the generation-bearing pool handle for a live pool-backed task.
    pub fn stack_handle(&self, id: TaskId) -> Option<crate::task_stack::StackHandle> {
        self.index_of(id).ok().and_then(|index| self.slots[index].stack_handle)
    }
}

/// IRQ-safe serialization wrapper for the scheduler's shared state.
///
/// Acquiring this lock saves EFLAGS and disables local maskable interrupts,
/// then serializes access across CPUs. Callers must drop the guard before
/// invoking the architecture context-switch primitive: restoring EFLAGS as
/// part of guard destruction may re-enable interrupts on the current stack.
pub struct SchedulerLock {
    inner: IrqSpinLock<Scheduler>,
}

impl SchedulerLock {
    pub const fn new() -> Self {
        Self { inner: IrqSpinLock::new(Scheduler::new()) }
    }

    pub fn lock(&self) -> IrqSpinLockGuard<'_, Scheduler> {
        self.inner.lock()
    }

    pub fn try_lock(&self) -> Option<IrqSpinLockGuard<'_, Scheduler>> {
        self.inner.try_lock()
    }

    pub fn is_locked(&self) -> bool {
        self.inner.is_locked()
    }
}
