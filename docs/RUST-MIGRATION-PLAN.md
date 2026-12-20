# Rust Migration Plan

Migration proceeds subsystem by subsystem while preserving the existing C
kernel as a behavioral reference. Changes on
`migration/rust-native-kernel` are limited to the kernel; GUI work is deferred.

### Stage 4 — Tasks, scheduler, processes, and system calls

**Current status:** the allocation-free scheduler supports task lifecycle,
round-robin selection, capacity exhaustion, slot reuse and generation-checked
IDs. The i686 context-switch primitive and five-word first-run frame are
defined. The scheduler now has a checked attachment point for a prepared
saved-ESP: it rejects non-Ready tasks, unaligned pointers, overflow and frames
that extend outside the registered stack. It does not dereference stack memory.
Exited tasks retain stack ownership until an explicit unsafe reap, whose
caller must prove execution has moved to a different stack; slot reuse is
blocked before that point. The i686 switch frame now includes EFLAGS.

Live switching is deliberately not yet wired into scheduler transitions.
Next work must add scheduler-owned stack lifetime, an atomic switch protocol
that preserves interrupt and lock invariants, a task-return exit path, and an
idle task before timer-driven preemption. Process lifecycle, ring-3, syscall
ABI, IPC, pipes, signals, fork/COW, exec and wait follow later.

**Exit criteria:** existing process, COW, IPC, signal and user-mode tests pass
against the Rust implementation.

## Validation policy

Use module and subsystem tests plus deterministic QEMU boot checks. A green
compile alone is not a boot or correctness guarantee, and QEMU success does
not replace physical-hardware validation.
