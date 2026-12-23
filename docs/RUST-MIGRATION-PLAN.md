# Rust Migration Plan

Migration proceeds subsystem by subsystem while preserving the existing C
kernel as a behavioral reference. Changes on
`migration/rust-native-kernel` are limited to the kernel; GUI work is deferred.

### Stage 4 — Tasks, scheduler, processes, and system calls

**Current status:** the allocation-free scheduler supports task lifecycle,
round-robin selection, capacity exhaustion, slot reuse and generation-checked
IDs. The i686 context-switch primitive and six-word first-run frame are
defined. The scheduler now has a checked attachment point for a prepared
saved-ESP: it rejects non-Ready tasks, unaligned pointers, overflow and frames
that extend outside the registered stack. It does not dereference stack memory.
Exited tasks retain stack ownership until an explicit unsafe reap, whose
caller must prove execution has moved to a different stack; slot reuse is
blocked before that point. Reaper tests now reject both Ready and currently Running tasks, then verify that an Exited task can be reaped and its stale ID becomes invalid. QEMU coverage also verifies round-robin fairness across two prepared metadata-only tasks, per-task saved-ESP preservation, and skipping Exited tasks during selection. The shared SchedulerLock now wraps scheduler state in IrqSpinLock, masks local IRQs during guarded access, serializes across CPUs, and restores the caller's prior IF state; its contract explicitly requires dropping the guard before any context switch. The IRQ guard now also exposes an unsafe handoff release that publishes the unlocked state but deliberately keeps local IRQs disabled and returns the saved EFLAGS snapshot. This lets a future dispatcher prevent a local IRQ between lock release and stack transition; the caller must complete a controlled switch or explicitly restore those flags. A diagnostic `invariants_hold` pass now checks current/Running agreement, unique Running ownership, aligned non-overlapping stack intervals, minimum stack size, and bounds of every attached saved ESP. A read-only `plan_next_runnable` produces an immutable candidate containing the task ID, saved ESP and EFLAGS; `commit_dispatch_plan` revalidates generation, cursor, Ready state and saved-frame validity before a single state transition. QEMU now also verifies that commit rejects a candidate if an earlier round-robin task becomes prepared or if the selected task's saved ESP changes after planning. The caller must hold SchedulerLock across both operations. This is dispatcher groundwork, not a live context switch. The new `exit_current_with_stack` path validates and records the final saved ESP before marking the current task Exited; its stack remains reserved until the existing unsafe reaper is invoked from another stack. The new `exit_current_and_plan_next` operation performs that retirement and returns a non-mutating, validated successor plan (or `None` when no prepared task is runnable); the successor remains Ready until the caller explicitly commits the plan. Callers must hold SchedulerLock across this operation and the later dispatch decision. QEMU coverage also checks the no-successor case: retirement returns `None` while preserving Exited state and scheduler invariants, signaling that an idle context is required rather than fabricating a runnable task. A negative-path test also passes an out-of-range final ESP and verifies that the operation returns `InvalidStack` without changing the Running task, its original saved ESP, current-task ownership, or scheduler invariants. A dedicated idle-context registration records a separately owned stack and validated six-word saved-frame bounds, requires IF=1 with DF/IOPL/NT/VM clear, and rejects stack overlap regardless of registration order. The architecture layer constructs its six-word idle frame with EFLAGS=0x202 and a dedicated STI/HLT loop trampoline. Scheduler idle dispatch now has a read-only plan and revalidated commit: it can mark idle as the logical execution context only when no prepared task is runnable, then transition this metadata state to a newly prepared Ready task. QEMU validates idle fallback and idle-to-task transitions, including rejection of an idle plan made stale by a task becoming prepared before commit. These APIs do not perform an actual CPU stack switch; the caller must still execute a controlled architecture handoff with interrupts disabled and locks released. The QEMU runtime self-test below additionally performs an actual single-CPU stack handoff from a registered test idle context to a newly runnable task; this is test-only and does not connect the production boot path to the dispatcher or exercise the production STI/HLT idle trampoline. The production boot path still does not run a task scheduler or switch to its registered idle context. Next work is to connect a production dispatcher and idle loop, validate wakeup-to-task handoff under real IRQ delivery, and only then consider timer-driven preemption. This does not claim SMP scheduling support. The i686 switch frame now includes EFLAGS supplied explicitly by the caller. The caller captures the running task's flags before entering a scheduler critical section, and must release scheduler locks before switching because POPFD may re-enable interrupts.

The scheduler's TaskContext documentation now distinguishes its logical metadata from the actual assembly-owned stack-frame layout. Both exception and IRQ assembly entry paths now execute CLD before calling Rust, so an interrupted context with DF=1 cannot violate the compiler's direction-flag ABI assumptions; IRET/IRETD restores the interrupted EFLAGS on return.

The dedicated idle assembly trampoline now keeps interrupts disabled while running its scheduler safe point and uses an adjacent `STI; HLT` pair before sleeping. The x86 interrupt shadow guarantees that a pending maskable IRQ is delivered only after HLT has executed; after the wakeup, CLI protects the next safe-point pass. This closes the lost-wakeup window that existed when an IRQ could arrive between the safe-point return and HLT. The Rust Kernel CI checks the exact idle instruction sequence so future edits cannot silently separate or reorder the critical instructions. This is an idle-context protocol guarantee; it does not mean the production boot path has enabled automatic task scheduling or timer preemption.

A fixed-capacity kernel-owned task stack pool is now available for the
next scheduler integration step. It provides sixteen zeroed, 4 KiB,
16-byte-aligned stacks, rejects exhaustion, and uses generation-checked
handles. Releasing a stack is unsafe and requires proof that it was never attached to a task,
or that its exited task was reaped after switching to a different stack. QEMU validates bounds,
non-overlap, capacity exhaustion, reuse and stale-handle rejection. The pool
now has an ownership-aware creation path that allocates a pool stack,
constructs the initial architecture frame, attaches a generation-checked
handle to the task slot, and releases the allocation only during a successful
reap from a distinct stack. QEMU validates create/prepare/select/exit/reap and
confirms the pool returns to zero live allocations. Dispatch remains metadata
only: the CPU context switch is not yet executed and task-return still halts.

The QEMU runtime self-test exercises actual cooperative i686 stack handoffs
between two pool-backed tasks. Both tasks yield to the bootstrap stack, resume
through their saved assembly contexts, and then return normally from their
entry functions. The assembly return trampoline transfers control to a
non-returning Rust exit handler, which marks the current task Exited and saves
its final ESP into the stable scheduler slot before switching to the bootstrap
stack. The bootstrap caller verifies the Exited state and reaps each stack
only after the switch has completed. Dispatch commits a validated plan under
SchedulerLock, releases the lock while keeping local interrupts disabled, and
performs the assembly switch with the saved EFLAGS snapshot. This validates a
cooperative task-return path, not timer preemption. The production boot path
does not yet run a task scheduler or switch to the registered idle context.
Next work must integrate a controlled idle/task handoff before enabling
timer-driven preemption. Process lifecycle, ring-3, syscall ABI, IPC, pipes, signals,
fork/COW, exec and wait follow later.

The runtime validation has since been extended beyond the basic yield/return
cycle. QEMU now checks that a blocked task can be woken and resumed through a
real stack handoff, that wake rejects non-Blocked tasks and tasks without a
restorable frame, and that an invalid saved ESP cannot partially block a
Running task. It also checks the no-successor block path: when neither another
prepared task nor an idle context is available, the task remains usable as
Running without a stack switch. Deferred reschedule requests are verified to
coalesce, survive while no task owns the CPU, and be consumed at the first
task safe point; the PIT test confirms IRQ0 only requests rescheduling and
never switches stacks in interrupt context. These remain deterministic
single-CPU boot self-tests. IRQ0 stays masked outside the explicit PIT test,
and the production boot path still does not enable timer preemption or start
the scheduler automatically.


**Exit criteria:** existing process, COW, IPC, signal and user-mode tests pass
against the Rust implementation.

## Validation policy

Use module and subsystem tests plus deterministic QEMU boot checks. A green
compile alone is not a boot or correctness guarantee, and QEMU success does
not replace physical-hardware validation.
