# LionOS Rust Kernel Migration

The `migration/rust-native-kernel` branch contains the isolated freestanding
Rust kernel migration. Work here is kernel-only; GUI work and changes to
`main` are out of scope.

## Implemented foundations

- Multiboot2 `no_std` / `no_main` i686 Rust entry.
- Early x87/SSE2 initialization.
- Multiboot2 metadata validation and physical frame allocation.
- GDT, TSS, 256-entry IDT, exception and IRQ stubs.
- 8259 PIC remapping, IRQ masking and EOI handling.
- PIT at 100 Hz with controlled IRQ0 QEMU validation.
- PAE paging, identity map, MMIO window and mapping self-tests.
- Atomic and IRQ-safe spin locks.
- Fixed-capacity scheduler state machine with generation-checked task IDs.
- i686 cooperative context-switch primitive and initial task stack-frame
  construction helper with explicit bounds/alignment validation.
- First-run assembly trampoline invokes the entry address carried in EBX.
  A task that returns is halted; scheduler exit integration is pending.

## Scheduler boundary

The context-switch primitive and initial stack layout are defined, but live
switching has not yet been enabled. Scheduler task metadata does not yet own
physical stack allocations or call `prepare_initial_stack`. The trampoline
does not yet notify the scheduler when a task returns. Interrupt-frame
ownership, idle-task behavior, locking across a switch, and timer preemption
remain future work.

## Build and validation

The Rust Kernel CI builds the freestanding kernel, validates its Multiboot2
ELF, packages a GRUB ISO, boots it in QEMU, and checks serial self-test
markers. QEMU success is not a substitute for physical-hardware validation.
