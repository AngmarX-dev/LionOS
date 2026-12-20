# Rust Migration Plan

The migration proceeds subsystem by subsystem while preserving the existing C
implementation as a behavioral reference. Work on
`migration/rust-native-kernel` is limited to the kernel; GUI work is deferred.

### Stage 4 — Tasks, scheduler, processes, and system calls

**Current status:** the allocation-free scheduler state core is QEMU-tested
for task creation and stack-bound validation, fixed-capacity exhaustion and
slot reuse, non-wrapping generation-checked task IDs, round-robin selection,
yield, block, wake, exit, and the no-runnable-task case. A first i686
cooperative context-switch primitive is now defined: it saves/restores the
C-ABI callee-saved registers (EDI, ESI, EBX, EBP) and resumes from a saved
return address. The five-word initial stack image is represented by a
20-byte `repr(C)` Rust type and its assembly symbol is link-checked in QEMU.
The primitive is not yet executed as a live task switch; task-entry trampoline,
stack ownership, scheduler integration, interrupt-frame ownership, idle task,
and timer-driven preemption remain unimplemented.

- Add a fixed-capacity, allocation-free scheduler core with non-wrapping
  generation-checked task IDs, validated initial task metadata and caller-owned
  stack bounds, round-robin ready selection, and Ready/Running/Blocked/Exited
  transitions.
- Define and ABI-test the architecture context-switch primitive and initial
  stack frame before wiring live stack changes into scheduler state transitions.
- Add dedicated task stacks, a safe task-exit trampoline, idle-task behavior,
  and interrupt-frame ownership before adding timer-driven preemption.
- Port context switching, preemption, per-CPU scheduling, process lifecycle,
  ring-3 transitions, syscall ABI, IPC, pipes, signals, fork/COW, exec, and wait.
- Preserve user-visible syscall semantics and error codes.

**Exit criteria:** existing process, COW, IPC, signal, and user-mode tests pass
against Rust.

## Validation policy

- Keep the existing C implementation as a behavioral oracle until the Rust
  replacement reaches feature parity.
- Add Rust tests at module level and integration tests at subsystem boundaries.
- Use QEMU for deterministic boot and regression tests; QEMU success does not
  replace physical-hardware validation.
- Preserve build logs and boot serial markers as CI artifacts when useful.
- A green compile alone is not a boot or correctness guarantee.
