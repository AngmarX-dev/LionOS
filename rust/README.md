# LionOS Rust Kernel Migration

The `migration/rust-native-kernel` branch contains the isolated freestanding
Rust kernel migration. Work is kernel-only; GUI work and changes to `main`
are out of scope.

Implemented foundations include Multiboot2 entry, early CPU state setup,
GDT/TSS/IDT, exception and IRQ dispatch, PIC/PIT, PAE paging, physical frame
allocation, spin locks, and an allocation-free fixed-capacity scheduler with
generation-checked task IDs.

The i686 context-switch primitive saves EDI, ESI, EBX and EBP plus the
task's pre-critical-section EFLAGS snapshot, then resumes via the saved return
address. Initial stack construction writes a six-word (24-byte) frame with the
task entry in EBX and an assembly trampoline as the return address. The
trampoline inherits the 16-byte-aligned stack top after the context
restore consumes all six frame words; its CALL instructions then provide the
i686 SysV entry alignment for Rust task and exit functions. Assembly-time
checks pin the restore byte count to the Rust initial-frame size. The scheduler
validates the complete frame within the task's registered stack before dispatch.

Pool-backed task stacks, cooperative switching, task exit/reaping, idle
handoff, block/wake transitions and deferred timer rescheduling are exercised
by QEMU runtime self-tests. Production boot does not enable timer-driven
preemption; interrupt-frame ownership for preemptive switching and SMP
scheduling remain future work.

The Rust Kernel CI builds the kernel, validates its Multiboot2 ELF, packages
a GRUB ISO, boots QEMU and checks serial self-test markers. QEMU success does
not replace physical-hardware validation.
