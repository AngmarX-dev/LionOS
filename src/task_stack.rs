//! Fixed-capacity, kernel-owned stacks for future scheduler task creation.
//!
//! Allocation is bounded and does not depend on the physical-frame allocator.
//! A released slot receives a new generation so stale handles cannot free a
//! later task's stack.

use crate::sync::IrqSpinLock;
use crate::stack_range::stack_ranges_overlap;

pub const STACK_SIZE: usize = 4096;
/// Red zone below the usable stack; a damaged guard invalidates the owner.
pub const STACK_GUARD_BYTES: usize = 16;
pub const STACK_USABLE_SIZE: usize = STACK_SIZE - STACK_GUARD_BYTES;
pub const STACK_CAPACITY: usize = 16;
const STACK_GUARD_BASE_WORDS: [u32; 4] = [0x4C49_4F4E, 0xB3B6_B0B1, 0xA55A_3CC3, 0x5AA5_C33C];
const STACK_GUARD_WORD_COUNT: usize = STACK_GUARD_BASE_WORDS.len();

/// Derive a distinct corruption-detection pattern for each slot generation.
/// This is an integrity canary, not a cryptographic authenticator.
fn stack_guard_word(slot_index: usize, generation: u64, word_index: usize) -> u32 {
    let low_generation = generation as u32;
    let high_generation = (generation >> 32) as u32;
    let left_shift = ((word_index * 7 + 3) & 31) as u32;
    let right_shift = ((word_index * 11 + 5) & 31) as u32;
    let slot_salt = (slot_index as u32)
        .wrapping_mul(0x9E37_79B9)
        .rotate_left(((word_index * 5) & 31) as u32);
    let generation_salt = low_generation.rotate_left(left_shift)
        ^ high_generation.rotate_right(right_shift);
    STACK_GUARD_BASE_WORDS[word_index]
        ^ slot_salt
        ^ generation_salt
        ^ (word_index as u32).wrapping_mul(0x85EB_CA6B)
}

// StackHandle stores its slot index in u8; keep the pool capacity within
// that representable range and preserve the alignment/size assumptions used
// by scheduler stack validation and the i686 context-switch ABI.
const _: [(); 1] = [(); (STACK_CAPACITY > 0 && STACK_CAPACITY <= (u8::MAX as usize + 1)) as usize];
const _: [(); 1] = [(); (STACK_SIZE >= 256 && STACK_SIZE % 16 == 0) as usize];
const _: [(); 1] = [(); (STACK_GUARD_BYTES >= 16 && STACK_GUARD_BYTES % 16 == 0 && STACK_GUARD_BYTES < STACK_SIZE) as usize];
const _: [(); 1] = [(); (STACK_USABLE_SIZE >= 256 && STACK_USABLE_SIZE % 16 == 0) as usize];

#[derive(Clone, Copy)]
#[repr(align(16))]
struct StackStorage([u8; STACK_SIZE]);
const _: [(); 1] = [(); (STACK_SIZE % core::mem::size_of::<u32>() == 0) as usize];
const _: [(); 1] = [(); (core::mem::align_of::<StackStorage>() >= core::mem::align_of::<u32>()) as usize];

#[derive(Clone, Copy)]
struct Slot {
    in_use: bool,
    generation: u64,
    // Preserve whether this slot has ever issued a handle, even after release.
    // This detects corruption that erases a retired generation to the zero sentinel.
    generation_issued: bool,
}

fn write_stack_guard(
    storage: &mut [u8; STACK_SIZE],
    slot_index: usize,
    generation: u64,
) {
    for index in 0..STACK_GUARD_WORD_COUNT {
        let word = stack_guard_word(slot_index, generation, index);
        unsafe {
            storage.as_mut_ptr().add(index * core::mem::size_of::<u32>())
                .cast::<u32>().write_volatile(word);
        }
    }
}

fn read_stack_guard_words(storage: &[u8; STACK_SIZE]) -> [u32; STACK_GUARD_WORD_COUNT] {
    let mut words = [0; STACK_GUARD_WORD_COUNT];
    for (index, word) in words.iter_mut().enumerate() {
        *word = unsafe {
            storage.as_ptr().add(index * core::mem::size_of::<u32>())
                .cast::<u32>().read_volatile()
        };
    }
    words
}

fn stack_guard_is_valid(
    storage: &[u8; STACK_SIZE],
    slot_index: usize,
    generation: u64,
) -> bool {
    read_stack_guard_words(storage).iter().copied().enumerate().all(|(index, actual)| {
        actual == stack_guard_word(slot_index, generation, index)
    })
}

impl Slot {
    const EMPTY: Self = Self {
        in_use: false,
        generation: 0,
        generation_issued: false,
    };
}

/// Opaque identity for one allocation from the task stack pool.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct StackHandle {
    index: u8,
    generation: u64,
}

/// Usable address range returned to the scheduler; the red zone is excluded.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct StackBounds {
    pub bottom: u32,
    pub top: u32,
    pub handle: StackHandle,
}

pub struct StackPool {
    storage: [StackStorage; STACK_CAPACITY],
    slots: [Slot; STACK_CAPACITY],
    next_generation: u64,
}

impl StackPool {
    pub const fn new() -> Self {
        Self {
            storage: [StackStorage([0; STACK_SIZE]); STACK_CAPACITY],
            slots: [Slot::EMPTY; STACK_CAPACITY],
            next_generation: 1,
        }
    }

    /// Allocate and zero one dedicated kernel stack.
    pub fn allocate(&mut self) -> Option<StackBounds> {
        // Never issue a new handle from corrupted allocator metadata. In
        // particular, a rolled-back generation counter could otherwise
        // recreate an identity retained by a released slot.
        if !self.invariants_hold() {
            return None;
        }
        let index = self.slots.iter().position(|slot| !slot.in_use)?;
        let generation = self.next_generation;
        let next_generation = generation.checked_add(1)?;
        let storage = &mut self.storage[index].0;
        let bottom = storage.as_mut_ptr() as usize;
        let top = bottom.checked_add(STACK_SIZE)?;
        if bottom == 0 || top > u32::MAX as usize
            || bottom & 0xF != 0 || top & 0xF != 0 {
            return None;
        }
        // Do not consume a generation until all fallible validation succeeds.
        // Never expose stale data from a previous task using this slot.
        unsafe { core::ptr::write_bytes(storage.as_mut_ptr(), 0, STACK_SIZE); }
        write_stack_guard(storage, index, generation);
        let usable_bottom = bottom.checked_add(STACK_GUARD_BYTES)?;
        self.slots[index] = Slot { in_use: true, generation, generation_issued: true };
        self.next_generation = next_generation;
        Some(StackBounds {
            bottom: usable_bottom as u32,
            top: top as u32,
            handle: StackHandle { index: index as u8, generation },
        })
    }

    /// Release a stack after its ownership has safely ended.
    ///
    /// # Safety
    /// The caller must prove that the stack was never attached to a task, or that
    /// its Exited task was successfully reaped after a context switch to a
    /// different stack. In either case, no CPU, interrupt frame, saved
    /// context, or other reference may still use the stack.
    pub unsafe fn release_reaped(&mut self, handle: StackHandle) -> bool {
        // Refuse to mutate ownership metadata if any slot or backing range is
        // already inconsistent. Leaking a stack is safer than releasing one
        // from a corrupted pool state.
        if !self.invariants_hold() {
            return false;
        }
        let index = handle.index as usize;
        if index >= STACK_CAPACITY {
            return false;
        }
        let slot = &mut self.slots[index];
        if !slot.in_use || slot.generation != handle.generation
            || !stack_guard_is_valid(&self.storage[index].0, index, handle.generation)
        {
            return false;
        }

        // The safety contract guarantees that no CPU or saved context can
        // still access this stack. Use volatile stores so optimization cannot
        // elide the scrub before the slot becomes available for reuse.
        unsafe {
            // StackStorage is 16-byte aligned and STACK_SIZE is a multiple of
            // four, so aligned volatile word stores preserve the full scrub
            // while reducing lock-held memory operations by 4x.
            let storage = self.storage[index].0.as_mut_ptr().cast::<u32>();
            for word in 0..(STACK_SIZE / core::mem::size_of::<u32>()) {
                storage.add(word).write_volatile(0);
            }
        }
        slot.in_use = false;
        true
    }

    /// Check allocation metadata without inspecting stack contents.
    ///
    /// Active slots must carry unique, previously issued generations. Empty
    /// slots may retain their last generation so stale handles stay invalid.
    pub fn invariants_hold(&self) -> bool {
        if self.next_generation == 0 {
            return false;
        }

        // Validate the backing storage itself, not only allocation metadata.
        // Every slot must describe a representable, aligned, non-overlapping
        // 32-bit stack range before its address can be handed to the scheduler.
        for index in 0..STACK_CAPACITY {
            let bottom = self.storage[index].0.as_ptr() as usize;
            let Some(top) = bottom.checked_add(STACK_SIZE) else {
                return false;
            };
            if bottom == 0
                || bottom & 0xF != 0
                || top & 0xF != 0
                || top > u32::MAX as usize
            {
                return false;
            }

            for prior_index in 0..index {
                let prior_bottom = self.storage[prior_index].0.as_ptr() as usize;
                let Some(prior_top) = prior_bottom.checked_add(STACK_SIZE) else {
                    return false;
                };
                if stack_ranges_overlap(
                    bottom as u32,
                    top as u32,
                    prior_bottom as u32,
                    prior_top as u32,
                ) {
                    return false;
                }
            }

            let slot = &self.slots[index];
            // Generations are monotonic for the lifetime of the pool. Released
            // slots retain their last generation, so validate those values too:
            // a stale handle must never become current after counter rollback.
            if slot.generation >= self.next_generation
                || (slot.generation_issued && slot.generation == 0)
                || (!slot.generation_issued && slot.generation != 0)
                || (slot.in_use && !slot.generation_issued)
                || (slot.in_use && !stack_guard_is_valid(&self.storage[index].0, index, slot.generation))
            {
                return false;
            }
            // Every non-zero generation was issued exactly once, including
            // generations retained by released slots. Checking only live
            // allocations would miss corrupted rollback history.
            if slot.generation != 0
                && self.slots[..index].iter().any(|other| {
                    other.generation == slot.generation
                })
            {
                return false;
            }
        }
        true
    }

    pub fn in_use_count(&self) -> usize {
        self.slots.iter().filter(|slot| slot.in_use).count()
    }

    /// Verify that a handle is live and owns exactly the supplied stack range.
    ///
    /// This cross-checks scheduler metadata against the pool's authoritative
    /// slot generation and backing-storage address range.
    pub fn owns(&self, handle: StackHandle, bottom: u32, top: u32) -> bool {
        // A locally matching slot is not sufficient if global pool metadata
        // has been corrupted (for example, duplicate retained generations).
        if !self.invariants_hold() {
            return false;
        }
        let index = handle.index as usize;
        if index >= STACK_CAPACITY {
            return false;
        }
        let slot = &self.slots[index];
        if !slot.in_use || slot.generation != handle.generation {
            return false;
        }
        let storage_bottom = self.storage[index].0.as_ptr() as usize;
        let Some(usable_bottom) = storage_bottom.checked_add(STACK_GUARD_BYTES) else {
            return false;
        };
        let Some(storage_top) = storage_bottom.checked_add(STACK_SIZE) else {
            return false;
        };
        storage_bottom <= u32::MAX as usize
            && usable_bottom <= u32::MAX as usize
            && storage_top <= u32::MAX as usize
            && bottom as usize == usable_bottom
            && top as usize == storage_top
    }
}

static TASK_STACK_POOL: IrqSpinLock<StackPool> = IrqSpinLock::new(StackPool::new());

/// Allocate a zeroed, 16-byte-aligned 4 KiB kernel task stack.
pub fn allocate_task_stack() -> Option<StackBounds> {
    TASK_STACK_POOL.lock().allocate()
}

/// Release a stack after its ownership has safely ended.
///
/// # Safety
/// The caller must satisfy the full safety contract of
/// `StackPool::release_reaped`.
pub unsafe fn release_reaped_task_stack(handle: StackHandle) -> bool {
    TASK_STACK_POOL.lock().release_reaped(handle)
}

/// Number of currently allocated kernel task stacks (diagnostics only).
pub fn in_use_count() -> usize {
    TASK_STACK_POOL.lock().in_use_count()
}

/// Verify that a scheduler-owned handle still maps to its exact live stack.
pub fn owns_task_stack(handle: StackHandle, bottom: u32, top: u32) -> bool {
    TASK_STACK_POOL.lock().owns(handle, bottom, top)
}

/// Check task stack allocation metadata under the pool lock.
pub fn invariants_hold() -> bool {
    TASK_STACK_POOL.lock().invariants_hold()
}

/// Prove a live handle authenticates only its own slot and exact bounds.
///
/// Two simultaneously live allocations must not be interchangeable: a valid
/// generation paired with another slot's address range is not an ownership
/// proof. The test restores the pool to its prior empty state before returning.
pub fn cross_slot_ownership_self_test() -> bool {
    let mut pool = TASK_STACK_POOL.lock();
    if pool.in_use_count() != 0 || !pool.invariants_hold() {
        return false;
    }

    let Some(first) = pool.allocate() else { return false; };
    let Some(second) = pool.allocate() else {
        let released = unsafe { pool.release_reaped(first.handle) };
        return released && pool.in_use_count() == 0 && pool.invariants_hold();
    };

    let allocations_are_distinct = first.handle.index != second.handle.index
        && first.handle.generation != second.handle.generation
        && first.bottom != second.bottom
        && first.top != second.top;
    let guard_patterns_are_slot_specific =
        read_stack_guard_words(&pool.storage[first.handle.index as usize].0)
            != read_stack_guard_words(&pool.storage[second.handle.index as usize].0);
    let exact_ownership_accepted = pool.owns(first.handle, first.bottom, first.top)
        && pool.owns(second.handle, second.bottom, second.top);
    let cross_slot_substitution_rejected =
        !pool.owns(first.handle, second.bottom, second.top)
            && !pool.owns(second.handle, first.bottom, first.top);
    let mixed_interval_substitution_rejected =
        !pool.owns(first.handle, first.bottom, second.top)
            && !pool.owns(second.handle, second.bottom, first.top);
    // Exact ownership must reject intervals that overlap the allocation but
    // are shifted, truncated or expanded by even one byte. Alignment alone
    // cannot turn a neighboring interval into an allocation capability.
    let boundary_tampering_rejected =
        !pool.owns(first.handle, first.bottom.wrapping_add(1), first.top)
            && !pool.owns(first.handle, first.bottom, first.top.wrapping_sub(1))
            && !pool.owns(first.handle, first.bottom.wrapping_sub(1), first.top)
            && !pool.owns(first.handle, first.bottom, first.top.wrapping_add(1))
            && !pool.owns(first.handle, first.bottom.wrapping_add(1), first.top.wrapping_add(1))
            && !pool.owns(second.handle, second.bottom.wrapping_add(1), second.top)
            && !pool.owns(second.handle, second.bottom, second.top.wrapping_sub(1))
            && !pool.owns(second.handle, second.bottom.wrapping_sub(1), second.top)
            && !pool.owns(second.handle, second.bottom, second.top.wrapping_add(1))
            && !pool.owns(second.handle, second.bottom.wrapping_add(1), second.top.wrapping_add(1));

    let second_released = unsafe { pool.release_reaped(second.handle) };
    let first_released = unsafe { pool.release_reaped(first.handle) };
    allocations_are_distinct
        && guard_patterns_are_slot_specific
        && exact_ownership_accepted
        && cross_slot_substitution_rejected
        && mixed_interval_substitution_rejected
        && boundary_tampering_rejected
        && second_released
        && first_released
        && pool.in_use_count() == 0
        && pool.invariants_hold()
}


/// Verify stack-guard corruption propagates through scheduler dispatch validation.
///
/// This exercises the complete ownership chain: a pool-backed task is created,
/// one red-zone word is damaged, and scheduler-wide invariants must reject both
/// dispatch planning and direct runnable selection. The guard is then restored,
/// the task is retired from the bootstrap stack, and the pool's test generation
/// is rolled back so this probe does not consume a production stack identity.
pub fn scheduler_guard_integration_self_test() -> bool {
    if in_use_count() != 0 || !invariants_hold() {
        return false;
    }

    let original_next_generation = TASK_STACK_POOL.lock().next_generation;
    let mut scheduler = crate::scheduler::Scheduler::new();
    let task = match unsafe {
        scheduler.create_task_with_pool_stack(0x0010_0000)
    } {
        Ok(task) => task,
        Err(_) => return false,
    };

    let (slot_index, original_guard) = {
        let mut pool = TASK_STACK_POOL.lock();
        let Some(index) = pool.slots.iter().position(|slot| slot.in_use) else {
            return false;
        };
        let guard = pool.storage[index].0.as_mut_ptr().cast::<u32>();
        let original = unsafe { guard.read_volatile() };
        unsafe { guard.write_volatile(original ^ 1); }
        (index, original)
    };

    // The scheduler must not plan or commit a task whose pool-backed stack
    // ownership graph fails the pool's live guard validation.
    let corruption_rejected = !scheduler.invariants_hold()
        && matches!(
            scheduler.plan_next_runnable(),
            Err(crate::scheduler::SchedulerError::InvalidTransition)
        )
        && matches!(
            scheduler.select_next_runnable(),
            Err(crate::scheduler::SchedulerError::InvalidTransition)
        )
        && scheduler.state(task) == Some(crate::scheduler::TaskState::Ready);

    // Restore the exact guard word before asking the scheduler to retire and
    // reap the task. No scheduler operation runs while the pool lock is held.
    {
        let mut pool = TASK_STACK_POOL.lock();
        let guard = pool.storage[slot_index].0.as_mut_ptr().cast::<u32>();
        unsafe { guard.write_volatile(original_guard); }
    }

    let task_recovered_and_reaped = scheduler.invariants_hold()
        && scheduler.select_next_runnable() == Ok(task)
        && scheduler.exit_current()
        && unsafe { scheduler.reap_exited(task) }.is_ok()
        && scheduler.state(task).is_none()
        && scheduler.invariants_hold();

    let pool_restored = {
        let mut pool = TASK_STACK_POOL.lock();
        let clean = pool.in_use_count() == 0 && pool.invariants_hold();
        if clean {
            pool.slots[slot_index] = Slot::EMPTY;
            pool.next_generation = original_next_generation;
        }
        clean && pool.invariants_hold()
    };

    corruption_rejected && task_recovered_and_reaped && pool_restored
}

/// Exercise corruption checks for generation history while the global pool is
/// empty. Each malformed state is restored before the lock is released.
pub fn metadata_corruption_self_test() -> bool {
    let mut pool = TASK_STACK_POOL.lock();
    if pool.in_use_count() != 0
        || !pool.invariants_hold()
        || pool.slots.iter().any(|slot| slot.generation != 0)
    {
        return false;
    }

    let original_generation = pool.next_generation;
    let Some(next_generation) = original_generation.checked_add(1) else {
        return false;
    };

    // A generation equal to next_generation was never issued.
    pool.slots[0].generation = original_generation;
    let unissued_generation_rejected = !pool.invariants_hold();

    // A released generation remains part of history and may not be duplicated.
    pool.next_generation = next_generation;
    pool.slots[1].generation = original_generation;
    let duplicate_history_rejected = !pool.invariants_hold();

    // Every public ownership operation must fail closed while metadata is
    // corrupt. A rejected release must not scrub or otherwise mutate storage.
    let probe = StackHandle { index: 0, generation: original_generation };
    let probe_bottom = pool.storage[0].0.as_ptr() as u32;
    let probe_top = probe_bottom.wrapping_add(STACK_SIZE as u32);
    pool.storage[0].0[0] = 0xA5;
    let corrupted_pool_operations_rejected = pool.allocate().is_none()
        && !pool.owns(probe, probe_bottom, probe_top)
        && unsafe { !pool.release_reaped(probe) }
        && pool.storage[0].0[0] == 0xA5;
    pool.storage[0].0[0] = 0;

    // An allocated slot must never carry the reserved zero generation.
    pool.slots[0] = Slot { in_use: true, generation: 0, generation_issued: true };
    pool.slots[1] = Slot::EMPTY;
    pool.next_generation = original_generation;
    let active_zero_generation_rejected = !pool.invariants_hold();

    // Rolling the counter back must invalidate any previously issued identity.
    pool.slots[0] = Slot { in_use: false, generation: original_generation, generation_issued: true };
    let generation_rollback_rejected = !pool.invariants_hold();

    pool.slots[0] = Slot::EMPTY;
    pool.slots[1] = Slot::EMPTY;
    pool.next_generation = original_generation;

    // A released slot must retain evidence that its nonzero generation was
    // issued. Erasing only the generation or only its issued marker is corruption.
    let Some(retired) = pool.allocate() else {
        return false;
    };
    let retired_index = retired.handle.index as usize;
    let retired_released = unsafe { pool.release_reaped(retired.handle) };
    let history_before_corruption = pool.slots[retired_index].generation;
    let history_preserved_after_release = retired_released
        && history_before_corruption == retired.handle.generation
        && pool.slots[retired_index].generation_issued
        && pool.invariants_hold();
    pool.slots[retired_index].generation = 0;
    let zeroed_retired_history_rejected = !pool.invariants_hold();
    pool.slots[retired_index].generation = history_before_corruption;
    let missing_marker_rejected = {
        pool.slots[retired_index].generation_issued = false;
        let rejected = !pool.invariants_hold();
        pool.slots[retired_index].generation_issued = true;
        rejected
    };
    let restored_retired_history = pool.invariants_hold();
    // Self-tests must not consume a production allocator generation.
    pool.slots[retired_index] = Slot::EMPTY;
    pool.next_generation = original_generation;

    // Exhaustion is a permanent fail-closed condition: checked_add must stop
    // allocation before touching a slot, consuming a generation or exposing
    // stale stack bytes. The terminal counter itself remains a valid state.
    let exhaustion_probe = pool.storage[0].0[0];
    pool.storage[0].0[0] = 0xC3;
    pool.next_generation = u64::MAX;
    let generation_exhaustion_rejected = pool.invariants_hold()
        && pool.allocate().is_none()
        && pool.next_generation == u64::MAX
        && pool.in_use_count() == 0
        && pool.slots.iter().all(|slot| !slot.in_use && slot.generation == 0)
        && pool.storage[0].0[0] == 0xC3;
    pool.storage[0].0[0] = exhaustion_probe;
    pool.next_generation = original_generation;

    let restored = pool.invariants_hold() && pool.in_use_count() == 0;

    unissued_generation_rejected
        && duplicate_history_rejected
        && corrupted_pool_operations_rejected
        && active_zero_generation_rejected
        && generation_rollback_rejected
        && generation_exhaustion_rejected
        && history_preserved_after_release
        && zeroed_retired_history_rejected
        && missing_marker_rejected
        && restored_retired_history
        && restored
}

/// Detect corruption of each guard word and reject ownership/release while the
/// red zone is damaged. Restore the pristine empty pool before returning.
pub fn stack_guard_corruption_self_test() -> bool {
    let mut pool = TASK_STACK_POOL.lock();
    if pool.in_use_count() != 0 || !pool.invariants_hold()
        || pool.slots.iter().any(|slot| slot.generation != 0)
    {
        return false;
    }
    let original_generation = pool.next_generation;
    let Some(bounds) = pool.allocate() else { return false; };
    let index = bounds.handle.index as usize;
    let valid_initial_guard = stack_guard_is_valid(&pool.storage[index].0, index, bounds.handle.generation)
        && bounds.top - bounds.bottom == STACK_USABLE_SIZE as u32
        && pool.owns(bounds.handle, bounds.bottom, bounds.top);
    let mut all_corruptions_detected = true;
    let mut tested_bit_flips = 0usize;
    for word_index in 0..STACK_GUARD_WORD_COUNT {
        let offset = word_index * core::mem::size_of::<u32>();
        let slot = unsafe { pool.storage[index].0.as_mut_ptr().add(offset).cast::<u32>() };
        let original = unsafe { slot.read_volatile() };
        for bit_index in 0..u32::BITS {
            let corrupted = original ^ (1u32 << bit_index);
            unsafe { slot.write_volatile(corrupted); }
            let corruption_detected = !pool.invariants_hold()
                && !pool.owns(bounds.handle, bounds.bottom, bounds.top)
                && unsafe { !pool.release_reaped(bounds.handle) }
                && unsafe { slot.read_volatile() == corrupted };
            unsafe { slot.write_volatile(original); }
            tested_bit_flips += 1;
            if !corruption_detected || !pool.invariants_hold() {
                all_corruptions_detected = false;
                break;
            }
        }
        if !all_corruptions_detected {
            break;
        }
    }
    let released = unsafe { pool.release_reaped(bounds.handle) };
    let scrubbed = pool.storage[index].0.iter().all(|byte| *byte == 0);
    // This isolated boot self-test must not consume a production generation.
    pool.slots[index] = Slot::EMPTY;
    pool.next_generation = original_generation;
    valid_initial_guard && all_corruptions_detected
        && tested_bit_flips == STACK_GUARD_WORD_COUNT * u32::BITS as usize
        && released && scrubbed
        && pool.in_use_count() == 0 && pool.invariants_hold()
}

/// Prove a stale handle cannot release a stack slot after it is reused.
///
/// The test runs while the global pool is empty and restores it before return.
pub fn stale_handle_reuse_self_test() -> bool {
    let mut pool = TASK_STACK_POOL.lock();
    if pool.in_use_count() != 0
        || !pool.invariants_hold()
        || pool.slots.iter().any(|slot| slot.generation != 0)
    {
        return false;
    }

    let Some(first) = pool.allocate() else { return false; };
    let index = first.handle.index as usize;
    let first_guard_words = read_stack_guard_words(&pool.storage[index].0);
    let probe_offsets = [STACK_GUARD_BYTES, STACK_SIZE / 2, STACK_SIZE - 1];

    // Dirty every byte before release, not only boundary samples. This proves
    // that the full stack allocation is scrubbed before the slot is reusable.
    pool.storage[index].0[STACK_GUARD_BYTES..].fill(0xA5);
    let first_release_scrubbed = unsafe { pool.release_reaped(first.handle) }
        && pool.storage[index].0.iter().all(|byte| *byte == 0);
    if !first_release_scrubbed {
        return false;
    }

    // Releasing the same generation twice must be rejected even while its
    // slot is free. A failed duplicate release must not scrub unrelated bytes
    // written after the first release.
    for offset in probe_offsets {
        pool.storage[index].0[offset] = 0x6B;
    }
    let duplicate_release_rejected = unsafe { !pool.release_reaped(first.handle) }
        && probe_offsets.iter().all(|offset| pool.storage[index].0[*offset] == 0x6B);
    for offset in probe_offsets {
        pool.storage[index].0[offset] = 0;
    }
    if !duplicate_release_rejected {
        return false;
    }

    let Some(replacement) = pool.allocate() else { return false; };
    let replacement_guard_words = read_stack_guard_words(&pool.storage[index].0);
    let replacement_was_zeroed = first.handle.index == replacement.handle.index
        && first.handle.generation != replacement.handle.generation
        && first_guard_words != replacement_guard_words
        && stack_guard_is_valid(&pool.storage[index].0, index, replacement.handle.generation)
        && pool.storage[index].0[STACK_GUARD_BYTES..].iter().all(|byte| *byte == 0)
        && pool.owns(replacement.handle, replacement.bottom, replacement.top);

    // The slot deliberately reuses the exact same address range. Bounds alone
    // are therefore insufficient identity: the released generation must not
    // authenticate the replacement allocation at that same address.
    let stale_ownership_rejected =
        !pool.owns(first.handle, replacement.bottom, replacement.top)
        && pool.owns(replacement.handle, first.bottom, first.top);

    // A stale release must neither scrub nor free the replacement allocation.
    for offset in probe_offsets {
        pool.storage[index].0[offset] = 0x5A;
    }
    let stale_release_rejected = unsafe { !pool.release_reaped(first.handle) }
        && probe_offsets.iter().all(|offset| pool.storage[index].0[*offset] == 0x5A)
        && pool.owns(replacement.handle, replacement.bottom, replacement.top)
        && pool.in_use_count() == 1;

    let replacement_released = unsafe { pool.release_reaped(replacement.handle) };
    let replacement_release_scrubbed = pool.storage[index].0.iter().all(|byte| *byte == 0);
    replacement_was_zeroed
        && duplicate_release_rejected
        && stale_ownership_rejected
        && stale_release_rejected
        && replacement_released
        && replacement_release_scrubbed
        && pool.in_use_count() == 0
        && pool.invariants_hold()
}


/// Exercise full-capacity recovery and stale-handle isolation after reuse.
///
/// The pool is restored to its original empty state before this test returns.
pub fn capacity_recovery_self_test() -> bool {
    let mut pool = TASK_STACK_POOL.lock();
    if pool.in_use_count() != 0 || !pool.invariants_hold() {
        return false;
    }

    let mut allocations: [Option<StackBounds>; STACK_CAPACITY] = [None; STACK_CAPACITY];
    for index in 0..STACK_CAPACITY {
        let Some(bounds) = pool.allocate() else {
            for allocation in allocations.iter().flatten() {
                let _ = unsafe { pool.release_reaped(allocation.handle) };
            }
            return false;
        };
        allocations[index] = Some(bounds);
    }

    // Every fresh slot must be zeroed, and release must scrub the entire
    // stack before the slot can be reused. Poison all live stacks so cleanup
    // can verify the same guarantee across the complete fixed-capacity pool.
    let initial_allocations_zeroed = allocations.iter().flatten().all(|bounds| {
        let index = bounds.handle.index as usize;
        stack_guard_is_valid(&pool.storage[index].0, index, bounds.handle.generation)
            && pool.storage[index].0[STACK_GUARD_BYTES..].iter().all(|byte| *byte == 0)
    });
    for bounds in allocations.iter().flatten() {
        pool.storage[bounds.handle.index as usize].0[STACK_GUARD_BYTES..].fill(0xA5);
    }

    let generation_at_capacity = pool.next_generation;
    let capacity_rejection_is_atomic = pool.allocate().is_none()
        && pool.next_generation == generation_at_capacity
        && pool.in_use_count() == STACK_CAPACITY
        && pool.invariants_hold()
        && allocations.iter().flatten().all(|bounds| {
            pool.owns(bounds.handle, bounds.bottom, bounds.top)
        });

    let retired = allocations[0].unwrap();
    let retired_index = retired.handle.index as usize;
    let released = unsafe { pool.release_reaped(retired.handle) };
    let retired_stack_scrubbed = released
        && pool.storage[retired_index].0.iter().all(|byte| *byte == 0);
    allocations[0] = None;

    let replacement = if released { pool.allocate() } else { None };
    let replacement_valid = replacement.map_or(false, |bounds| {
        bounds.handle.index as usize == retired_index
            && bounds.handle.generation != retired.handle.generation
            && bounds.bottom == retired.bottom
            && bounds.top == retired.top
            && pool.next_generation == generation_at_capacity + 1
            && pool.owns(bounds.handle, bounds.bottom, bounds.top)
            && !unsafe { pool.release_reaped(retired.handle) }
            && pool.owns(bounds.handle, bounds.bottom, bounds.top)
            && pool.in_use_count() == STACK_CAPACITY
            && pool.invariants_hold()
    });

    if let Some(bounds) = replacement {
        allocations[0] = Some(bounds);
    }
    let mut cleanup_succeeded = true;
    for bounds in allocations.iter().flatten() {
        if !unsafe { pool.release_reaped(bounds.handle) } {
            cleanup_succeeded = false;
        }
    }

    let every_stack_scrubbed_after_cleanup = pool.storage.iter().all(|storage| {
        storage.0.iter().all(|byte| *byte == 0)
    });

    initial_allocations_zeroed
        && capacity_rejection_is_atomic
        && released
        && retired_stack_scrubbed
        && replacement_valid
        && cleanup_succeeded
        && every_stack_scrubbed_after_cleanup
        && pool.in_use_count() == 0
        && pool.invariants_hold()
}

/// Exercise the allocator's terminal generation guard without consuming a
/// generation or changing the live pool state. This must run before task stacks
/// are allocated, while every slot is still empty.
pub fn generation_exhaustion_self_test() -> bool {
    let mut pool = TASK_STACK_POOL.lock();
    if pool.in_use_count() != 0
        || !pool.invariants_hold()
        || pool.slots.iter().any(|slot| slot.generation != 0)
    {
        return false;
    }

    let original_generation = pool.next_generation;

    // The final representable generation is still valid: allocation may issue
    // u64::MAX - 1 and advance the counter to the terminal u64::MAX sentinel.
    pool.next_generation = u64::MAX - 1;
    let Some(last_generation) = pool.allocate() else {
        pool.next_generation = original_generation;
        return false;
    };
    let last_index = last_generation.handle.index as usize;
    let final_generation_issued = last_generation.handle.generation == u64::MAX - 1
        && pool.next_generation == u64::MAX
        && pool.owns(
            last_generation.handle,
            last_generation.bottom,
            last_generation.top,
        );
    let final_generation_released = unsafe {
        pool.release_reaped(last_generation.handle)
    } && pool.slots[last_index].generation == u64::MAX - 1
        && pool.slots[last_index].generation_issued
        && pool.invariants_hold();

    // Once the counter reaches u64::MAX, no further generation can be issued.
    // Rejection must preserve the retired slot's history and its scrubbed bytes.
    let rejected_without_mutation = pool.allocate().is_none()
        && pool.next_generation == u64::MAX
        && pool.in_use_count() == 0
        && pool.slots[last_index].generation == u64::MAX - 1
        && pool.storage[last_index].0.iter().all(|byte| *byte == 0)
        && pool.invariants_hold();

    // Restore the pristine pre-test pool without consuming a production ID.
    pool.slots[last_index] = Slot::EMPTY;
    pool.next_generation = original_generation;

    final_generation_issued
        && final_generation_released
        && rejected_without_mutation
        && pool.invariants_hold()
}
