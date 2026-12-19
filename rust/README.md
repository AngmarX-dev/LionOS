# LionOS Rust Kernel (Stage 3)

This is the isolated Rust-native kernel migration track. The original C kernel remains the reference implementation and is not modified by this work.

## Current milestone

- Freestanding `no_std` i686 kernel entry using the existing Multiboot2 boot contract.
- COM1 serial diagnostics and bounded structural validation of Multiboot2 tags.
- Flat 32-bit GDT, loaded TSS with a bootstrap ring-0 stack, and a 256-entry fail-closed IDT.
- CPUID feature discovery (PSE, PAE, APIC, SSE, SSE2).
- Multiboot2 memory-map traversal with 64-bit region bounds and 32-bit physical-address clipping.
- A 4 KiB physical frame allocator backed by a 1 MiB bitmap covering the 4 GiB i386 physical address space.
- Low memory, the linked kernel image, and the Multiboot2 information block are reserved before allocation.
- QEMU boot-time allocation/free self-test verifies alignment and free-frame accounting.

The allocator is an early physical-memory subsystem only. Paging, virtual address spaces, a kernel heap, dedicated exception frames, PIC/APIC routing, IRQ dispatch, and timer setup remain future work. The IDT currently routes all vectors to a fail-closed halt stub. Maskable interrupts remain disabled.

## Build

From this directory:

```sh
cargo build --release
```

The target and linker configuration are in `.cargo/config.toml`.
