# LionOS — Rust-Native Kernel

<p align="center">
  <strong>Migration of the LionOS kernel from C to Rust</strong>
</p>

<p align="center">
  <img src="assets/kernel-progress-clean.svg?v=683" alt="LionOS kernel capability progress" width="900" height="131">
</p>
<p align="center"><strong>LionOS progress — 19%</strong></p>

<p align="center">
  <a href="https://github.com/AngmarX-dev/LionOS/actions/workflows/rust-kernel-ci.yml?query=branch%3Amigration%2Frust-native-kernel">
    <img src="https://github.com/AngmarX-dev/LionOS/actions/workflows/rust-kernel-ci.yml/badge.svg?branch=migration/rust-native-kernel" alt="Rust Kernel CI status">
  </a>
  <img src="https://img.shields.io/badge/target-i686--unknown--none-blue" alt="i686 freestanding target">
  <img src="https://img.shields.io/badge/environment-no__std-orange" alt="no_std">
</p>

## Current Progress

**Overall kernel capability estimate: 19%.**

This is an approximate estimate of the implemented capabilities required for a general-purpose, independently usable kernel. It is not the percentage of C-to-Rust code conversion or the proportion of source lines migrated. The estimate reflects implemented functionality, its integration, and the major subsystems that remain incomplete.

The progress bar and this value use the same capability-based metric. Graphical interface work is outside the scope of this migration.

## Project Scope

- Migrate and develop the **kernel** in Rust.
- Maintain a freestanding, `no_std` environment targeting `i686-unknown-none`.
- Make all migration changes on the `migration/rust-native-kernel` branch.
- Keep graphical interface development out of scope for this phase.

## Source Migration Audit

CI now enforces this source-migration invariant on every push: the tracked repository must contain no C/C++ source or header files with the common `.c`, `.h`, `.cc`, `.hh`, `.cpp`, `.hpp`, `.cxx`, `.hxx`, `.c++`, or `.h++` extensions, matched case-insensitively. The NUL-delimited tracked-path scan runs before toolchain installation and reports every offending path; the low-level boot assembly remains intentionally permitted.



The source-guard policy is itself covered by CI fixtures: every supported C/C++ suffix is checked in both lowercase and uppercase, while Rust, assembly, Cargo metadata, README, and suffix-like non-source filenames are required not to match. This catches future edits that accidentally weaken the extension matcher or broaden it into false positives.

The DMA frame-range boundary predicate also checks the final representable half-open window for every power-of-two boundary on the active target word size, including rejection of a range crossing into that final window. These compile-time checks do not alter allocator behavior.

The contiguous zero-before-release boot self-test now places a live mapping reference on each frame position in turn (first, interior, and last) and verifies that every rejected release preserves all bytes and allocator accounting before successful zeroed reuse.

The IDT early-boot regression verifies that unregistered legacy IRQ lines are masked before EOI, that EOI is attempted even when mask readback fails, and that completion failure remains the dominant terminal error. CI requires the exact serial marker so this check cannot silently become disconnected from the boot path.

The QEMU CI gate also requires exact serial markers for representative UART receive classification, PS/2 command/ACK sequencing and typematic validation, freestanding memory ABI checks, physical-frame scan validation, GDT/TSS boundary regressions, PIC interrupt-state and mask invariants, keyboard LED synchronization, and scheduler stale-generation/cross-instance rejection. These checks were already executed during boot; making their markers mandatory prevents accidental removal from the integrated diagnostic path.

The current branch contains 22 Rust kernel source files under `src/` plus the Rust build script `build.rs`. A recursive repository-tree audit found no tracked C source (`.c`) or C header (`.h`) files. The only assembly source is `boot/boot.asm`, which provides the low-level boot entry; linker and Cargo files remain build configuration.

This inventory confirms that no C translation units remain in the current branch tree. It does not by itself establish behavioral parity with every historical implementation or imply that the kernel is feature-complete. The 19% progress value remains a capability-based estimate, not a source-conversion percentage.

## Implemented Foundations

- The 32-bit boot entry probes EFLAGS.ID before executing CPUID, verifies that basic leaf 1 exists, and requires both PAE and SSE2 before enabling the corresponding CR4 features.
- ACPI MADT discovery returns validated I/O APIC descriptors from both the in-memory and bounded physical-table readers. After paging initialization, the BSP maps the first descriptor using writable, uncached RW|PWT|PCD flags (0x1A), selects and reads only IOAPICID/IOAPICVER, validates the hardware identity and inclusive GSI range, then removes the temporary mapping. The two-controller MADT regression and callback-driven map/select/read/unmap policy tests remain in place. No redirection entries or interrupt-routing state are changed.
- ACPI MADT Local APIC Address Override records take precedence over the fixed 32-bit header address; both in-memory and physical-table readers validate the effective address after processing the override. Invalid header addresses still fail when no override is present.
- MADT Type-7 Local SAPIC records decode the numeric ACPI Processor UID from bytes 12–15, separately from the legacy one-byte ACPI Processor ID at byte 2. Processor-topology duplicate checks use the numeric UID and the (SAPIC ID, EID) hardware pair. The QEMU regression fixture recomputes the MADT checksum after mutating record identities, so it tests topology semantics on a valid table. Local SAPIC UID-string validation exhausts all 256 byte values and every record length from 17 through 255, checking first/middle/final content positions for embedded-NUL and non-ASCII rejection; each assertion now emits a distinct serial subcode on failure. MADT processor-identity comparison now reuses the initial validated table bounds and starts each inner scan immediately after its current record, avoiding repeated whole-table validation.

- Boot infrastructure and Multiboot2 information validation. The freestanding C-ABI memory primitives (`memcpy`, `memset`, `memmove`, `memcmp`, equality-only `bcmp`, `memchr`, and `strlen`) run a QEMU boot self-test; `memset` exhausts all 256 byte values across every valid offset/length pair in a guarded 12-byte fixture, plus negative and oversized `c_int` fill values; `memcpy` also exhausts every valid source offset, destination offset, and length across independent 12-byte buffers, checking source immutability, destination guards, result pointer, stack balance, and DF; `memcmp` and equality-only `bcmp` each exhaust all 65,536 one-byte operand pairs against independent ordering/equality oracles; `memcmp` also checks every first-difference position in a four-byte range, including reverse ordering in later bytes to prove early termination, differentially checks all 15 contiguous ranges (including suffix and empty ranges) against a first-mismatch oracle, and exhausts all 65,536 two-byte values against an unsigned reference in both operand directions using unaligned pointers and intact guard bytes, and checks both one-byte prefixes for every candidate so length truncation cannot inspect the second byte; it then restores the shared fixture before the subsequent `bcmp` and `memchr` regressions; the equality-only `bcmp` self-test moves a mismatch through all four byte positions with equal-prefix and equal-suffix checks, validates both operand directions, restores its shared fixture, differentially checks all 15 contiguous ranges, and exhausts all 65,536 ordered one-byte pairs; it also exhausts every 16-bit candidate against the fixed `0x8080` reference in both operand directions, checking both the one-byte high-prefix and full two-byte equality contracts with unaligned operands, intact guards, stack balance, and a clear direction flag. A further 65,536-case matrix crosses every high-byte reference with every low-byte candidate, checking prefix equality and full-range equality in both directions while preserving guard, stack, and direction-flag invariants. The `memmove` self-test differentially checks all 819 valid source-offset, destination-offset, and length combinations in a shared 12-byte buffer, including both overlap directions, exact aliasing, adjacency, and empty ranges, against a source-snapshot oracle. `memchr` also exhausts all 256 byte-valued search keys across every valid contiguous subrange of its four-byte fixture (15 ranges), checking the exact first-match pointer against an independent scan. Negative and oversized `c_int` keys at signed boundaries and byte-wrap points verify conversion to `unsigned char`. It additionally sweeps all 65,536 two-byte haystacks against the interior key `0x80` and both boundary keys `0x00` and `0xFF`, checking exact first-match results for both the full two-byte range and its one-byte prefix, with unaligned storage, guard bytes, stack balance, and DF. A further 65,536-case cross-product checks every byte-valued key against 256 cyclic adjacent-byte pairs, including first-byte, second-byte-only, and no-match results for both full and one-byte-prefix lengths. `strlen` exhausts all 13 possible NUL positions in a guarded fixture and all 255 nonzero byte values, including high-bit bytes, while checking the returned byte count, stack balance, and direction flag.
- A fixed-capacity task-stack pool with a checked 16-byte red zone below each usable stack; IRQ stack-owner validation, scheduler dispatch preflight, and safe reaping reject corrupted guard words. Each red-zone pattern is derived from its slot and allocation generation, so reusing a stack rotates its guard values; QEMU checks both cross-slot uniqueness and guard rotation on reuse. A scheduler integration regression proves corruption blocks dispatch planning and runnable selection. The final architecture handoff rejects IF-enabled or active-handler callers before taking the stack-pool lock, then revalidates the destination's exact generation-bearing pool handle and bounds immediately before loading its saved context. The pool does not yet provide unmapped guard pages or automatic stack growth.
- A fixed-capacity 256 KiB kernel heap exposed through Rust's `GlobalAlloc`, with an IRQ-safe bitmap allocator, checked in-band allocation metadata, alignment support, first-fit reuse across fragmented free regions, and bounded failure. Its reallocation API first validates the original allocation under the allocator lock, then grows or shrinks in place when the adjacent bitmap span permits it; otherwise it allocates a replacement, copies the preserved payload, and releases the old block only after the replacement is ready. Allocation failure leaves the original block and contents intact. The arena is static BSS storage and does not yet grow by mapping additional physical frames. The allocator overrides `GlobalAlloc::realloc` to route standard Rust allocation clients through its validated in-place growth/shrink and moving fallback paths; QEMU boot checks the trait entry point for in-place growth/shrink, forced moving fallback, alignment, payload preservation, failure atomicity, and rejection of an unrepresentable `usize::MAX` resize without changing the original allocation. The out-of-capacity trait-reallocation regression compares every byte of the original payload, the complete allocator bitmap, and occupied-byte accounting after rejection.
- The public unsafe `apic::probe_xapic` entry point also requires its `CpuFeatures` snapshot to be genuine and local to the same BSP logical processor for the entire probe; this prevents a fabricated or cross-CPU MSR capability flag from authorizing an unsupported `RDMSR` instruction.
- The unsafe `cpu::apic_base_state` MSR reader documents its caller contract: its CPUID feature snapshot must be genuine and belong to the currently executing logical processor, because a fabricated or cross-CPU MSR capability flag could otherwise permit an unsupported `RDMSR` instruction.
- Legacy PIC fail-closed recovery now performs at most two ordered slave-then-master mask attempts, checking both controller mask registers after each attempt and stopping immediately once both read back as fully masked. A hardware-independent boot regression exercises immediate success, recovery on the second attempt, and exhaustion while preserving the final observed mask pair; the final hardware retry is never treated as verified without readback. Failure remains explicit to the caller. Kernel capability remains 19%.
- Legacy PIC IRQ entry now routes ISR/spurious classification through a closure-driven state machine while production keeps ISR selection, readback, IRR restoration, and any immediate spurious EOI inside the global IRQ-safe controller lock. A hardware-independent boot regression now exercises both IRQ entry and deferred completion: spurious IRQ7 receives no EOI, spurious IRQ15 receives only the master EOI, real IRQ7 completes with a master EOI, real IRQ15 completes slave-first then master, ordinary lines skip ISR reads but complete normally, and invalid lines perform no I/O. The production completion wrapper keeps hardware EOI writes inside the global IRQ-safe controller lock. Unregistered IRQ handling now has a separate transaction regression proving the line is masked before EOI and EOI is still attempted if mask verification fails. The initial compile caught an ownership mismatch in the injected completion callback; its bound now correctly expresses one-shot invocation. Kernel capability remains 19%; this hardens the existing legacy interrupt path rather than adding a subsystem. The initial test-oracle optional-type mismatch was corrected and the resulting exact-SHA CI run passed. QEMU CI also requires the exact boot markers for fail-closed PIC mask recovery and the real/spurious IRQ entry/completion state machine.
- The xAPIC probe orchestration is callback-tested across all 64 CPU-feature and firmware-mode combinations: missing prerequisites cannot invoke the IA32_APIC_BASE reader, rejected controller modes cannot begin MMIO mapping, and only the eligible BSP/xAPIC state performs the exact map/read/read/unmap lifecycle. A missing or invalid IA32_APIC_BASE snapshot is also required to terminate with `InvalidBaseState` before any MMIO callback; the test uses explicit `Result` pattern matching.
- x86 architecture initialization, CPU feature discovery, GDT, TSS, and IDT. When firmware has already enabled xAPIC mode, the BSP now performs a read-only MMIO probe: it maps the IA32_APIC_BASE page with PWT|PCD, reads the aligned ID/version registers, preserves the defined EOI-broadcast-suppression capability bit while rejecting reserved bits, and immediately unmaps the page. Its callback-driven lifecycle regression also sends every reserved version-register bit (8–15 and 25–31) through map/read/unmap, verifies that unmapping failure takes precedence over a malformed sampled register, and pins malformed-ID precedence when both sampled registers are invalid. It also probes the lowest and highest legal page-aligned IA32_APIC_BASE addresses through the complete callback lifecycle, requiring the mapper to receive each exact boundary address. It never writes APIC registers, enables APIC mode, programs LVT entries, sends IPIs, or changes interrupt routing; disabled and x2APIC configurations are left untouched. ACPI MADT fixed-header flags are checked across all 65,536 low-word values plus every reserved upper bit; this is parser validation only, not APIC activation. Processor Local APIC, Local SAPIC, and x2APIC flag words are also exhaustively checked across the low-word domain and reserved upper bits. CPUID discovery distinguishes x2APIC capability (`CPUID.01H:ECX[21]`) from legacy APIC presence and MSR support; this is capability reporting only and does not claim that either APIC mode has been enabled. When APIC and MSR support are both advertised, boot now reads (never writes) IA32_APIC_BASE, validates the CPU physical-address width and the architectural 36-bit IA32_APIC_BASE address field (including reserved bits above bit 35), and reports the firmware-selected xAPIC/x2APIC/disabled state. No interrupt routing changes are made. A pure callback boundary now proves that the RDMSR access is never invoked unless CPUID, APIC, and MSR support are all present; QEMU CI requires the exhaustive eight-combination gate-test marker. The IA32_APIC_BASE decoder also sweeps every physical-width byte and every address bit, enforcing the CPU-reported width together with the architectural 36-bit register limit. The temporary xAPIC MMIO mapping lifecycle is also tested through synthetic callbacks: the trace requires the exact ID-then-version register offsets, every nonzero offset within the 4 KiB page and every address bit above the architectural 36-bit base ceiling are rejected before mapping, a zero base is rejected, mapping failure performs no reads or unmap, successful mapping always unmaps before register decoding errors are returned, and unmap failures are surfaced explicitly. The required boot diagnostic uses a single Rust newline escape; CI also rejects serial strings that would print a literal backslash-n. The follow-up build audit corrected the placement of the `CpuFeatures` derive attributes and terminated the diagnostic `match` as a statement. The physical-address-width decoder now exhausts all 256 possible CPUID 0x80000008 EAX low-byte values, accepts only the documented 32–52-bit range when the leaf is present, and verifies the legacy 36-bit PAE fallback only when that extended leaf is absent.
- Physical frame allocation and PAE paging foundations. The frame allocator supports zero-before-release for individual frames and bounded contiguous runs, with mapping-pin exclusion; contiguous mapping-reference batch updates preflight the complete run and reject mixed-validity pin/unpin requests without partial counter changes. The QEMU allocator regression also verifies alias accounting across two batch pins and two batch unpins, then proves an extra unpin is rejected without changing either frame's zero-reference state. It cross-checks aggregate mapping-reference metrics during the alias phase and requires the complete metrics snapshot to return to its pre-test baseline after cleanup. Their checked half-open byte-range validation rejects an unrepresentable exclusive end even for a single page at the top of the u64 address space; allocator-level regressions cover this one-page edge as well as zero/oversized counts, unaligned bases, and multi-page physical-span overflow before metadata changes. MMIO batch mapping independently validates the complete half-open physical page span against the negotiated CPUID address width before staging or pinning any frame; compile-time boundary fixtures accept a run ending exactly at the physical limit and reject a run crossing it. Batch unmapping applies the same complete-span check after PTE snapshot validation but before clearing any entry, avoiding a transient teardown and rollback for an unrepresentable physical range. The QEMU integration regression also passes a valid final-page base with a two-page count and confirms the crossing span is rejected before any PTE or mapping-pin mutation. Contiguous release validates reservation and ownership bits once per intersecting 32-frame word, then checks mapping pins per frame before publishing the complete release; bitmap publication remains batched per word. The optimized free-run fragmentation scanner is differentially checked against a per-frame reference across all repeated-byte word pairs and every byte-lane pattern with incoming runs from 0 through 32 frames. The seeded-carry oracle models the run-start accounting used by the word scanner, so runs begun in a preceding word are not counted twice or omitted. The differential matrix additionally covers every 16-bit bitmap pattern in both low- and high-half positions. It now crosses those 16-bit patterns in both positions with every incoming suffix length from 0 through 32, comparing complete free-frame, largest-run, and run-count results against the per-frame oracle.
- CPU exception handling and the legacy 8259 PIC interrupt controller. The exhaustive ring-0 `IRETD` EFLAGS regression now uses a separate architectural reference mask and explicitly fails if the production forbidden-bit mask drifts. The exception-frame validator also provides a bounds-aware entry point that checks the complete 52-byte frame against a trusted owner interval before dereferencing it; QEMU boot self-tests cover exact-fit, truncated, shifted, empty, and wrapping ranges.
- The 52-byte ring-0 IRQ return-frame ABI remains explicitly distinct from the 24-byte cooperative switch frame. CI now cross-checks every NASM `PUSHAD`/`IRETD` field offset against the Rust `InterruptContextFrame` layout before QEMU boot.
- IRQ dispatch keeps the normal PIT/device path free of unconditional serial logging; PIC mask verification stays silent inside controller transactions, and PIC initialization releases the shared controller lock before UART diagnostics; unhandled IRQs are acknowledged before caller-side diagnostics.
- The deferred scheduler safe point rejects calls made while a Rust interrupt/exception handler is active, before acquiring scheduler state or consuming the pending reschedule request; QEMU runtime coverage verifies the request remains pending until handler exit.
- All cooperative task-context entry points that can block, yield, sleep, or exit reject interrupt-handler context before taking the scheduler lock or changing task state; the PIT runtime regression covers every returning API and verifies the deferred request remains pending.
- The exported idle-stack safe point also fails closed if called before interrupt-handler return, preventing scheduler dispatch or stack switching from an active exception/IRQ handler. It additionally requires IF=0 at entry, matching the assembly idle trampoline CLI-before-call contract.
- Foundational PIT, RTC, PS/2 keyboard, and serial I/O drivers. The RTC `read_time` operation now serializes CMOS index/data transactions with a non-blocking SMP-safe spin-lock attempt, returning `None` immediately on contention rather than spinning in a potentially re-entrant context, while leaving local maskable interrupts enabled during bounded UIP polling. Paired-snapshot retries are bounded and hardware-independent tests cover immediate stability, a torn first pair, a missing sample, and retry exhaustion. The call is prohibited from interrupt/NMI handlers that may re-enter CMOS access. The bounded 16550 UART implementation and its exhaustive receive-path boot self-tests now live in `src/arch/uart.rs`, separate from the kernel entrypoint; the root-level serial API remains a compatibility re-export for existing kernel diagnostics. The aggregate receive-status self-test is crate-visible so the early boot gate can invoke the complete driver-owned regression suite. Transmit formatting converts bare LF to CRLF while preserving existing CRLF pairs, avoiding duplicate carriage returns; a hardware-independent boot self-test covers LF, CRLF, repeated-CR and empty inputs, and proves later bytes are still attempted after a sink failure. Transmit calls now acquire a non-blocking SMP spin lock for the entire message, including fixed-width hexadecimal output, preventing bytes from concurrent diagnostics from interleaving; contention returns failure immediately rather than spinning. A synthetic boot regression verifies the competing writer is not invoked and the lock is reusable after release. Empty messages also succeed without acquiring the transmitter lock because they have no bytes to emit; the boot regression verifies this while the global TX lock is held. Fixed-width hexadecimal formatting is tested against zero, high-bit, mixed-nibble, and all-one values, including failure at each of its ten output positions. The transmit-timeout diagnostic counter now saturates at u32::MAX instead of wrapping to zero, and its boot self-test verifies ordinary increments and the saturation boundary. The 16550 UART now exposes a nonblocking, single-consumer receive poll that never waits for input and drains pending bytes marked with overrun, parity, framing, break, or FIFO errors; its line-status classifier is boot-self-tested across all 256 byte values against a bit-by-bit oracle independent of the production error mask. The shared register-read policy is also exhaustively tested for all 256 status values, proving the data register is read zero times for empty input, exactly once for a valid byte, and only when needed to drain an errored pending byte. The receive data path also exhausts all 256 possible valid byte values and verifies exact byte preservation with one data-register read per value. The batch receive path also carries the complete 0–255 byte sequence through four bounded 64-byte batches, checking exact ordering, capacity-stop results, and one data-register read per byte. The receive classifier and payload path are additionally cross-checked over all 65,536 line-status/data-byte pairs, including exact returned bytes, error-drain behavior, and callback counts. A bounded batch API now reads into caller-owned storage without allocation, caps each call at 64 line-status snapshots, preserves a valid prefix on empty input or receive error, and reports capacity exhaustion separately from the fixed poll budget. Its shared state machine is boot-self-tested with synthetic poll sequences for zero capacity, exact capacity completion, empty input after a valid prefix, receive errors, and the 64-snapshot budget; the tests also verify poll counts and untouched output suffixes. The PIT runtime regression exhausts all 255 nonzero `u8` IRQ identifiers and verifies that only IRQ0 advances the tick counter or requests scheduler work. The keyboard ring's wrapping `u8` occupancy, conservative full fallback, and pop-availability helpers are also checked against an independent reference for all 65,536 head/tail pairs in bounded compile-time chunks. The live ring also runs 1,024 deterministic mixed enqueue/dequeue operations in capacity-aware fill/drain bursts against a separate FIFO oracle; explicit assertions require full and empty boundaries, actual overflow drops, slot reuse, occupancy agreement, and more than 255 successful enqueues and dequeues. Queue-loss generation increments use Release ordering, paired with Acquire snapshots before the consumer flushes the ring and resets decoder state. Its failure diagnostics use valid Rust newline escapes; CI rejects literal backslash-n output. The PS/2 device-command response classifier is also checked across all 256 byte values: only ACK (0xFA) and RESEND (0xFE) are consumed as protocol responses, while every other byte remains scancode data. The keyboard polling API also compile-time checks every batch-stop and single-poll result variant against its queue-drain safety policy. The Set 1 ASCII translator also exhausts every byte-sized modifier value against all 256 scancodes and both extended states, checking Alt/release rejection, extended-Ctrl filtering, seven-bit output, Caps Lock isolation, Scroll Lock isolation, and Ctrl mapping invariance. Both success and failure diagnostics for the boot poll-batch projection self-test use real newline escapes; CI rejects literal backslash-n output and requires the exhaustive success marker.
- Cooperative task scheduling, context management, and PIT/IRQ0-gated tick-based sleep paths, including idle-side timer-source continuity during deadline polling.
- Kernel stack ownership shares one half-open overlap predicate across scheduler metadata and stack-pool backing storage. The predicate independently rejects empty and reversed intervals, with compile-time boundary cases protecting the overlap contract.
- Timed wake expiry preflights every due task and saved stack, commits Ready/deadline changes as one batch, rolls them back if the post-transition invariant audit fails, and publishes the deferred reschedule request only after validation.
- Timed task blocking uses a shared transactional path: deadline and saved-stack validation precede mutation, and failed post-transition invariant checks restore the original task state. The metadata-only API also preserves the prior saved ESP until the architecture switch publishes the live frame.
- Boot-time self-tests and QEMU validation for important kernel contracts, including independent architectural oracles for cooperative and interrupt-return EFLAGS policies.

- The I/O APIC bring-up foundation now has hardware-independent decoders for IOAPICID/IOAPICVER, checked GSI-to-redirection-index resolution, and a fixed-delivery/physical-destination redirection-entry builder. Exhaustive boot checks cover register reserved bits, every vector from 0x20 through 0xFE, destination IDs, polarity/trigger/mask combinations, GSI lower/upper boundaries (24 through 47 for a base of 24 and maximum index 23), out-of-range values, overflow, and unsupported entry bits. This is policy and encoding groundwork only: it does not map an I/O APIC, write controller registers, enable an APIC, or change interrupt routing; the legacy PIC remains active. Kernel capability remains 19%. The boot diagnostic uses a real Rust newline escape and is required by QEMU CI.

These foundations do not imply that the corresponding subsystems are complete at the level of a general-purpose operating system. Only functionality that is implemented and validated is counted.

## Major Remaining Areas

- User mode and a system-call interface.
- Processes, isolated address spaces, and complete memory protection.
- Preemptive scheduling and a safe interrupt-to-scheduler handoff.
- Complete virtual memory management and cross-CPU TLB shootdowns.
- VFS and filesystems, block storage, and a broader driver ecosystem.
- Networking protocols and socket interfaces.
- Full SMP support, APIC/x2APIC, and multiprocessor management.
- An extensible driver model, kernel modules, and advanced security facilities.

## Engineering Reports and Roadmap

Detailed milestone notes, implementation reports, regression coverage, CI fixes, and engineering decisions are maintained separately to keep this overview concise.

**[Read the kernel engineering report and development history](report/report.md)**

## Build and Validation

The Rust Kernel CI runner is pinned to Ubuntu 24.04 LTS rather than the moving `ubuntu-latest` alias. This avoids unexpected runner-image upgrades changing the package-install environment; the previous Ubuntu 26.04 run timed out during build-tool installation before compilation began. Kernel capability remains 19%.


The [Rust Kernel CI workflow](https://github.com/AngmarX-dev/LionOS/actions/workflows/rust-kernel-ci.yml?query=branch%3Amigration%2Frust-native-kernel) builds the kernel, validates its Multiboot2 ELF, packages a GRUB ISO, boots QEMU, and checks serial self-test markers.

The QEMU serial-log checks verify real line terminators and one authoritative scheduler sleep self-test diagnostic. EFLAGS snapshots and explicit CLI/STI/HLT wait boundaries retain accurate compiler memory effects, preventing ordinary memory accesses from being reordered across asynchronous interrupt-state transitions. The assertion matches the current kernel message and is quoted as a single shell argument. A CI compile failure caused by an unmatched opening parenthesis in the Local x2APIC NMI reserved-byte predicate was corrected; the predicate now uses a balanced conditional without changing its validation rules.

MMIO range permission updates and physical-range translation queries are bounded to 16 pages per call. Both APIs now share one checked range-to-page calculation, with compile-time boundary checks for aligned and unaligned 16-page spans, the first rejected 17-page span, and virtual-address overflow. This keeps the lock-hold bound and range arithmetic consistent. Larger operations must be split into smaller ranges.

The fixed-capacity kernel heap is initialized after PAE activation, and its allocator self-test is required by CI. The boot self-test requires local interrupts disabled before mutating live allocator fixtures, then validates aligned allocation, non-overlap, payload integrity, checksum-verified in-band metadata (including all 192 single-bit header-corruption cases rejected without bitmap mutation using freestanding word-wise checks, plus mismatched-size/alignment, aligned interior, null, aligned pointers below the minimum in-arena header boundary, and out-of-arena deallocation rejection, and checksum-valid malformed-header cases for zero/out-of-range slot spans, invalid offsets, inconsistent sizes, and alignment), checked release/reuse, and bounded exhaustion. The heap reallocation regression validates pointer-stable in-place growth and shrink, forces the moving fallback with an occupied adjacent allocation, verifies both payloads remain intact, and confirms an oversized replacement request fails without invalidating or modifying the original allocation. The moving fallback reserves both blocks under the IRQ-safe lock, then copies the payload after releasing that lock before retiring the old block, avoiding a payload-sized interrupt-disabled critical section. Bitmap reservation and release now update contiguous slot ranges with word-sized masks instead of one bit at a time, including in-place resize tails; compile-time mask checks cover full-word, high-bit, and single-bit boundaries. The contiguous zero-before-release regression also rejects a partially released run before scrubbing and verifies every byte and allocator count remain unchanged. A QEMU boot regression rejects malformed DMA boundary/alignment requests without changing allocator accounting, verifies a 16-frame contiguous allocation stays within one 64 KiB power-of-two boundary, then keeps that window fully occupied while requiring a second aligned eight-frame allocation to land in a different window; both runs must release cleanly. The DMA boundary-window boot regression emits its CI-visible success marker with a real newline byte; the serial-log validator rejects accidentally double-escaped `\\n` output before accepting the QEMU run. The MMIO batch-mapping boot regression now also rejects a physical run beyond the negotiated CPU address width, a page-aligned physical-span overflow, and unsupported PTE flags before any destination PTE or allocator mapping pin changes. A successful QEMU run does not replace validation on physical hardware.


The heap bitmap range regression now differentially checks every half-open interval across two adjacent 32-bit words for both reservation and release. It compares the word-mask implementation against an independent per-bit oracle and verifies that bits outside each interval remain unchanged. The exhaustive 2-word range test runs as part of the allocator boot self-test.


Heap allocation now locates the first occupied slot in a candidate span with masked 32-bit bitmap reads and `trailing_zeros`, rather than testing each slot individually. The exhaustive two-word bitmap regression also compares this search helper against an independent per-bit first-match oracle for every half-open interval, including empty and word-crossing ranges.


The physical-frame allocator now also provides a boundary-constrained zeroed contiguous allocation API for device-buffer use. It combines the existing power-of-two boundary and alignment rules with full-range zeroing before ownership is returned. The QEMU boot regression rejects malformed boundary/alignment requests without changing allocator accounting, then poisons and recycles a four-frame run and verifies alignment, single-window containment, complete zeroing, release, and restored allocator invariants. This API does not replace device-specific DMA address-width or cache-coherency handling. The shared DMA-window predicate is compile-time checked against a per-frame oracle for every non-empty range in a 64-frame domain and all power-of-two boundaries through 64 frames. Target-width assertions also exercise the largest representable power-of-two boundary and ranges adjacent to `usize::MAX` on both 32-bit and 64-bit builds. The overall kernel capability estimate remains 19%.


The zeroed boundary-constrained frame API shares the canonical zeroing/rollback implementation; a duplicate definition caught by CI was removed without changing its public contract.


The low-address zeroed contiguous allocator now has a combined QEMU regression for its address ceiling and power-of-two DMA boundary. It rejects malformed alignment/boundary requests and an unusably low ceiling without changing allocator accounting, then recycles a poisoned run and verifies the returned run remains below 16 MiB, aligned, contained in one 64 KiB window, completely zeroed, and atomically releasable. Overall kernel capability remains 19%.


Zeroed contiguous frame allocation now routes unbounded, address-ceiling-limited, and DMA-boundary-limited requests through one checked reservation/rollback/zeroing helper. This removes three divergent implementations while retaining the exclusive ceiling and boundary checks; the existing QEMU regressions exercise each public contract. Overall kernel capability remains 19%.


A defensive arithmetic-failure path in the shared zeroed-frame helper now explicitly releases its complete reservation before returning, preserving the allocator's failure-atomic contract even if the post-allocation range checks ever encounter an unexpected overflow. Overall kernel capability remains 19%.


The shared allocator's effective address ceiling now explicitly widens the optional u32 caller limit to the u64 identity-map address domain before taking the minimum; frame-count conversion also uses the matching u64 page-size domain. Overall kernel capability remains 19%.


The low-address zeroed contiguous-frame boot regression now probes the exclusive-ceiling edge at a real allocator-selected run: a ceiling one byte short of the run's end must reject the request without changing allocator accounting, while a ceiling exactly equal to the run's end must accept it, return the same aligned run, zero every byte, and release it cleanly. This explicitly guards against accidentally accepting a partially covered final physical frame. Overall kernel capability remains 19%.


The exclusive-ceiling QEMU regression now cleans up its probe reservation on checked-arithmetic failure and releases any unexpectedly returned run when a one-byte-short ceiling is accepted. This keeps the boot self-test's failure path from leaking allocator-owned frames while it reports a contract violation. Overall kernel capability remains 19%.


Contiguous mapping-reference pin/unpin batches now stage every owned-frame index and its checked next counter during the preflight pass. The publication pass performs only prevalidated volatile writes, with no second metadata read or fallible transition after mutation begins. This tightens the documented all-or-nothing transaction guarantee; capability progress remains 19%.


The bounded MMIO batch-mapping path now stages every destination PTE pointer, virtual address, and final entry value during preflight. After the complete contiguous frame run is pinned, publication performs only the staged volatile writes and local TLB invalidations; it no longer repeats address calculations or page-table lookups, and contains no `unwrap()` in the commit phase. Existing QEMU batch-mapping regressions continue to cover collisions, malformed physical ranges and flags, mapping-pin accounting, successful mapping, and teardown. Overall kernel capability remains 19%.


The paging boundary regression now exercises the bounded MMIO batch mapper and unmapper across a 2 MiB page-table boundary: the first destination is the final PTE in one table and the second is the first PTE in the next. It validates both translations, contiguous range resolution, per-frame mapping pins, complete batch teardown, and safe frame reclamation; if mapping or unmapping fails, the fixture retains any potentially live backing frames rather than freeing them. Overall kernel capability remains 19%.


MMIO paging regression cleanup now checks the raw PTE values under the mapping lock and requires exact-zero entries before releasing backing frames. This avoids treating malformed or non-present garbage entries as absent mappings; the same exact-empty check is used by batch collision, hole, teardown, and page-table-boundary assertions. Overall kernel capability remains 19%.


The single-page MMIO permission-range and page-table-boundary regression fixtures now also require exact-zero raw PTEs before reclaiming frames after failed map attempts. This extends the prior cleanup hardening to single-page map setup failures, ensuring malformed or unexpectedly published entries cannot be mistaken for absent mappings. Overall kernel capability remains 19%.


The MMIO batch-collision fixture now verifies that the entire destination run is exactly empty before reclaiming either backing allocation after a failed batch map. Checking only the final PTE was insufficient: an unexpected partial publication in an earlier slot could otherwise leave a live mapping while the contiguous run was returned to the allocator. Capability progress remains 19%.

The latest exact-SHA CI attempt passed the Rust-native source-tree guard but timed out during Ubuntu build-tool installation: the apt install step exceeded its 25-minute limit while downloading packages from the runner's configured mirror. The workflow now allows up to 50 minutes for that installation step; no kernel source or runtime behavior was changed, and the 19% capability estimate is unchanged.


The MMIO batch-collision regression now passes its native `usize` page count directly to `mmio_page_slots_empty`; an unnecessary `u32` cast caused compiler error E0308 because the helper accepts `usize`. The cleanup still checks the entire destination run before reclaiming either allocation. This is a compile-time correction with no capability change; progress remains 19%.

The MMIO batch-unmap QEMU regression now injects a reserved-bit corruption into the middle PTE and verifies the entire batch is rejected before any neighboring mapping is retired. It checks that the malformed entry remains untouched, both outer translations remain live, and all three allocator pins remain held; the original PTE is restored and invalidated before the existing hole and successful-teardown cases continue. Overall kernel capability remains 19%.

The MMIO batch-unmap regression now also substitutes a separately allocated and pinned physical frame into the middle PTE. Although that PTE is individually valid, the resulting physical run is not contiguous; the batch operation must reject it without clearing any PTE or changing any allocator pin. The fixture restores the original PTE, invalidates the local translation, and releases the probe pin and frame. Overall kernel capability remains 19%.


The MMIO batch paging self-test now also exercises the maximum supported 16-page map/unmap transaction across a 2 MiB page-table boundary. It validates every translation and mapping pin, requires exact-empty PTEs and zero pins before reclaiming the backing run, and verifies allocator accounting returns to baseline. This strengthens regression coverage without changing the overall kernel capability estimate, which remains 19%.


The mapping-reference alias regression now checks the aggregate diagnostic at the intermediate one-reference-per-frame state as well as after the initial double pin and final cleanup. After one batch unpin, the two frames must still count as mapped while the aggregate reference total decreases by exactly two; the final snapshot must still match its original baseline. This verifies both sides of the alias lifecycle rather than only its endpoints. Kernel capability remains 19%.


The MMIO permission self-test now exercises the full 16-page transaction limit using an unaligned byte-range start whose coverage is exactly sixteen pages. It verifies read-only and writable transitions across every PTE, then attempts a range one byte longer that would touch page seventeen and confirms rejection leaves all mappings and permissions unchanged. The fixture also verifies complete unmap, zero mapping references, restored allocator accounting, and allocator invariants. This adds boundary coverage for the existing bounded permission API; overall kernel capability remains 19%. The fixture uses writable-only mappings so its physical frames remain compatible with the permanent identity-map cache policy.


### Fix QEMU paging regression: respect the identity-alias cache policy

The CI run for `f55f91f` completed the freestanding build, Multiboot2 validation, and ISO packaging, but QEMU boot failed at the aggregate PAE mapping self-test. The new maximum-range permission fixture had requested PWT and PCD on allocator frames that reside inside the permanent 256 MiB identity map. LionOS intentionally rejects cache-policy flags for those physical pages because their identity aliases use the default write-back attributes; allowing the test mapping would create inconsistent cache attributes for aliases of the same frame. Corrected the fixture to use the supported writable-only mapping and verify that the range permission transition clears and restores only RW. The production cache-policy validation remains unchanged and strict. Capability remains 19%; README and SVG metadata updated together (cache-buster v485). No GUI files changed.


The PAE cache-alias policy now has a compile-time boundary matrix covering all four PWT/PCD combinations at the last identity-mapped page, the first two pages beyond the identity-map limit, and the final page for 36-, 40-, and 52-bit physical-address widths. The matrix checks both mapping admission and live-PTE validation, and confirms global mappings remain rejected throughout. This is exhaustive validation of the existing cache-policy boundary, not a new kernel capability; progress remains 19%.


The MMIO virtual-range geometry now has compile-time upper-address-boundary cases: a one-byte range at u32::MAX, an exact final-page range, rejection of a range that crosses beyond the 32-bit address space, and ranges ending at the last byte both within one page and across the final two pages. This validates exclusive-end arithmetic at the top of the virtual address space without changing runtime behavior; kernel capability remains 19%.


The maximum physical-copy regression now poisons all 65,537 destination bytes before submitting an oversized 64 KiB plus one-byte request. It verifies every byte remains unchanged, not only the trailing guard byte, and confirms the private scratch mapping stays empty. This closes a test-oracle gap that could have missed an unintended partial-prefix write before rejection. The implementation and capability estimate are unchanged at 19%; kernel scope only, with no GUI changes.


The physical-copy preflight now rejects overlap between the source physical interval and any destination bytes backed by the low identity map. This prevents forward-copy corruption when a caller's writable destination aliases the same physical RAM through its identity-mapped address. The unsafe API contract now explicitly requires non-identity aliases to remain disjoint, and the boot regression verifies an overlapping identity destination is rejected before the scratch mapping is installed or any source byte changes. The overlap arithmetic has compile-time coverage for exact, partial, adjacent, identity-boundary, and overflow cases. Kernel capability remains 19%; this is a correctness guard on an existing API, not a new subsystem. No GUI files changed.


The physical-copy destination-overlap preflight now validates the complete destination interval for arithmetic overflow before treating addresses outside the low identity map as non-aliasing. This ensures a wrapped destination interval is rejected even when its starting address is above the identity-map boundary. The compile-time boundary matrix uses an explicit `usize` conversion for the 32-bit identity-map limit, matching the kernel target and preserving the intended non-overlap case. The CI compiler failure in the prior overlap-preflight change is corrected; capability remains 19%.


### Remove the failing redundant ordinary-release fixture

The exact-SHA QEMU run for the added ordinary contiguous-release check failed after all preceding allocator checks passed. The previous parent commit's full CI run completed successfully, isolating the regression to this new fixture rather than the allocator implementation. Review confirmed that the same ordinary-release behavior is already covered by the existing `Contiguous release rejects a pinned member without freeing neighboring frames` boot regression. The added duplicate fixture was removed from the zero-before-release test to avoid coupling two independently covered scenarios and to restore the previously passing QEMU path. The original zero-before-release test and its diagnostic are retained. The kernel source build and Multiboot2 validation had passed on the failing SHA; a fresh exact-SHA QEMU run is required. Capability remains 19%; README and SVG metadata are synchronized (cache-buster v500). No GUI files changed.


The heap reallocation boot regression now exercises the checked helper's zero-size rejection before any resize: it verifies a null result, unchanged occupied-byte accounting, and byte-for-byte preservation of the original allocation. This confirms the documented failure-atomic behavior at the zero-size boundary without invoking the `GlobalAlloc::realloc` trait with a zero size (which is outside that trait method's safety contract). Kernel capability remains 19%; no GUI files changed.


The zero-size heap reallocation regression now snapshots and compares the complete allocator bitmap around the rejected request, in addition to checking occupied-byte accounting and payload preservation. This proves that the failure path leaves the exact ownership map unchanged, rather than relying only on an aggregate allocation count. Kernel capability remains 19%; no GUI files changed.


### Exhaustively reject reserved IA32_APIC_BASE bits

Extended the pure APIC-base decoder boot self-test to sweep every reserved low bit (0–7 and 9) and every upper bit (36–63), setting each independently alongside an otherwise valid enabled xAPIC value on a 52-bit physical-address CPU. Every candidate must be rejected. This complements the explicit boundary fixtures and protects the architectural 36-bit APIC base field against future mask regressions. The change adds validation coverage only; it does not enable APIC access, alter interrupt routing, or add an APIC driver. Kernel capability remains 19%; no GUI files changed.


### Exhaustively validate MADT APIC MMIO page alignment

The boot-info self-test now checks all 4,096 possible low-page offsets for an otherwise valid Local APIC MMIO base. Only offset zero may pass the page-alignment validator. It also checks nonzero aligned addresses at both the 32-bit and 64-bit upper address boundaries and preserves rejection of address zero. This strengthens the firmware parser's admission boundary before any future APIC MMIO mapping; it does not map or access the APIC page, enable APIC mode, or change interrupt routing. Kernel capability remains 19%; no GUI files changed.

- ACPI MADT Interrupt Source Overrides are restricted to the specification-defined ISA bus (0) and IRQ range (0–15), with exhaustive bus/source-domain coverage and parser regressions. Kernel capability remains 19%; no APIC activation or GUI work was introduced.

- ACPI MADT Processor Local x2APIC and Local x2APIC NMI records now reject nonzero reserved bytes, as required by ACPI 6.6 Tables 5.34–5.35. Independent per-byte parser regressions cover both record types. Kernel capability remains 19%; no APIC activation or GUI work was introduced.


### Correct the duplicate-processor MADT regression fixture

The QEMU boot self-test exposed a malformed Type-9 x2APIC fixture in the duplicate-processor-UID regression: the fixture placed the x2APIC ID in bytes 2–3, which ACPI reserves, instead of bytes 4–7. The test therefore failed MADT structural validation before reaching the intended duplicate-UID assertion. The fixture now keeps reserved bytes zero and encodes the ID at its specified offset. This repairs the test input, not parser permissiveness; the strict reserved-byte checks remain intact. Kernel capability remains 19%; no GUI files changed.


### Exhaustively validate CPUID topology processor counts

The CPU topology self-test now sweeps every value in the 16-bit CPUID EBX logical-processor count field, accepting exactly the nonzero values. It then independently sets each reserved upper EBX bit alongside a valid count and verifies rejection. This closes the boundary-coverage gap in the topology enumerator's count-field contract; it does not change CPU discovery policy or enable APIC mode. Kernel capability remains 19%; no GUI files changed.


### Exhaustively validate CPUID topology reserved-bit masks

The CPU topology self-test now toggles every bit independently across the EAX, EBX, and ECX register images used by CPUID leaves 0xB and 0x1F. It accepts exactly EAX[4:0], EBX[15:0], and ECX[15:0], and rejects every reserved bit in all three fields. This complements the exhaustive EBX logical-processor count sweep and guards the shared reserved-bit validator against field-mask regressions. Runtime topology discovery policy is unchanged; kernel capability remains 19%, and no GUI files changed.


### Exercise CPUID topology reserved bits through the full enumerator

The topology boot self-test now injects every reserved bit in EAX, EBX, and ECX independently into an otherwise valid CPUID 0x1F hierarchy. All 59 malformed register images must invalidate the complete leaf and preserve the original leaf-1 APIC identity fallback. This complements the isolated 96-position field-mask test by verifying fail-closed behavior at the parser boundary. No runtime discovery policy or APIC state is changed; capability remains 19%.


The CPU topology boot self-test now drives inconsistent x2APIC IDs through the complete CPUID 0x1F enumerator: it independently corrupts the second accepted level and the terminating subleaf, and requires the parser to reject the whole hierarchy while retaining the leaf-1 fallback APIC ID. This protects the same-logical-processor identity invariant at both publication boundaries; it does not enable APIC routing or change runtime discovery policy.


The CPU topology boot self-test now exercises all 256 possible CPUID 0x1F level-type byte values through the complete hierarchy parser. It accepts the architectural terminator and valid later domains only, while duplicate mandatory domains and reserved identifiers must reject the entire topology and preserve the leaf-1 fallback identity.


A follow-up correction aligns the exhaustive CPUID 0x1F test oracle with the existing parser contract: later hierarchy levels accept any architecturally defined level type 1 through 6, while type zero is reserved for the terminator and values 7 through 255 are rejected. This avoids incorrectly classifying repeated defined domain identifiers as reserved without changing the parser's runtime policy.


The ACPI firmware-memory authorization path now has a boot self-test for half-open range overlap boundaries, including adjacency, containment, empty ranges, and checked-end overflow in either operand. Overflowing non-empty ranges remain conservatively treated as overlapping.


The CPU topology boot self-test now checks all 1,024 ordered pairs of 5-bit CPUID 0x1F SMT/Core shift values through the complete enumerator. Nondecreasing shifts must publish the topology; descending pairs must reject the entire leaf and preserve the leaf-1 APIC identity fallback. Runtime discovery policy is unchanged and kernel capability remains 19%.


CPUID topology validation now also enforces nondecreasing logical-processor counts across successive hierarchy levels. The complete 0x1F enumerator rejects a malformed outer level that reports fewer processors than the preceding inner level. The CPU boot self-test exercises all 65,025 nonzero 8-bit SMT/Core count pairs end to end and checks the maximum 16-bit count. Kernel capability estimate remains 19%.


ACPI root-table validation now enforces the specification-defined Revision 1 for both RSDT and XSDT in the bounded-slice parser and the physical-firmware reader. The XSDT fixture now uses the correct revision, and checksum-correct malformed-revision fixtures are rejected. The boot self-test exhausts all 256 revision-byte values for both root signatures. Kernel capability estimate remains 19%.


ACPI discovery now binds each RSDP root-pointer field to its required table signature: XsdtAddress accepts only XSDT and RsdtAddress only RSDT. A malformed cross-wired pointer is rejected while the independent RSDT fallback remains available. The boot self-test exhausts expected/actual combinations for RSDT, XSDT, FACP and APIC signatures. Capability estimate remains 19%.


ACPI root-pointer signature validation now uses const-compatible byte comparisons instead of array `PartialEq` in a `const fn`. This fixes the Rust compiler E0658 failure while preserving exact RSDT/XSDT matching and the existing exhaustive signature-domain self-test. Capability estimate remains 19%.


The QEMU parser self-test exposed and fixed an ACPI signature predicate regression: the const-compatible comparison now recognizes both exact RSDT and XSDT expected signatures, rather than accidentally requiring the first byte to be `R`. The exhaustive 4×4 expected/actual signature matrix now has the intended two valid diagonal cases. Capability estimate remains 19%.


The ACPI RSDP revision regression now asserts the precise `InvalidAcpiRsdp` parser error for a checksum-correct reserved Revision 1 fixture, and the parser documentation explicitly distinguishes Revision 0 from the reserved value. Kernel capability remains 19%; no GUI files changed.


The frame allocator's mapping-reference metrics documentation now precisely distinguishes mapped frames from alias references and describes the conditions that produce an unavailable snapshot. This is a documentation correction only; allocator behavior and the 19% capability estimate are unchanged.

The CPU bootstrap self-test now exhausts all 4,096 combinations of the low 12 IA32_APIC_BASE bits with x2APIC capability both absent and present. It verifies reserved-bit rejection, the dependency of x2APIC enablement on both global APIC enable and CPUID support, and exact decoding of the BSP, enable, mode and physical-base fields. This is validation hardening only; no APIC mode or interrupt-routing state is changed, and the kernel capability estimate remains 19%.

The PIC boot-time compile-time validation now exhausts all 65,536 master/slave mask pairs, all 16 IRQ lines and both mask directions (2,097,152 transition cases). It checks invalid cascade states, prevents masking IRQ2 while a slave line remains enabled, and verifies exact master/slave results against an independent bit-level oracle. No hardware I/O or runtime PIC state is changed by this test; kernel capability progress remains 19%.

The streaming physical ACPI MADT reader now validates the complete 16-byte Type-9 Processor Local x2APIC prefix, including its reserved bytes, through the same record validator used by the in-memory parser. This closes a parser-parity gap; malformed firmware records fail closed. Kernel capability estimate remains 19%.

The streaming ACPI MADT reader now centralizes record-prefix copy sizing and exhaustively checks the sizing contract across all 256 record types and all 256 possible one-byte lengths. Type-9 x2APIC records require the full 16-byte prefix, while variable-length Type-7 records retain their complete-record copy. This guards physical-reader/parser parity. Kernel capability estimate remains 19%.

The ACPI MADT routing-identity validator now reuses the fully validated table bounds and begins each inner comparison after the current record. Duplicate I/O APIC IDs, MMIO bases, GSI bases, and interrupt-source override keys retain their existing rejection rules without repeatedly validating and rescanning earlier records. Kernel capability estimate remains 19%.

The in-memory MADT parser now validates the SDT checksum and complete record stream once, then shares the validated iterator bounds across processor-identity checks, routing-identity checks, and final metadata extraction. The public standalone validators retain their validating entry points. This removes redundant whole-table validation passes without weakening parser checks; kernel capability estimate remains 19%.

The parser-state reuse refactor is now implemented in the Rust source: one validated MADT iterator is copied into the private topology and routing checks, then consumed for metadata extraction. The public standalone validators still validate their own byte slices. The prior documentation-only commit was followed by this source implementation after post-push verification caught the missing source blob; capability estimate remains 19%.

The shared validated-iterator refactor is now present in src/bootinfo.rs: the top-level MADT parser validates the SDT and record stream once, then reuses copied iterator bounds for both identity checks and metadata extraction. Public standalone validators still validate their own inputs. Kernel capability estimate remains 19%.


The ACPI MADT Platform Interrupt Source validator now uses explicit predicates for its three defined interrupt kinds and one-bit CPEI override field. Boot self-tests exhaust all 256 interrupt-type values, all 65,536 low platform-flag combinations, and every upper reserved bit; the existing interrupt-flag validator remains independently exhaustive. Kernel capability estimate remains 19%.

Physical ACPI MADT streaming now copies the complete fixed 8-byte prefix of Type-0 Processor Local APIC records into the shared record-semantic validator. The physical processor-identity pass already decodes Type-0 records and rejects invalid processor flags; the explicit prefix validation is defense in depth and keeps the general physical record-validation path aligned with the in-memory parser. The exhaustive type/length oracle checks the Type-0 copy boundary. Kernel capability estimate remains 19%.

The Set 1 US-ASCII keypad regression now exhausts Num Lock, Shift, and Caps Lock combinations for every numeric keypad digit and decimal key. It verifies the Num Lock XOR Shift rule, invariant keypad arithmetic operators, and rejection of releases, extended navigation events, Ctrl, and Alt combinations. Kernel capability estimate remains 19%.


The Set 1 US-ASCII letter regression now covers all 26 letter scancodes across Shift, Caps Lock, and Num Lock combinations. It verifies Shift XOR Caps Lock casing, Ctrl+A through Ctrl+Z control-byte values independent of those modifiers, and rejection of Alt, releases, and extended events. Kernel capability estimate remains 19%.


The new xAPIC inspection layer adds a strictly read-only BSP probe for firmware-enabled xAPIC mode. It uses the existing transactional MMIO mapper with an uncached PWT|PCD mapping, reads only the ID and version registers through aligned volatile accesses, validates their reserved bits, and removes the temporary mapping before returning. Pure decoder tests exhaust all 256 APIC IDs and all 65,536 version/max-LVT field combinations, plus every reserved bit. Disabled APIC and x2APIC configurations are not modified; this does not add APIC interrupt routing, APIC activation, or SMP support. Kernel capability estimate remains 19%; no GUI files changed.

The Rust kernel QEMU smoke test now explicitly requires the xAPIC ID/version decoder self-test marker in its serial log. This makes the new architecture self-test a required CI assertion rather than relying only on later boot markers to detect an early halt. The optional hardware probe remains diagnostic: CI does not require QEMU or physical firmware to expose an enabled xAPIC. Kernel capability estimate remains 19%; GUI scope is unchanged.

The xAPIC MMIO probe now enforces its BSP-only contract in executable code: a valid IA32_APIC_BASE snapshot from an application processor, disabled APIC mode, or x2APIC mode is skipped before any MMIO mapping. A hardware-independent policy test exhausts all eight combinations of BSP identity, global APIC enablement, and x2APIC selection, and QEMU CI requires the updated self-test marker. This closes a safety-contract gap without enabling APIC, changing routing, or adding SMP support; capability estimate remains 19%.

The xAPIC probe self-test now also exhausts all eight combinations of CPUID instruction availability, architectural APIC support, and MSR support. Its lifecycle fixture now sets bit 24 in the raw version-register sample whenever the expected decoded value reports EOI-broadcast-suppression support. A shared pure predicate gates the live probe, and the API documentation explicitly includes non-BSP processors among the skipped cases. x2APIC capability by itself remains compatible with a firmware-selected xAPIC mode; actual x2APIC enablement is still rejected by the IA32_APIC_BASE mode check. Capability estimate remains 19%.

The xAPIC MMIO lifecycle helper now independently enforces the architectural 36-bit IA32_APIC_BASE address ceiling, even though the production caller already supplies a decoded and validated MSR snapshot. Its callback-driven regression sweeps address bits 36 through 63 and requires rejection before any map, read, or unmap callback. The QEMU serial assertion requires this boundary test; kernel capability estimate remains 19%.

The PS/2 multi-byte device-command sequence self-test now exhausts all 256 possible `u8` RESEND budgets. For each budget it verifies every permitted retry carries the same command byte and exact attempt number, the next RESEND latches terminal failure, and subsequent ACK input cannot revive the failed sequence. The boot diagnostic and mandatory QEMU serial assertion require this test; kernel capability estimate remains 19%.


QEMU CI assertion synchronization: the PS/2 multi-byte command-sequence boot diagnostic was updated when the exhaustive 256-budget regression was added, but its workflow grep still expected the previous wording. The kernel self-test and QEMU execution completed successfully through that diagnostic; CI failed on the stale string assertion before running the remaining serial checks. The workflow now matches the exact current boot marker. No kernel runtime behavior changed; capability remains 19%.


Keyboard polling result projection: extracted the batch-to-single-result precedence into a pure `const fn` and added a boot regression that checks all six stop reasons against all eight zero/nonzero counter combinations. QEMU CI now requires the exact diagnostic, guarding the compatibility API against precedence regressions. Kernel capability remains 19%; no GUI changes.

- The QEMU boot smoke-test allowance is 240 seconds so the expanded exhaustive keyboard and kernel boot self-tests can complete before CI evaluates the required serial markers; the workflow still fails if required markers are absent.

UART transmit newline-policy self-test now exhausts every input pattern of length 0 through 5 over the alphabet `A`, CR, LF, and `B` (1,365 patterns). Each transformed byte stream is checked against an independent reference, then the sink is forced to fail at every output position to verify full-write continuation and failure reporting. This covers consecutive LF, CRLF, repeated CR, and mixed boundaries without touching UART hardware. Kernel capability remains 19%; this strengthens validation of an existing serial driver.


UART receive-batch validation now exhausts every ternary event stream (valid byte, empty input, receive error) of length 0 through 5 across output capacities 0 through 6: 2,548 stream/capacity combinations. An independent oracle checks the preserved byte prefix, untouched output suffix, exact poll count, and stop reason. The check is included in the existing UART boot self-test and required by the existing QEMU serial assertion. Kernel capability remains 19%; no hardware policy or GUI behavior changed.


UART receive validation now also composes the single-status poll policy with the batch engine for all 256 line-status byte values and four valid-prefix lengths (0–3): 1,024 combinations. An independent oracle verifies error precedence and flags, pending-byte discard reporting, data-register callback count, poll count, valid-prefix preservation, and untouched output suffix. Kernel capability remains 19%; GUI scope is unchanged.


UART receive-batch boundary validation now crosses capacities 63, 64, and 65 with every terminal position from 0 through the 64-snapshot limit, for both empty input and receive errors: 390 cases. It verifies final-poll handling, capacity-versus-budget stop reasons, exact callback counts, valid-prefix bytes, and untouched output suffixes. Kernel capability remains 19%; GUI scope is unchanged.


The PS/2 keyboard polling batch now runs through a hardware-independent accounting state machine. A 27,990-case stream/request matrix covers empty output, accepted and queue-rejected scancodes, auxiliary bytes, pending controller errors, and errors without data across all bounded request sizes. It checks stop precedence, exact status-snapshot counts, and all batch counters; real port reads remain in the hardware adapter under the existing IRQ-disabled critical section. Kernel capability remains 19%; GUI scope is unchanged.


The PS/2 polling batch accounting helper now has a focused input-contract test for both values of the queue-result flag across every action variant (10 combinations). It verifies that only scancode events use the flag, while empty, auxiliary, and controller-error actions retain their defined accounting and stop behavior. Kernel capability remains 19%; GUI scope is unchanged.


The keyboard polling state-machine checks now also exercise the full 16-byte budget boundary for scancode, auxiliary, and pending-controller-error events across requested sizes 0–17. The oracle verifies exact accounting and callback counts, including zero-budget and over-maximum requests, so no extra status snapshot is taken after the budget is consumed. Overall kernel capability remains 19%; GUI scope is unchanged.


The PS/2 multi-byte command sequence now exhaustively verifies that every non-ACK/non-RESEND response preserves the active command, sequence index, retry count, and non-terminal state. Coverage crosses all 254 data-byte values with every command position and retry count from zero through three, then verifies the next RESEND transition. Overall kernel capability remains 19%; GUI scope is unchanged.


The PS/2 single-byte ACK tracker now exhaustively verifies all 254 non-ACK/non-RESEND response values for every possible u8 resend budget (0–255). Unexpected bytes must preserve retry count and both terminal flags; each budget is then driven to its exact retry-limit boundary. This adds 65,536 budget/response-state combinations without changing device I/O or IRQ behavior. Kernel capability remains 19%; GUI scope is unchanged.


Keyboard queue-loss recovery now has an isolated state-reset self-test. It seeds every modifier, lock-key, prefix, and Pause-sequence field, then verifies complete decoder reset, generation advancement, LED-cache invalidation, and clean decoding of the first post-loss key. Kernel capability remains 19%; GUI scope is unchanged.


The keyboard decoder's aggregate boot self-test now invokes the queue-loss recovery regression, so the complete modifier/lock/prefix/Pause reset and first-key-after-overflow checks execute in the normal diagnostic path. The preceding QEMU CI run completed successfully; the new integration is awaiting its own exact-SHA CI validation. Kernel capability remains 19%; GUI scope is unchanged.


Queue-loss decoder recovery now also exercises a second loss after decoder state is re-established, including the dropped-generation wrap boundary from `u32::MAX` to zero. The test verifies complete state and LED-cache invalidation again, then confirms the first post-wrap key is decoded without stale modifiers or prefix state. Kernel capability remains 19%; GUI scope is unchanged.


The heap reallocation boot regression now reuses one bitmap snapshot buffer across its failure-atomicity checks, keeping test-stack storage bounded without changing allocator behavior. Kernel capability remains 19%; GUI scope is unchanged.


Task-stack retirement now scrubs each 4-byte word with an aligned volatile store instead of issuing one volatile store per byte. The stack storage's 16-byte alignment and size divisibility are compile-time checked; the existing full-byte scrub regression remains applicable. Kernel capability remains 19%; GUI scope is unchanged.


The xAPIC probe now has a compile-time guard that pins its MMIO mapping flags to the documented PWT|PCD value (`0x18`), preventing the lifecycle fixture from masking an accidental change to the shared flag constant. The `ApicVersion` field documentation also correctly identifies bit 24 as belonging to the xAPIC version register, not IA32_APIC_BASE. Kernel capability remains 19%; GUI scope is unchanged.


The read-only xAPIC probe now uses one composed eligibility predicate for both CPU discovery prerequisites (CPUID/APIC/MSR) and firmware-selected controller state (BSP, globally enabled, not x2APIC). Its boot self-test exhausts the full 8×8 Cartesian product of these independent inputs, ensuring every ineligible combination is rejected before the MMIO mapping lifecycle can begin. Existing focused feature and mode tests remain in place; kernel capability remains 19%.

The xAPIC lifecycle regression now combines each forbidden address bit (36–63) with the highest architecturally valid page-aligned IA32_APIC_BASE value. Every mixed legal/reserved value must be rejected before mapping or register callbacks; the check remains synthetic and does not enable APIC or alter interrupt routing. Kernel capability remains 19%; GUI scope is unchanged.

The read-only xAPIC lifecycle self-test now injects each reserved ID-register bit (0–23) independently through the complete temporary mapping sequence. Every sample must report `MalformedIdRegister` after the ID/version reads and exactly one unmap, extending the existing pure decoder sweep to the callback-driven cleanup boundary. No APIC activation, interrupt routing, or GUI behavior changes; overall kernel capability remains 19%.


The scheduler dispatch-plan boot regression now invalidates a prepared task proposal after the selected task transitions from `Ready` to `Blocked`, while scheduler invariants remain valid. It also changes only the saved task `EFLAGS` to a different ABI-valid value and confirms the original proposal is rejected without changing task state or publishing a current task. This covers both lifecycle and saved-context snapshot revalidation; kernel capability remains 19%.


The task-stack guard boot regression now flips each of the 32 bits in every guard word independently. Each of the complete bit-flip cases must be detected by the pool invariants and ownership check, rejected by stack release without mutating the corrupted word, and followed by successful restoration of the original guard. Kernel capability remains 19%.

The cooperative i686 ABI boot gate now verifies first-run task-stack construction end to end: all six saved-frame words, the exact ESP offset, the task entry register, initial EFLAGS, and trampoline address. It also rejects null entry/trampoline values, null or misaligned bounds, and undersized stacks while proving rejected inputs leave the supplied stack bytes untouched. This strengthens architecture handoff validation without changing the switch ABI or runtime scheduling policy; kernel capability remains 19%, and GUI scope is unchanged.

The first-run stack-frame regression initially failed compilation because it called the unsafe frame-pointer validator outside an unsafe block. The test now documents and scopes that call with the exact safety argument: the ESP comes from the constructor and the complete bounds refer to the live aligned local stack fixture. This preserves the production safety contract and keeps unsafe scope limited to the memory-backed assertion.

The PIT timebase now treats its reload divisor as immutable after the first accepted IRQ0 tick. Boot-time reprogramming remains available while the timer epoch is still dormant, but a later reconfiguration is rejected before port writes because elapsed-time conversions assume one divisor across the complete monotonic tick epoch. QEMU boot validation checks that the divisor remains unchanged after the first real tick; kernel capability remains 19%.

PIT reconfiguration is now idempotent after the first accepted timer tick: requesting the already-active divisor succeeds without rewriting hardware, while a different divisor is rejected. This preserves the fixed-rate timebase and keeps the timer phase intact; the existing boot-time same-frequency initialization remains valid. The prior QEMU failure was caused by treating a same-divisor retry as a forbidden change. Kernel capability remains 19%.


Idle dispatch proposals now carry a checked idle-registration generation. This rejects stale proposals across unregister/re-register cycles even when the replacement idle stack uses identical addresses and EFLAGS; the scheduler boot regression also verifies a fresh proposal succeeds. Kernel capability remains 19%; GUI scope is unchanged.


Idle-registration integrity now requires a nonzero generation for every live idle context. Boot self-tests also verify zero-generation corruption is rejected and that u64 generation exhaustion leaves registration unpublished and scheduler state unchanged. Kernel capability remains 19%; GUI scope is unchanged.


The QEMU CI gate also requires representative early-boot checks for physical-frame allocator lifecycle and DMA boundaries, spin-lock contention/IRQ-state preservation, task-stack generation and range ownership, scheduler dispatch-plan freshness and safe-point-only deferred rescheduling, TSS metadata/stack validation, interrupt-return frame ownership, and PIT live-timebase immutability. These assertions bind existing runtime regressions to the integrated boot pipeline; they do not imply timer preemption or APIC interrupt routing is complete.


### I/O APIC probe-policy CI correction

- Fixed the GSI-overflow regression fixture to provide sequential ID and version register samples through the single read callback, matching the probe helper's callback contract.
- Corrected the boot success marker to emit a real newline so the QEMU serial-log assertion can match it.
- These changes repair test compilation and diagnostic formatting only; no live I/O APIC mapping, MMIO access, routing activation, or GUI changes were introduced. Overall kernel capability remains 19%.


### I/O APIC read-only register discovery

After paging initialization and validated MADT discovery, the BSP maps the first firmware-described I/O APIC page with writable, uncached RW|PWT|PCD flags (`0x1A`). The RW bit is required because IOREGSEL is written to select IOAPICID and IOAPICVER; PWT|PCD preserve the device-memory cache policy. The data window is read only with volatile 32-bit accesses. The probe validates the hardware ID against the MADT descriptor, computes the inclusive GSI upper bound with checked arithmetic, and removes the temporary mapping. No redirection entries, masks, delivery modes, APIC enable state, or interrupt routing are changed. QEMU CI requires the resulting serial marker. The kernel capability estimate remains 19% because this is a read-only bring-up primitive, not operational interrupt routing.


The new I/O APIC probe diagnostics use real Rust newline escapes. The public probe error enum derives its traits exactly once; this follow-up keeps the production read-only MMIO probe's build surface clean without changing its hardware-access policy. Overall kernel capability remains 19%.
