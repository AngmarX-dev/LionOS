# LionOS Rust Kernel (Stage 2)

This is the isolated Rust-native kernel migration track. The original C kernel remains the reference implementation and is not modified by this work.

## Current milestone

- Freestanding `no_std` i686 kernel entry using the existing Multiboot2 boot contract.
- COM1 serial diagnostics.
- Structural validation of the Multiboot2 information block and its tag stream.
- Flat 32-bit GDT, loaded TSS with a bootstrap ring-0 stack, and a 256-entry fail-closed IDT.
- CPUID feature discovery (PSE, PAE, APIC, SSE, SSE2).

The IDT currently routes all vectors to a fail-closed halt stub. Dedicated exception frames, PIC/APIC routing, IRQ dispatch, and timer setup are intentionally deferred until their ABI and interrupt-frame tests are integrated.

## Build

From this directory:

```sh
cargo build --release
```

The target and linker configuration are in `.cargo/config.toml`.
