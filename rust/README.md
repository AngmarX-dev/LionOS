# LionOS Rust Kernel Migration

This directory contains the isolated freestanding Rust kernel used by the
`migration/rust-native-kernel` branch. The existing C implementation remains
the reference implementation; this migration does not modify the GUI or the
`main` branch.

## Implemented and QEMU-validated foundations

- `no_std` / `no_main` i686 kernel entry using the Multiboot2 boot contract.
- Early x87/SSE2 state initialization before entering compiler-generated Rust.
- Bounded Multiboot2 metadata validation and memory-map traversal.
- Flat 32-bit GDT, loaded TSS, 256-entry IDT, normalized CPU exception frames,
  and diagnostic page-fault handling with CR2 capture.
- 8259 PIC remapping, masked-by-default IRQ lines, validated mask/unmask
  operations, slave cascade management, IRQ dispatch stubs, and correct EOI
  ordering.
- PIT channel 0 setup at 100 Hz and a controlled QEMU IRQ0 delivery test.
- PAE paging with a 256 MiB identity map, an MMIO virtual window, and
  map/write/read/unmap validation.
- Multiboot2-backed physical frame allocation with low-memory, kernel,
  boot-information, and module reservations.
- Atomic spin locks and an IRQ-safe spin lock that restores the previous IF
  state.
- Allocation-free scheduler state management with task lifecycle transitions,
  round-robin selection, stack-bound validation, fixed-capacity exhaustion,
  slot reuse, and non-wrapping generation-checked task IDs.
- A documented i686 cooperative context-switch ABI and linked assembly
  save/restore primitive. The primitive is not yet wired into scheduler state
  transitions or exercised as a live task switch.

## Scheduler boundary

The scheduler currently manages task metadata and state only. The new
assembly primitive saves EDI, ESI, EBX and EBP, then resumes through the saved
return address. Its initial stack image is five 32-bit words (20 bytes).
Live switching, task-entry trampoline construction, idle-task behavior,
interrupt-frame ownership and timer-driven preemption remain future work.
The caller must enforce stack validity, scheduler locking and interrupt policy.

## Build and validation

From this directory:

```sh
cargo build --release
```

The GitHub Actions workflow `.github/workflows/rust-kernel-ci.yml` builds the
freestanding kernel, validates its Multiboot2 ELF, packages a GRUB ISO, boots it
in QEMU, and checks the serial self-test markers. A successful QEMU run is not
a substitute for physical-hardware validation.
