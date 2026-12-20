# Rust Migration Plan

Migration is performed subsystem by subsystem while preserving the existing C
kernel as a behavioral reference. Changes on
`migration/rust-native-kernel` are restricted to the kernel; GUI work is
deferred.

### Stage 4 — Tasks, scheduler, processes, and system calls

**Current status:** the allocation-free scheduler state core has QEMU-tested
task lifecycle transitions, round-robin selection, capacity exhaustion, slot
reuse and generation-checked IDs. The i686 switch primitive saves/restores
EDI, ESI, EBX and EBP. Its five-word initial stack image is now constructible
through a bounds- and alignment-checked helper: EBX carries the task entry
address and the saved return address targets an assembly trampoline. The
trampoline invokes the entry and halts if it returns. These additions define
first-run stack construction but do not yet execute a live task switch.

Remaining work includes scheduler-owned stack allocation, scheduler/context
integration, a task-exit trampoline, idle-task behavior, interrupt-frame
ownership, lock/interrupt invariants, timer-driven preemption, process
lifecycle, ring-3 transitions, syscall ABI, IPC, pipes, signals, fork/COW,
exec and wait.

**Exit criteria:** existing process, COW, IPC, signal and user-mode tests pass
against the Rust implementation.

## Validation policy

Use module and subsystem tests plus deterministic QEMU boot checks. A green
compile alone is not a boot or correctness guarantee, and QEMU success does
not replace physical-hardware validation.
