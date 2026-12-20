//! Allocation-free scheduler state core. This module does not switch CPU contexts.

pub const MAX_TASKS: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TaskId {
    slot: u8,
    generation: u64,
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

/// Initial register metadata. A future assembly switcher will define the exact
/// save/restore contract; this structure is descriptive and is not yet consumed.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct TaskContext {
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
}

impl TaskSlot {
    const EMPTY: Self = Self {
        generation: 0,
        state: TaskState::Empty,
        context: TaskContext::EMPTY,
        stack_bottom: 0,
        stack_top: 0,
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SchedulerError {
    InvalidEntry,
    InvalidStack,
    CapacityExhausted,
    GenerationExhausted,
    InvalidTask,
    InvalidTransition,
    CurrentTaskActive,
}

pub struct Scheduler {
    slots: [TaskSlot; MAX_TASKS],
    cursor: usize,
    current: Option<TaskId>,
    next_generation: u64,
}

impl Scheduler {
    pub const fn new() -> Self {
        Self {
            slots: [TaskSlot::EMPTY; MAX_TASKS],
            cursor: 0,
            current: None,
            next_generation: 1,
        }
    }

    /// Register a task with caller-owned, 16-byte-aligned stack bounds.
    /// No memory is allocated or touched by this method.
    pub fn create_task(
        &mut self,
        entry: u32,
        stack_bottom: u32,
        stack_top: u32,
    ) -> Result<TaskId, SchedulerError> {
        if entry == 0 {
            return Err(SchedulerError::InvalidEntry);
        }
        if stack_bottom >= stack_top
            || stack_bottom & 0xF != 0
            || stack_top & 0xF != 0
            || stack_top - stack_bottom < 256
        {
            return Err(SchedulerError::InvalidStack);
        }

        let index = self
            .slots
            .iter()
            .position(|slot| {
                slot.state == TaskState::Empty || slot.state == TaskState::Exited
            })
            .ok_or(SchedulerError::CapacityExhausted)?;

        // Never wrap a generation: stale TaskIds must not become valid again
        // after slot reuse. Exhaustion is theoretical; failing closed preserves
        // the handle-identity guarantee.
        let generation = self.next_generation;
        let next_generation = generation
            .checked_add(1)
            .ok_or(SchedulerError::GenerationExhausted)?;
        self.next_generation = next_generation;

        let id = TaskId {
            slot: index as u8,
            generation,
        };
        self.slots[index] = TaskSlot {
            generation,
            state: TaskState::Ready,
            context: TaskContext {
                esp: stack_top,
                eip: entry,
                eflags: 0x2,
                ..TaskContext::EMPTY
            },
            stack_bottom,
            stack_top,
        };
        Ok(id)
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

    /// Select the next Ready task in round-robin slot order.
    pub fn select_next(&mut self) -> Result<TaskId, SchedulerError> {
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
                self.cursor = (index + 1) % MAX_TASKS;
                return Ok(id);
            }
        }
        Err(SchedulerError::InvalidTransition)
    }

    pub fn yield_current(&mut self) -> bool {
        self.transition_current(TaskState::Ready)
    }

    pub fn block_current(&mut self) -> bool {
        self.transition_current(TaskState::Blocked)
    }

    pub fn exit_current(&mut self) -> bool {
        self.transition_current(TaskState::Exited)
    }

    fn transition_current(&mut self, next: TaskState) -> bool {
        let Some(id) = self.current else {
            return false;
        };
        let Ok(index) = self.index_of(id) else {
            return false;
        };
        if self.slots[index].state != TaskState::Running {
            return false;
        }
        self.slots[index].state = next;
        self.current = None;
        true
    }

    pub fn wake(&mut self, id: TaskId) -> bool {
        let Ok(index) = self.index_of(id) else {
            return false;
        };
        if self.slots[index].state != TaskState::Blocked {
            return false;
        }
        self.slots[index].state = TaskState::Ready;
        true
    }

    pub fn current(&self) -> Option<TaskId> {
        self.current
    }

    pub fn state(&self, id: TaskId) -> Option<TaskState> {
        self.index_of(id).ok().map(|index| self.slots[index].state)
    }

    pub fn context(&self, id: TaskId) -> Option<TaskContext> {
        self.index_of(id).ok().map(|index| self.slots[index].context)
    }

    /// Return the registered stack bounds for diagnostics and later guard checks.
    pub fn stack_bounds(&self, id: TaskId) -> Option<(u32, u32)> {
        self.index_of(id)
            .ok()
            .map(|index| (self.slots[index].stack_bottom, self.slots[index].stack_top))
    }
}
