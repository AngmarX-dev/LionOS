# LionOS Rust Kernel Migration

The `migration/rust-native-kernel` branch contains the isolated freestanding
Rust kernel migration. Work is kernel-only; GUI work and changes to `main`
are out of scope.

Implemented foundations include Multiboot2 entry, early CPU state setup,
GDT/TSS/IDT, exception and IRQ dispatch, PIC/PIT, PAE paging, physical frame
allocation, spin locks, and an allocation-free fixed-capacity scheduler with
generation-checked task IDs.

The i686 context-switch primitive saves EDI, ESI, EBX and EBP and resumes via
the saved return address. Initial stack construction writes a five-word frame
with the task entry in EBX and an assembly trampoline as the return address.
The scheduler now accepts a prepared saved-ESP only when the full 20-byte
frame lies inside the task's registered stack and the task is still Ready.

Live task switching is not yet enabled in the boot path. Scheduler-owned stack
allocation, switch/lock integration, task exit handling, idle task behavior,
interrupt-frame ownership and timer preemption remain future work.

The Rust Kernel CI builds the kernel, validates its Multiboot2 ELF, packages
a GRUB ISO, boots QEMU and checks serial self-test markers. QEMU success does
not replace physical-hardware validation.
