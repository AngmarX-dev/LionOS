# LionOS Rust Kernel Migration

<p align="center">
  <strong>Kernel migration roadmap</strong><br>
  <sub>4 of 8 defined milestones complete · 50% milestone completion</sub>
</p>

<table align="center" width="100%" role="presentation">
  <tr>
    <td width="12.5%" height="14" bgcolor="#238636"></td>
    <td width="12.5%" height="14" bgcolor="#238636"></td>
    <td width="12.5%" height="14" bgcolor="#238636"></td>
    <td width="12.5%" height="14" bgcolor="#238636"></td>
    <td width="12.5%" height="14" bgcolor="#30363d"></td>
    <td width="12.5%" height="14" bgcolor="#30363d"></td>
    <td width="12.5%" height="14" bgcolor="#30363d"></td>
    <td width="12.5%" height="14" bgcolor="#30363d"></td>
  </tr>
</table>

<p align="center">
  <a href="https://github.com/AngmarX-dev/LionOS/actions/workflows/rust-kernel-ci.yml?query=branch%3Amigration%2Frust-native-kernel">
    <img src="https://github.com/AngmarX-dev/LionOS/actions/workflows/rust-kernel-ci.yml/badge.svg?branch=migration/rust-native-kernel" alt="Rust Kernel CI status">
  </a>
  <img src="https://img.shields.io/badge/target-i686--unknown--none-blue" alt="i686 freestanding target">
  <img src="https://img.shields.io/badge/environment-no__std-orange" alt="no_std">
</p>

> **How this progress is measured:** the bar counts only the eight migration
> milestones listed below. A milestone is green only when its core implementation
> is present in this branch; partially implemented work is shown separately and
> is not rounded up into the completed count. This is a kernel-migration measure,
> not a claim that the entire operating system is finished.

## Migration roadmap

| # | Milestone | Status | Evidence / remaining work |
|---:|---|:---:|---|
| 1 | Freestanding boot and x86 CPU foundation | <span style="color:#238636">**Complete**</span> | Multiboot2 entry and early CPU state setup |
| 2 | Descriptor tables and interrupt foundation | <span style="color:#238636">**Complete**</span> | GDT/TSS/IDT, exception and IRQ dispatch, PIC/PIT |
| 3 | Physical memory and paging | <span style="color:#238636">**Complete**</span> | Physical frame allocation and PAE paging |
| 4 | Kernel synchronization primitives | <span style="color:#238636">**Complete**</span> | Atomic / IRQ-safe spin locks |
| 5 | Task lifecycle and scheduler runtime | **In progress** | Fixed-capacity scheduler, generation-checked IDs, owned stacks, cooperative context switching, task exit/reaping, idle handoff, block/wake and deferred timer rescheduling have QEMU self-test coverage. Production boot integration and safe interrupt-frame ownership for preemption remain unfinished. |
| 6 | User mode and system-call ABI | **Not started** | User address-space policy, privilege transition and syscall contract |
| 7 | Remaining kernel drivers, storage and networking | **Not started** | Driver and I/O subsystem migration |
| 8 | Physical-hardware validation and release hardening | **Not started** | Validate beyond QEMU; document supported hardware and release criteria |

### Current implementation

The `migration/rust-native-kernel` branch contains the isolated freestanding
Rust kernel migration. Work is kernel-only; GUI work and changes to `main`
are out of scope.

The i686 context-switch primitive saves EDI, ESI, EBX and EBP plus the
task's pre-critical-section EFLAGS snapshot, then resumes via the saved return
address. Initial stack construction writes a six-word (24-byte) frame with
the task entry in EBX and an assembly trampoline as the return address. The
trampoline inherits the 16-byte-aligned stack top after the context restore
consumes all six frame words; its CALL instructions then provide the i686
SysV entry alignment for Rust task and exit functions. Assembly-time checks
pin the restore byte count to the Rust initial-frame size. The scheduler
validates the complete frame within the task's registered stack before dispatch.

Pool-backed task stacks, cooperative switching, task exit/reaping, idle
handoff, block/wake transitions and deferred timer rescheduling are exercised
by QEMU runtime self-tests. Production boot does not enable timer-driven
preemption; interrupt-frame ownership for preemptive switching and SMP
scheduling remain future work.

The Rust Kernel CI builds the kernel, validates its Multiboot2 ELF, packages
a GRUB ISO, boots QEMU and checks serial self-test markers. QEMU success does
not replace physical-hardware validation.

### Next milestone

Finish the production scheduler-runtime startup path and validate the idle/task
handoff from the real boot sequence without enabling unsafe preemption. Only
after that should user-mode and syscall work begin.
