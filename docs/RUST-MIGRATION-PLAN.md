# LionOS Full-Rust Migration Plan

## Goal

Move LionOS to a Rust-first, ultimately C-free implementation while preserving the working capabilities of the current `main` branch. The migration is incremental and must never replace the known-good C implementation until the Rust equivalent passes the same regression gates.

Assembly is permitted only where the hardware/ABI requires it (boot entry, interrupt/context-switch stubs, and tightly scoped architecture glue). All policy, memory safety boundaries, drivers, kernel services, userland, and applications are intended to be Rust.

## Repository safety rules

- This migration is isolated on `migration/rust-native-kernel`; do not commit migration work directly to `main`.
- Keep the current C implementation and its workflows intact as the reference implementation during migration.
- Do not merge `rewrite/rust-kernel` wholesale. It is a useful prototype, but it diverges substantially from current `main`, removes existing assets, userland, and three current CI workflows, and has a different boot/feature contract.
- Port and adapt individual Rust modules only after reviewing their contracts and testing them against current behavior.
- Every stage must build independently, pass its targeted tests, and preserve the previous stage's tests.
- Do not claim a subsystem is implemented merely because a module or API exists. Track implementation, integration, and runtime validation separately.

## Baseline from current main

The current reference is a 32-bit x86 freestanding kernel built with GCC/NASM and GRUB/Multiboot2. It includes:

- CPU setup, GDT/IDT/TSS, exceptions, PIC/PIT, APIC/SMP foundations.
- Physical memory allocation, paging, kernel heap, per-process address spaces, COW.
- Ring-3 processes, preemptive scheduling, context switching, fork/exec/wait, syscalls.
- VFS, RAMFS, persistent LionFS, ATA PIO, ELF32 loading, userspace libc and command-line programs.
- IPC, pipes, signals, networking (RTL8139, ARP/IPv4/ICMP), and experimental browser.
- Framebuffer desktop, window/taskbar/launcher, PS/2 input, xHCI HID input, and Intel graphics discovery.
- Existing Build, Phase 26, and xHCI regression workflows.

This inventory is a compatibility target, not a claim that every feature is production-ready on all physical hardware. Existing caveats and hardware-specific test requirements remain in force.

## Migration stages

### Stage 0 — Baseline and migration controls (current)

- Freeze the migration base at the current `main` commit.
- Record the subsystem inventory and acceptance gates.
- Keep migration isolated and preserve the existing CI workflows.
- Review the existing Rust rewrite as a source of candidate modules, not as a replacement branch.

**Exit criteria:** migration branch exists; baseline and no-regression rules are documented.

### Stage 1 — Rust workspace and bootable vertical slice

- Add a dedicated freestanding Rust kernel crate under `rust/` without changing the existing C build.
- Establish reproducible toolchain, linker, panic, target, and artifact settings.
- Add a separate Rust CI workflow that builds the kernel, validates the Multiboot2 image, and boots it in QEMU using serial boot markers.
- Keep the C build and all existing workflows green.

**Exit criteria:** both implementations build; Rust kernel reaches a deterministic QEMU boot marker; no existing CI workflow is removed or weakened.

### Stage 2 — Architecture and boot contracts (in progress)

Implemented in the isolated Rust kernel:
- Bounded Multiboot2 information-block validation, including pointer alignment, total-size bounds, reserved fields, tag bounds/alignment, end tag, module minimum size, memory-map entry sizing, and framebuffer tag minimum size.
- Flat 32-bit GDT with ring-0/ring-3 code/data descriptors and a 32-bit available TSS descriptor.
- TSS loaded into TR with the bootstrap kernel stack configured as ESP0.
- A 256-entry IDT with dedicated normalized stubs for CPU exceptions 0–31. Assembly normalizes exceptions with and without CPU-pushed error codes, saves general-purpose registers, and dispatches a stable diagnostic frame to Rust.
- Page Fault diagnostics capture CR2 and the CPU error code; the QEMU not-present-page self-test validates the expected fault address and access bits.
- The dual 8259 PIC is remapped to vectors 0x20–0x2F and all 16 IRQ lines remain masked.
- IRQ stubs for vectors 0x20–0x2F normalize the stack frame and call a Rust dispatcher. The dispatcher validates the vector and acknowledges the corresponding PIC IRQ.
- PIC EOI ordering is implemented and self-tested without issuing test I/O: master IRQs receive a master EOI; slave IRQs receive slave EOI followed by master EOI.
- PIT channel 0 is programmed in square-wave mode at 100 Hz, with a checked 16-bit reload divisor and a monotonic atomic tick counter updated by the IRQ0 dispatcher. IRQ0 remains masked and CPU interrupts remain disabled.
- PIC IRQ mask/unmask/query APIs preserve the prior CPU interrupt-enable state, reject invalid IRQs, and automatically manage master cascade IRQ2 when slave IRQs are enabled or disabled. Pure transition tests cover cascade ordering and invalid operations.
- CPUID feature discovery for PSE, PAE, APIC, SSE, and SSE2.
- QEMU ISO boot validation and serial-marker checks are part of Rust CI.

Remaining in this stage:
- Add IRQ-specific runtime tests with a controlled, known in-service source before selectively unmasking any line.
- Add broader IRQ runtime tests and an SMP-safe interrupt-controller synchronization strategy before AP startup.
- The PIC mask API preserves the caller's IF state, validates IRQ numbers, and maintains the slave-to-master cascade invariant. Its critical section protects only the bootstrap CPU from local IRQ reentrancy; it is not SMP-safe until a global PIC lock is introduced.
- `IrqSpinLock<T>` disables local maskable interrupts before spinning on its atomic lock, releases the lock before restoring the caller's saved EFLAGS, and supports nested guards by restoring the exact saved IF state. QEMU self-tests verify exclusion, IF masking while held, release, and reacquisition. It does not make arbitrary interrupt-handler locking safe: lock ordering and bounded handler behavior remain mandatory.
- QEMU runtime validation now resets the PIC, reprograms PIT channel 0, selectively unmasks IRQ0, enables CPU interrupts only for a bounded tick-delivery window, verifies that the atomic tick counter advances, then executes CLI and remasks IRQ0 before continuing.
- Extend timer validation beyond the bounded bootstrap IRQ0 smoke test before enabling preemption or relying on timer interrupts.
- Specify interrupt-frame, stack, calling-convention, and per-CPU data layouts explicitly.
- Keep unavoidable assembly small, documented, and covered by ABI tests.

**Exit criteria:** QEMU reaches the stage-2 serial marker; malformed boot metadata fails closed; GDT/TSS/IDT initialization is validated; normalized exception-frame and page-fault CR2 tests pass; PIC remapping/masking, IRQ dispatch-stub integration, and EOI ordering tests pass before enabling interrupts.

### Stage 3 — Memory management and synchronization (in progress)

- Implement a Multiboot2-backed physical frame allocator with low-memory, kernel, boot-information, and module reservations. The allocator is capped at the 256 MiB identity-mapped physical window.
- Add 32-bit PAE paging: a 256 MiB 4 KiB identity map, a reserved F0000000..FFFFFFFF kernel MMIO window, CR0.WP enforcement, and page map/unmap primitives.
- Add an SMP-safe atomic spin lock with RAII guard, blocking acquisition, nonblocking try-lock, and release ordering. The plain variant does not disable interrupts and must not be acquired from an interrupt handler when interrupted code may hold it. An IRQ-safe variant disables local maskable interrupts before acquiring the atomic lock and restores the exact prior IF state after releasing it.
- Continue with virtual address spaces, heap allocation, and DMA/MMIO abstractions.
- Define ownership and lifetime boundaries for physical memory, page tables, MMIO, and DMA buffers.
- Add QEMU validation for live page mapping, memory access through the mapped virtual address, invalidation, and unmapping.
- Add allocator, mapping, alignment, overflow, and concurrency tests.

**Current status:** physical frame allocation, early PAE kernel paging, a minimal atomic spin lock, and an IRQ-safe spin lock with nesting-aware IF save/restore are implemented. QEMU CI passed on commit `ad376184609ccaf5bcf145dab07ae2cedfc31744`, including live page map/write/read/unmap and allocator checks. The spin-lock validation, normalized exception-frame/page-fault CR2 tests, and masked PIC remapping pass in QEMU CI. Full virtual address spaces, heap, lock-order policy for interrupt handlers, global PIC synchronization for SMP, DMA and MMIO cache policy are not yet complete.

**Exit criteria:** memory tests and QEMU stress tests pass; no allocator or mapping regression against the baseline.

### Stage 4 — Tasks, scheduler, processes, and system calls

**Current status:** the allocation-free scheduler state core is QEMU-tested for task creation and stack-bound validation, fixed-capacity exhaustion and slot reuse, non-wrapping generation-checked task IDs, round-robin selection, yield, block, wake, exit, and the no-runnable-task case. Task context metadata is still descriptive: CPU context switching, construction of an executable initial stack frame, idle-task behavior, and timer-driven preemption are not implemented. The next implementation step is to define and test the exact i686 save/restore ABI before wiring a context switcher into scheduler state transitions.

- Add a fixed-capacity, allocation-free scheduler core with non-wrapping generation-checked task IDs, validated initial task metadata and caller-owned stack bounds, round-robin ready selection, and Ready/Running/Blocked/Exited transitions. This is state-management only; it does not yet switch CPU stacks or execute task entry points.
- Next implement and ABI-test the architecture context-switch primitive, dedicated task stacks, idle-task behavior, and interrupt-frame ownership before adding timer-driven preemption.
- Port context switching, preemption, per-CPU scheduling, process lifecycle, ring-3 transitions, syscall ABI, IPC, pipes, signals, fork/COW, exec, and wait.
- Preserve user-visible syscall semantics and error codes.

**Exit criteria:** existing process, COW, IPC, signal, and user-mode tests pass against Rust.

### Stage 5 — VFS, filesystems, storage, and userland

- Port VFS contracts, RAMFS, persistent LionFS, ATA/block layer, ELF loading, and user-space runtime.
- Port shell and command-line programs to Rust.
- Preserve on-disk compatibility or introduce an explicit, tested migration format.

**Exit criteria:** persistence/reboot tests, VFS integration, ELF execution, and userland command tests pass.

### Stage 6 — Device drivers and networking

- Port PCI enumeration, PS/2, xHCI, USB HID, storage, RTL8139, ARP/IPv4/ICMP, and socket/syscall interfaces.
- Keep hardware ownership, DMA constraints, cacheability, interrupt routing, and reset/recovery paths explicit.
- Require QEMU regression coverage plus physical-hardware validation where the current project already requires it.

**Exit criteria:** existing xHCI keyboard/mouse and network regression tests pass; unsupported hardware fails safely.

### Stage 7 — Graphics, desktop, and applications

- Port framebuffer primitives, compositor, windows, taskbar, launcher, input routing, settings, and applications.
- Preserve the current LionOS visual assets and behavior; do not silently drop desktop capabilities.

**Exit criteria:** Phase 26 GUI and desktop smoke tests pass on the Rust implementation.

### Stage 8 — C removal and release qualification

- Confirm all required kernel, userland, driver, and application code has Rust replacements.
- Remove C sources only after their replacements are integrated and validated.
- Keep assembly only for documented architecture-specific entry/exit glue.
- Run the full CI matrix, ISO/USB build, QEMU boot, persistence, GUI, input, process, and network suites.

**Exit criteria:** no production C implementation remains; all required CI and release checks pass; limitations are documented.

## Validation policy

- Keep the existing C implementation as a behavioral oracle until the Rust replacement reaches feature parity.
- Add Rust tests at the module level and integration tests at subsystem boundaries.
- Use QEMU for deterministic boot and regression tests; QEMU success does not replace physical-hardware validation.
- Preserve build logs and boot serial markers as CI artifacts when useful.
- A green compile alone is not a boot or correctness guarantee.

## Known Rust prototype

The existing `rewrite/rust-kernel` branch contains a substantial `no_std` i686 prototype and a successful historical GitHub Actions run. It is not a safe merge base: compared with current `main`, it is heavily diverged and removes the current userland, assets, and baseline workflows. Its modules and tests should be reviewed and selectively ported into this migration branch.
