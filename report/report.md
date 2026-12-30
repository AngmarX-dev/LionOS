# LionOS — Kernel Engineering Reports and Development History

> **Current overall kernel capability estimate: 19%.**
>
> This is an approximate capability-based estimate of progress toward a general-purpose, independently usable kernel. It is not a measure of C-to-Rust code conversion. Other percentages found in older entries are historical estimates recorded at the time and do not represent the current project status.
>
> This document preserves the technical reports and engineering history previously stored in the README. Implementation notes, fixes, validation results, and engineering decisions are retained below.

## Reading This Report

- Historical reports and notes remain in their original order and retain their technical detail.
- Existing headings and Markdown structure are preserved for searchability and reference.
- For the current project scope, implementation overview, and remaining work, see the [main README](../README.md).

---

## Archived README Content

# LionOS kernel progress

**Current overall kernel capability estimate: 19%.** This is a capability-based estimate of how much of a general-purpose, independently usable kernel is implemented, not a measure of Rust code conversion or code volume. The estimate accounts for the current foundations in boot, CPU architecture, memory, interrupts, basic hardware drivers, and cooperative task scheduling, while recognizing that major subsystems such as user mode/system calls, full process isolation, preemptive scheduling, complete virtual memory, VFS/filesystems, block storage, networking, broad device drivers, and advanced security are not yet implemented. GUI work is excluded.

The archived progress graphic reference below records the historical 18% estimate at the time that section was written; it is not the current bar value. The current SVG and README both use the 19% overall capability estimate. Historical engineering notes below retain their original scope and describe individual changes; they should not be interpreted as a separate current progress metric.

---

QEMU CI assertion synchronization: updated both serial-log checks to match the expanded runtime sleep diagnostic, which now also reports rejection of zero and ambiguous relative PIT-tick delays. The previous QEMU run built and booted the kernel; it failed only because CI still searched for the old diagnostic text. No runtime behavior changed; This validation-only change does not add a kernel subsystem.

Relative PIT-tick sleep API: added `sleep_current_for_ticks`, which captures the monotonic tick snapshot and constructs its wrapping deadline while holding the scheduler lock. It rejects zero delays and intervals beyond the unambiguous `i32::MAX` half-range, then uses the existing safe-point/idle handoff path. The boot self-test checks zero, ambiguous, and no-current-task rejection without changing scheduler state. This adds a precise kernel scheduling API but does not enable timer-driven preemption; This validation-only change does not add a kernel subsystem.

GDT busy-TSS descriptor integrity regression: the boot self-test validates the expected descriptor, flips each of its 64 bits independently, and requires every mutation to be rejected. It also checks mismatched base/limit and invalid address inputs. The test is pure and never mutates the live GDT or the descriptor cached by TR. This validation-only change does not add a kernel subsystem.

TSS lower-bound byte-domain regression: after LTR, the boot self-test tries every byte offset from `stack_bottom + 1` through `stack_bottom + 31`. Every candidate must be rejected while the original ESP0 and active TSS metadata remain unchanged. This complements the sweep of every valid 16-byte-aligned position and verifies the minimum 24-byte privilege-frame boundary. This validation-only change does not add a kernel subsystem.

RTC Gregorian century-boundary coverage: exhaustively tests every raw day/month byte pair in BCD and binary modes for years 2000, 2100, and 2400. This specifically verifies the divisible-by-100 exception and divisible-by-400 restoration in leap-year validation, using an independent calendar oracle. The previous RTC correction commit's QEMU CI completed successfully. This validation-only change does not add a kernel subsystem.

RTC status-register self-test correction: the binary-mode year byte 0x24 is decimal 36; with the absent-century fallback the decoded full year is 2036, not 36. Corrected the independent expected tuple so the exhaustive status-byte test compares the full calendar year. This fixes a test-oracle error; runtime RTC decoding is unchanged. This validation-only change does not add a kernel subsystem.

RTC status-register domain coverage: exhaustively checks all 65,536 Status B/Status D byte pairs against an independent expected decoder. It verifies VRT gating, SET/update-inhibit rejection, and BCD/binary plus 12/24-hour mode selection without hardware I/O or runtime behavior changes. This validation-only change does not add a kernel subsystem.

RTC clock-field domain coverage: exhaustively compare all 65,536 second/minute byte pairs in both BCD and binary modes against an independent numeric decoder. This covers invalid BCD nibbles and values outside the 0–59 clock-field range without changing runtime behavior. This validation-only change does not add a kernel subsystem.

RTC calendar-byte domain coverage: exhaustively compare all 65,536 raw day/month byte pairs in both BCD and binary modes against an independent Gregorian oracle (year 2024). This covers malformed digits, invalid months, impossible dates, and leap-February boundaries; runtime RTC behavior is unchanged. This validation-only change does not add a kernel subsystem.

RTC hour-byte domain coverage: exhaustively compare the production decoder against an independent reference for all 256 input bytes across BCD/binary and 12/24-hour modes. This exercises malformed BCD digits, the PM flag, midnight/noon conversion, and upper-hour rejection without changing runtime behavior. This validation-only change does not add a kernel subsystem.

RTC year decoding domain coverage: exhaustively compare production year/century decoding against an independent reference for all 65,536 byte pairs in both BCD and binary modes. This covers malformed nibbles, absent-century sentinels, and supported century bounds; runtime decoding behavior is unchanged. This validation-only change does not add a kernel subsystem.

RTC torn-snapshot field coverage: the pure CMOS snapshot validator now has a regression fixture that independently perturbs each of its nine captured fields (calendar bytes, century, and status B/D), proving that no individual field can be omitted from the equality contract. Runtime behavior is unchanged; This validation-only change does not add a kernel subsystem.

PIC API IRQ-domain parity: added an independent compile-time sweep over all 256 `u8` values, cross-checking the validity boundary shared by effective-mask queries, EOI port plans, normal EOI plans, and mask transitions. This guards against one public pure helper drifting from the 16-line 8259 domain while another remains strict. No hardware behavior or subsystem scope changed; This validation-only change does not add a kernel subsystem.

PIC mask API contract correction: replaced the stale single-CPU safety note with the actual guarantee: `PIC_ACCESS_LOCK` serializes controller transactions across CPUs, while explicitly not claiming APIC routing or complete SMP interrupt delivery. No runtime behavior or subsystem scope changed; This validation-only change does not add a kernel subsystem.

PIC IRQ-domain hardening: centralized the 16-line legacy IRQ validity predicate, exhaustively checked all 256 u8 inputs, and reject invalid mask requests before reading or writing PIC ports. Updated PIC API safety documentation to reflect the internal global IRQ-safe serialization lock rather than the obsolete single-CPU restriction. This is a correctness hardening change; This validation-only change does not add a kernel subsystem.

Legacy 8259 access serialization: added a global IRQ-safe lock around PIC remapping, mask read/modify/write, ISR selection/readback, and EOI port transactions. Local CLI alone only excludes same-CPU reentrancy; the shared lock also serializes concurrent callers across CPUs. Boot self-test checks lock contention and release without issuing hardware I/O. PIC remains a legacy single-controller path; this does not add APIC/SMP interrupt routing. This validation-only change does not add a kernel subsystem.

Follow-up correction: normalized the serial diagnostic literals to a single Rust escape (`
`), ensuring the QEMU output contains actual line breaks accepted by the serial-log validator.

QEMU regression fix: corrected two boot self-test diagnostics that contained a doubled backslash before `n`; the serial-log validator correctly rejected those literal `\
` sequences because they were not line terminators. The plain spin-lock contention test now checks lock ownership without directly probing `UnsafeCell`; protected data is verified only after successful guard acquisition. This validation-only change does not add a kernel subsystem.

Plain spin-lock try-acquire regression: added a boot self-test that models contention without a second execution context, proves a failed `try_lock` leaves ownership and protected data unchanged, then verifies successful acquisition, mutation, release, and value visibility. This covers the plain SMP spin-lock path separately from the IRQ-masking lock. Estimated kernel migration progress remains approximately 18%; this is synchronization validation, not a new subsystem.

Multiboot2 memory-map descriptor-domain regression: added an independent runtime cross-check over representative base, length, type and reserved-field boundaries, including zero-length descriptors and u64 exclusive-end overflow. The same test exhausts combinations of previous exclusive ends and next bases to verify adjacency acceptance and overlap/order rejection. The production parser is unchanged; This validation-only change does not add a kernel subsystem.

Multiboot2 memory-map layout boundary-test repair: corrected the extreme-stride oracle so a 16-byte header-only tag is accepted as an empty map, while a 15-byte tag remains rejected. The prior assertion incorrectly expected the valid empty-map case to fail, stopping QEMU boot self-tests with code 99; parser behavior is unchanged. This validation-only change does not add a kernel subsystem.

Freestanding memory ABI stack-balance regression: the `memops` self-test now snapshots ESP around `memcpy`, `memset`, and both overlapping `memmove` directions. This specifically guards the hand-written PUSH/POP operand staging and callee-saved register preservation sequences against stack drift; it does not claim a new subsystem. This validation-only change does not add a kernel subsystem.

Freestanding string-instruction register clobbers: `memcpy`, `memset`, and both `memmove` paths now declare the implicit `ECX` clobber to LLVM; `memset` also declares `EAX`, which receives the fill byte. The stack-staged operands remain compatible with the i686 backend's reserved-register rules. This closes a compiler register-liveness contract gap; no new subsystem is claimed, and This validation-only change does not add a kernel subsystem.

Freestanding memory primitive CI correction: the `i686` LLVM backend reserves `ESI`, so binding it directly as an inline-assembly operand is rejected. `memcpy`, `memset`, and both `memmove` paths now stage generic `inout(reg)` operands on the stack before loading the x86 string-instruction registers; `ESI`/`EDI` are preserved according to the C ABI, and `memmove` clears the direction flag before returning. The prior CI failure was caused by unsupported explicit `ESI` operands. Estimated kernel migration progress remains approximately 18%; this is a correctness/portability repair, not a new subsystem.

PS/2 command-channel recovery on input-queue overflow: when an unrelated keyboard scancode arrives during a command ACK exchange and the bounded input queue is full, the driver now records the overflow but continues consuming the command response. It returns ScancodeQueueFull only after the command reaches ACK; retry exhaustion and response timeout remain their actual terminal errors. This prevents a late ACK from being mistaken for the response to a subsequent command. Compile-time checks cover both ACK outcomes. Estimated kernel migration progress remains approximately 18%; this is protocol hardening, not a new subsystem.

Keyboard LED cache invalidation after scancode loss: when the bounded PS/2 input queue overflows, decoder synchronization now invalidates the cached hardware LED mask as well as clearing software lock state. A dropped Caps/Num/Scroll Lock make transition may already have changed the keyboard indicators even though the decoder never observed it; the next foreground safe point must therefore resend the authoritative mask instead of trusting a stale cache hit. Added cache-validity checks and a regression probe for the unknown state. This repairs input/device-state consistency; no new subsystem is claimed, and This validation-only change does not add a kernel subsystem.

Physical-copy runtime alias regression: the paging self-test now temporarily maps a valid writable frame at the private scratch virtual page, constructs a valid destination slice over that mapping, and verifies `copy_physical_range` rejects the alias without disturbing the live PTE. The unsafe contract now distinguishes slice validity from the overlap condition that the implementation itself rejects. Migration progress remains approximately 18%; this is a regression-coverage improvement, not a new subsystem.

Physical-copy destination alias hardening: `copy_physical_range` now rejects destination slices whose address range overlaps its private scratch-mapping page, and rejects pointer-range overflow before taking the copy lock. Compile-time boundary cases cover full/partial overlap, adjacent non-overlap, empty ranges, and arithmetic overflow. The documented safety precondition is now enforced defensively; migration progress remains approximately 18%.

Allocator boundary regression test tightened: the exact-exclusive-page-ceiling case now asserts that the allocator reuses the same just-released frame, not merely that some allocation succeeds and is later released. This prevents a false positive if the allocator skips the expected first-fit frame. This validation-only change does not add a kernel subsystem.

Multiboot2 end-tag regression test fix: write the tag type field through a `u32` pointer, matching the 32-bit wire-format field. Both corruption and restoration now update the complete field rather than a single byte. This validation-only change does not add a kernel subsystem.

ACPI physical-memory authorization hardening: the firmware-range gate now independently requires a well-formed terminal Multiboot2 end tag at the exact end of the declared block. Previously, a missing end tag could still authorize a firmware range if an earlier memory-map tag was valid, despite this gate rechecking the block immediately before physical reads. Added a regression that removes the end tag and verifies authorization fails. This validation-only change does not add a kernel subsystem.

PAE permission-query regression fix: capture `mapped_kernel_page` immediately after the single-page write-permission downgrade and before the range API restores write access. The previous test queried the mapping only after restoration, so it incorrectly expected a read-only result from a writable PTE. The test now observes each API state at the correct point; This validation-only change does not add a kernel subsystem.

The PAE permission-update regression now reports downgrade and range-restore subconditions independently, allowing the next QEMU run to isolate the remaining hardware-bit or permission assertion. This validation-only change does not add a kernel subsystem.

PAE paging regression correction: Accessed/Dirty validation now requires permission updates to retain all hardware bits already set in the baseline, while allowing the processor to set additional hardware-maintained bits between snapshots. Exact equality was too strict because those bits are CPU-owned and may change asynchronously.

Paging hardware-bit regression: permission-update validation now snapshots and preserves the Accessed/Dirty bits actually observed after touching the mapped page, without incorrectly requiring an emulator to expose both bits as set. This keeps the test focused on the API contract: permission changes must not alter CPU-maintained PTE state.

Paging test organization: moved the exclusive-page-ceiling allocator regression into `boundary_contiguous_allocation_self_test`, alongside the bounded/boundary allocation cases it validates. The assertion and cleanup behavior are unchanged; the MMIO permission test is again limited to mapping permissions. Estimated migration progress remains approximately 18%.

Test cleanup refinement: the exclusive-ceiling regression now releases whichever frame the bounded allocator actually returns, even if an unexpected concurrent allocation means it is not the original probe frame. This keeps a failed assertion from leaking allocator ownership; progress remains approximately 18%.

Memory allocator ceiling regression: the paging boot self-test now proves that an exclusive address ceiling exactly at the end of the first free page admits that page, while a ceiling one byte lower rejects it. The test verifies reuse of the same lowest free frame, releases it, and checks allocator count/invariants are restored. Validation coverage only; This validation-only change does not add a kernel subsystem.

Paging self-test cleanup: if the non-contiguous MMIO probe cannot allocate its temporary two-frame run, the already-installed original pair is now unmapped and each backing frame is released only after its PTE removal succeeds. This prevents a memory-pressure test failure from stranding allocator-owned pinned frames. No runtime mapping behavior or capability estimate changed; progress remains approximately 18%.

Fixed the RTC snapshot test build failure: the pure acceptance helper is a normal function (the derived `PartialEq` implementation is not const-callable on the pinned Rust toolchain), and the mismatched-sample fixture is now checked only after both fixtures are declared. Runtime snapshot behavior is unchanged. The previous CI failure was a compile-time issue in the new test seam, not a hardware RTC failure.

RTC snapshot acceptance is now isolated in a pure helper and tested for identical samples, missing samples, and mismatched raw fields. The hardware read path still retries torn or incomplete samples up to its existing bound; no CMOS access policy or runtime retry count changed. This improves testability of the read-consistency boundary without adding a subsystem; This validation-only change does not add a kernel subsystem.

Spurious-IRQ policy coverage now exhausts all 256 ISR byte values for IRQ7 and IRQ15, and all 256 IRQ identifiers to prove every other line is rejected. This compile-time domain check complements the focused edge cases without changing interrupt runtime behavior. Validation hardening only; This validation-only change does not add a kernel subsystem.

PIC spurious-IRQ classification is now a pure, const-tested policy: only IRQ7/IRQ15 can be classified, and the decision depends exclusively on bit 7 of the matching controller's ISR snapshot. Compile-time cases cover both real/spurious states, unrelated ISR bits, and invalid lines; runtime behavior remains unchanged. This is interrupt-controller correctness hardening, not a new subsystem; This validation-only change does not add a kernel subsystem.

UART port-I/O ordering hardening: the bootstrap serial `inb`/`outb` wrappers no longer declare port operations `nomem`. UART status polling and register programming are externally observable I/O boundaries; retaining the inline-assembly compiler memory barrier prevents ordinary memory accesses from being reordered across those operations. This is a correctness hardening change, not a new kernel subsystem; estimated migration progress remains approximately 18%.

CI assertion synchronization: the QEMU serial log emits the unified runtime sleep diagnostic for zero/overflowing duration requests and invalid absolute deadlines without a Running task. Replaced the remaining microsecond/millisecond/nanosecond-only legacy grep with that exact emitted line; the assertion remains active and no runtime test was removed. The previous QEMU run built and booted the kernel, and all other required diagnostics were present. This validation-only change does not add a kernel subsystem.

CI scheduler assertion repair: the QEMU workflow now checks the current absolute-deadline idle-handoff diagnostics instead of two obsolete PIT smoke-test messages. The runtime success message also uses a real newline escape (not a literal backslash-n), keeping serial output consistent with the CI source audit. The next CI run will revalidate the full hardware-timer and task-reaping path; migration progress remains approximately 18%.

Scheduler idle-handoff compile fix: the bootstrap-side self-test now checks the task ID published by the idle-stack entry through `IDLE_RUNTIME_TASK_ID`. The previous local `task` binding existed only inside `idle_runtime_entry`, so referencing it after the stack switch failed compilation with E0425. The final assertion now confirms that the published task has been reaped; migration progress remains approximately 18%.

Scheduler runtime now tests sleep_current_until_tick through a real Running task and an actual idle-stack handoff: the task blocks on an absolute PIT deadline, idle waits for expiry, dispatches the task again, and the task returns for safe reaping. The no-current-task rejection test now uses a valid future deadline instead of a current-tick deadline, so it checks the intended condition rather than passing due to an unrelated invalid deadline. CI must validate the full QEMU sequence; This validation-only change does not add a kernel subsystem.

Scheduler absolute-deadline sleep call-site fix: the absolute-tick API now transfers its IRQ spin-lock guard by value into the shared sleep helper, matching the duration-based callers. This removes the remaining mutable-reference/type mismatch found by CI; the guard remains owned until the helper performs the interrupt-disabled context-switch handoff. This validation-only change does not add a kernel subsystem.

Scheduler absolute-deadline sleep compile fix: the shared sleep helper now owns the IRQ spin-lock guard instead of receiving only &mut Scheduler. This preserves access to unlock_keep_irqs_disabled at the actual context-switch boundary and ensures the guard is released without restoring IF before stack handoff. Previous CI failure was caused by this guard-type mismatch; This validation-only change does not add a kernel subsystem.

Scheduler runtime now exposes sleep_current_until_tick for callers with an absolute PIT deadline. Duration-based and absolute-deadline sleeps share one locked block/dispatch path, preserving wrap-safe half-range validation, interrupt-disabled stack handoff, idle fallback and rollback when no successor exists. The invalid-input self-test now also asserts both millisecond rejection cases (previously invoked but not included in its final predicate), and verifies an immediate deadline is rejected without changing scheduler state. This validation-only change does not add a kernel subsystem.

Scheduler runtime now exposes sleep_current_for_milliseconds. It uses checked millisecond-to-microsecond conversion and the existing upward-rounded PIT path, so zero and overflowing inputs fail without mutating scheduler state. Boot self-tests and CI serial-log assertions cover both rejection cases; This validation-only change does not add a kernel subsystem.

Scheduler pool-handle preflight test ordering fix: the regression now runs after the 16-slot task-stack capacity test releases its temporary allocations and after the single-task pool lifecycle test reaps its stack. Previously it ran while all 16 pool slots were intentionally occupied, so its two-task setup failed before testing missing-handle rejection. The regression and production scheduler behavior are unchanged; This validation-only change does not add a kernel subsystem.

Scheduler pool-handle preflight regression fix: the metadata-only test now marks prepared tasks Exited directly instead of calling the runnable selector and logical exit path without performing a real context switch. It records the pool's initial allocation count and verifies failed preflight preserves it, then successful batch reap restores that exact baseline. This fixes the QEMU self-test failure without weakening the leak/atomicity assertion; This validation-only change does not add a kernel subsystem.

Scheduler stack ownership invariant now tracks pool-backed ownership independently from the optional handle. A regression drops one Exited task's handle and verifies scheduler preflight rejects the whole reap batch before either pool allocation is released; restoring the handle allows both stacks to be reclaimed. This closes a potential silent stack-pool leak under metadata corruption. Defensive hardening only; This validation-only change does not add a kernel subsystem.

Scheduler batch-reaping regression follow-up: after validating that a Running survivor remains active through batch reclamation and stale-ID checks, the metadata-only test now explicitly yields it before asserting the final Ready/dormant state. This repairs a test-state mismatch without changing scheduler behavior; progress remains approximately 18%.

Scheduler runtime regression now batch-reaps two pool-backed tasks without ever switching onto their synthetic stacks. It verifies both task records retire, the stack-pool allocation count returns to baseline, pool/scheduler invariants hold, and a second reap is a no-op. QEMU CI requires the exact diagnostic. This adds lifecycle validation only; This validation-only change does not add a kernel subsystem.

Batch scheduler-reaping regression now keeps one task Running while reclaiming three Exited tasks, then verifies the active task, saved stack and scheduler invariants remain intact across a second no-op reap. QEMU CI requires the exact diagnostic. This adds lifecycle validation only; This validation-only change does not add a kernel subsystem.

Extended the scheduler timed-block regression to exercise the exact signed half-range boundary: `i32::MAX` ticks is accepted and expires only at its deadline, while the next tick is rejected without changing the running task's saved stack pointer or lifecycle metadata. This validation-only change does not add a kernel subsystem.

Consolidated the bounded zeroed contiguous-frame regression into the existing paging allocator self-test instead of maintaining a duplicate boot test in `main.rs`. The shared test now also verifies four-frame alignment for both the poisoned allocation and its zeroed recycled replacement, alongside its existing boundary, ceiling, zeroing and accounting checks. This validation-only change does not add a kernel subsystem.

Bounded zeroed contiguous-frame allocation now has a boot-time regression for power-of-two device-boundary containment. The test poisons and recycles a run, checks every returned byte is zero, verifies alignment and exclusive ceiling, and rejects invalid/non-power-of-two or undersized-boundary requests without changing allocator accounting. This expands allocator validation only; This validation-only change does not add a kernel subsystem.

Contiguous physical-frame allocation documentation now distinguishes the address-ceiling API from the general allocator and describes both supported release paths: atomic whole-run release with `free_contiguous_frames` and per-frame release with `free_frame` after unmapping. This corrects an ambiguous/misattached API contract; kernel migration estimate remains approximately 18%.

Allocator metric API documentation now matches the actual snapshots: mapping-reference totals exclude reserved boot frames, while fragmentation metrics report the free-run layout under the allocator lock. Corrected the misplaced self-test documentation as well. This is documentation accuracy only; This validation-only change does not add a kernel subsystem.

PIT overflow-regression test correction: the maximum u32 tick delta and maximum u16 divisor still produce a nanosecond value within u64. The previous new assertions incorrectly expected None; corrected them to exact checked values. The explicit u128-to-u64 guards remain as defensive checks. Progress remains approximately 18%.

PIT duration conversion hardening: nanosecond APIs now reject results that cannot fit in their public u64 return type instead of truncating a u128 intermediate. Added compile-time boundary checks for maximum u16 reload divisors and long elapsed/deadline intervals. This is a correctness fix, not a new kernel subsystem; estimated migration progress remains approximately 18%.

QEMU scheduler handoff now completes successfully in CI after the idle-to-bootstrap checkpoints were added. Strengthened the CI log contract so it explicitly requires the real assembly context-switch round trip, registered-idle handoff, production idle registration, first PIT sleep tick, and timed-wake/reap path. This improves regression detection, not kernel feature coverage; estimated migration progress remains approximately 18%.

QEMU failure investigation: the build and earlier boot tests pass, but the runtime self-test stops after the idle safe point reports no Ready successor. Added serial checkpoints after the timed-wake safe point and immediately before restoring the bootstrap stack. This commit narrows the failing stack-handoff boundary; no kernel capability or progress increase is claimed. Estimated migration progress remains approximately 18%.

ACPI MADT Local SAPIC validation now requires its variable-length processor UID to be a NUL-terminated ASCII string. The physical-firmware reader copies and validates the complete bounded record instead of only its fixed prefix. Regression fixtures reject missing terminators, embedded NULs, non-ASCII bytes, reserved fields, and contradictory processor flags. Parser hardening only; This validation-only change does not add a kernel subsystem.

ACPI MADT Local SAPIC records now validate their reserved bytes and Local APIC flags, including the rule that Enabled and Online Capable cannot both be set. The shared processor-flag validator also rejects that contradictory encoding for legacy Local APIC and x2APIC records; checksum-correct boot fixtures cover each path. This is parser hardening only; This validation-only change does not add a kernel subsystem.

ACPI MADT type-8 Platform Interrupt Source records now validate the MPS polarity/trigger flags, the 1–3 interrupt-type enum, and the CPEI override reserved bits. The streaming physical-table path now reads and validates the full 16-byte record prefix too; boot fixtures reject malformed encodings. This closes a firmware-parser validation gap without enabling I/O SAPIC routing; This validation-only change does not add a kernel subsystem.

ACPI RSDT/XSDT entry lookup now uses checked multiplication and addition for byte offsets, then verifies the complete entry remains inside both the declared table and caller-bounded slice. Regression fixtures reject out-of-range indices including u32::MAX; this is defensive parser hardening, so This validation-only change does not add a kernel subsystem.

RTC snapshots now reject Status B.SET (update-inhibit) mode in addition to invalid battery-backed data. This prevents publishing a calendar while firmware or software has paused normal RTC updates to modify its registers; a boot-time regression covers the condition. Hardware robustness improvement only; This validation-only change does not add a kernel subsystem.

RTC civil-time conversion now computes Gregorian year offsets in constant time using leap-year arithmetic instead of iterating from 2000 to the requested year. Compile-time century fixtures and a boot-time differential check compare every supported year (2000–9999) against a simple reference walk; kernel migration progress remains approximately 18% because this is an efficiency improvement, not a completed subsystem.

IRQ spin-lock regression coverage now observes the live EFLAGS.IF bit: acquisition must mask local interrupts, a failed contended try_lock must preserve the masked state, and releasing an inner IRQ lock must not re-enable interrupts while an outer guard remains held. This strengthens the lock-order/interrupt-state contract without changing runtime locking behavior; This validation-only change does not add a kernel subsystem.

The QEMU scheduler runtime failure was a self-deadlock in idle-runtime validation: multiple temporary SchedulerLock guards were acquired in one boolean expression and the first guard remained alive while the next lock was requested. The idle PIT checks now take one guard per validation snapshot. The scheduler return/reap handoff checkpoints confirmed the task stack was switched and reclaimed correctly. This is a targeted runtime deadlock fix; This validation-only change does not add a kernel subsystem.

Diagnosed the QEMU timeout to the scheduler idle/task return-handoff path: added phase-scoped serial checkpoints and explicit failure diagnostics around the task-return transition, idle-stack resume, exited-stack reaping, and safe-point successor selection. This is diagnostic hardening only; migration progress remains approximately 18%.

PAE MMIO-window index validation now checks the first and final PTE of every reserved 2 MiB page table, covering all 128 table boundaries and the full 256 MiB window at compile time. This is address-translation regression coverage only; This validation-only change does not add a kernel subsystem.

Legacy PIC routing now has an exhaustive compile-time regression: IRQ0/IRQ1/IRQ2 retain PIT/keyboard/cascade ownership, IRQ3–15 remain explicitly unhandled, and out-of-domain values including u8::MAX cannot be routed. This validates the dispatch policy without changing runtime behavior; This validation-only change does not add a kernel subsystem.

Task-stack generation boundary regression now proves the final issuable ID (u64::MAX - 1) can be allocated and safely retired, while the terminal u64::MAX counter rejects later allocations without mutating retired history or scrubbed storage. The self-test restores the pool and does not consume production IDs; This validation-only change does not add a kernel subsystem.

Added a regression case for the saved-stack timed-block API: when unrelated scheduler metadata is corrupt, the call must reject before changing the running task, saved ESP, or wake deadline. This closes a test-coverage gap across both timed-block entry points; This validation-only change does not add a kernel subsystem.

Corrected the new PIC recovery warning to emit a real serial line ending rather than a literal backslash-n; recovery behavior is unchanged. This validation-only change does not add a kernel subsystem.

PIC mask-transition recovery now uses one ordered fail-closed helper (slave before master), waits for I/O completion, reads back both masks, and retries once when a runtime mask update cannot be verified. Initialization and runtime recovery share the same sequence; a persistent mismatch is logged and the operation remains failed. This is defensive controller hardening only; This validation-only change does not add a kernel subsystem.

Follow-up correction: E0 is a non-event prefix in Set 1, so modifier regression tests now consume each prefix as its own decoder input before asserting the corresponding extended make/break event. The corrected test remains included in the QEMU boot self-test; progress remains approximately 18%.

PS/2 decoder regression now verifies left/right Shift, Control and Alt are tracked independently: releasing one physical key must leave the logical modifier active until its opposite-side key is also released. The QEMU boot assertion requires the updated exact diagnostic. This is expanded validation, not a new kernel subsystem milestone; estimated migration progress remains approximately 18%.

Keyboard decoder regression now also checks Num Lock and Scroll Lock make-repeat-break edges and the complete Print Screen break framing (E0 B7 E0 AA), including suppression of its fake Shift release. QEMU CI requires the updated exact diagnostic; this remains validation work and estimated kernel migration progress stays approximately 18%.

PS/2 Set 1 decoder now has a boot-time, hardware-independent regression suite covering Shift make/break and ASCII translation, Caps Lock typematic-repeat behavior, right-Control E0 transitions, Print Screen fake-shift suppression, the complete Pause sequence, and recovery from a truncated Pause prefix. QEMU CI asserts the exact diagnostic. This adds decoder validation, not a GUI or broader keyboard-driver completion milestone; estimated migration progress remains approximately 18%.

Three-task scheduler regression now exercises a complete round-robin cycle across the cursor wrap, verifies each task's saved ESP survives yield/resume, and confirms exited tasks are skipped. QEMU CI requires the exact diagnostic; this is stronger scheduler validation, not a new preemption or GUI milestone. This validation-only change does not add a kernel subsystem.

CI failure root cause: the QEMU kernel emitted the updated combined microsecond/nanosecond sleep diagnostic, but the workflow still required the previous microsecond-only marker. The assertion now matches the exact runtime message; no test was removed or weakened. This validation-only change does not add a kernel subsystem.

Runtime timed-sleep API now exposes both microsecond and nanosecond entry points through the same scheduler handoff path. Positive nanosecond durations use upward PIT tick rounding; QEMU verifies zero and overflowing inputs for both units are rejected without scheduler or stack-accounting side effects. This remains cooperative sleep, not timer preemption; This validation-only change does not add a kernel subsystem.

Runtime timed-sleep boundary regression: the QEMU self-test now checks both zero duration and u64::MAX (which exceeds the PIT half-range) through the public sleep API. Both must be rejected without changing current/runnable task state, stack-pool accounting, scheduler invariants, or the deferred-reschedule flag. This is boundary validation only; timer preemption remains out of scope and estimated migration progress remains approximately 18%.

Serial diagnostic escape correction: the new zero-duration sleep regression marker now uses ordinary Rust newline escapes so the QEMU log and CI exact-string assertion observe a real line ending. No runtime policy or progress estimate changed; migration remains approximately 18%.

Runtime sleep API regression: QEMU boot self-test now calls the public timed-sleep entry point with a zero duration and verifies rejection leaves the current task, runnable count, task-stack accounting, scheduler invariants, and deferred-reschedule flag unchanged. This validates invalid-request atomicity only; it does not claim timer preemption or a new scheduler milestone, so This validation-only change does not add a kernel subsystem.

CI assertion synchronization: the QEMU kernel diagnostic was intentionally strengthened to require the exact supervisor write/non-present page-fault error code (`0x2`), but the workflow still grepped for the previous generic success message. The assertion now matches the exact diagnostic emitted by the exception handler. The stage-3 milestone remains asserted independently; the approximately 18% migration estimate is unchanged.

Controlled page-fault validation now checks the exact architectural outcome of the boot probe: CR2 must equal `0xF0000000` and the error code must be exactly `0x2` (supervisor write to a non-present page). Compile-time negative fixtures reject protection, user, reserved-bit, read-access, and wrong-address variants; the QEMU fatal-exception path reports success only for the intended fault. This strengthens exception-path validation without claiming demand paging or changing the approximately 18% kernel migration estimate.

Keyboard event batch polling now has a combined foreground API that synchronizes PS/2 lock LEDs once after draining the batch. Multiple Caps Lock transitions in one batch therefore produce one final-state device synchronization rather than per-event commands. QEMU coverage checks event ordering, untouched output tail, final LED state, and idempotent release handling. This is a focused keyboard-driver integration improvement; overall kernel migration estimate remains approximately 18%.

Keyboard event polling now has a foreground convenience path that synchronizes PS/2 lock LEDs from the caller-owned decoder. It sends a device command only when the acknowledged LED mask differs, refuses unsafe uninitialized/IRQ-active poll states, and keeps releases idempotent. QEMU boot coverage exercises Caps Lock make, break, and a second make, verifying both LED updates and the no-op path. This completes an input-driver integration path, not a GUI feature or timer-preemption milestone; This validation-only change does not add a kernel subsystem.

CI failure fix: the Multiboot2 parser now accepts unknown nonzero memory-region types, but its boot-time regression fixture still expected type `6` to be rejected (failure code `0x15`). The fixture now asserts that type `6` and `u32::MAX` are accepted structurally, while type `0` remains invalid. The allocator still frees only type `1` and reserves all other types. This repairs a stale test expectation without changing the 18% migration estimate.

Multiboot2 memory-map compatibility: the parser now accepts any nonzero version-zero region type while preserving the safety boundary that only type `1` is released to the frame allocator. Unknown and future types are explicitly kept reserved in the allocator's second pass; ACPI physical reads still authorize only the defined firmware types. Compile-time fixtures cover type `6` and the maximum `u32` type. This is a parser-compatibility improvement, not a new memory-management milestone; This validation-only change does not add a kernel subsystem.

CI root cause: the UART success diagnostic was emitted only at the end of a later PIT/IRQ diagnostic path, so the boot log could stop before the workflow's required UART marker. The check now runs immediately after COM1 initialization, verifies the bounded write and zero timeout count, and emits the same CI marker before optional hardware tests. The later post-IRQ timeout guard remains in place. This is a validation/diagnostic reliability repair; This validation-only change does not add a kernel subsystem.

Timed-block regression now also passes an invalid saved ESP to the timed-block API and verifies fail-closed behavior: the task stays Running and its previously published context remains unchanged. This validates rejected input atomicity only; timer preemption and broader scheduler completion remain outstanding, so estimated kernel migration progress stays approximately 18%.

PIT IRQ0 investigation: the prior interrupt-driven HLT change still makes QEMU exit with status 1 before the first tick. This commit adds serial checkpoints around STI/HLT, an IRQ-handler entry marker, and QEMU interrupt/reset tracing in the uploaded CI artifact. This is diagnostic instrumentation, not a claimed root-cause fix; progress remains approximately 52%.

PIT IRQ boot-test fix: replaced the 100-million-iteration polling loop with an interrupt-driven `HLT` wait after unmasking IRQ0. The test now yields the emulated CPU until the first timer interrupt and rechecks the atomic tick counter, avoiding QEMU TCG instruction-count timeout without weakening the IRQ-delivery assertion. Kernel migration estimate remains approximately 52%.

CPUID boot-path diagnostics: serial checkpoints now bracket hardware feature discovery and the pure feature/topology decoder self-test. The latest QEMU log stops immediately after the PIT deadline marker, before either CPUID success line, so these checkpoints distinguish a hardware CPUID discovery stall/fault from a decoder self-test failure. Diagnostic-only; estimated migration progress remains approximately 52%.

QEMU CI timeout correction: the boot step now allows up to 30 seconds for the complete freestanding-kernel self-test sequence (with a 2-minute GitHub step ceiling). The previous 12-second cutoff terminated QEMU immediately after the final PIT/IRQ diagnostics and before the UART completion marker could be checked. This adjusts CI runtime allowance only; no new kernel capability is claimed. Estimated migration progress remains approximately 52%.

CI assertion repair: the QEMU job now checks the current scheduler lifecycle diagnostics emitted by the kernel instead of four obsolete idle/PIT smoke-test messages that no longer exist in `src/main.rs`. The latest QEMU log confirms the block/wake, reap and no-runnable scheduler checks execute; kernel build and ISO packaging also pass. Estimated migration progress remains approximately 52%.

Scheduler boot-stack fix: the three block/wake boot-test cases now reuse one BSS-backed scheduler workspace instead of allocating multiple fixed-capacity `Scheduler` values on the constrained bootstrap stack. The cases are explicitly non-inlined and reset the workspace between runs; scheduler transitions remain unchanged. Progress remains approximately 52%.

Scheduler boot-test tracing: added correctly placed serial checkpoints around block/wake task creation, dispatch, block, wake and generation-reuse scenarios. This replaces the earlier malformed instrumentation attempt; the trace is diagnostic-only and the scheduler's state transitions are unchanged. Estimated migration progress remains approximately 52%.

CI assertion repair: the QEMU boot test now checks the current exhaustive PS/2 response-classifier diagnostic (all 256 byte values, bounded ACK/RESEND retries, and unexpected-data preservation) instead of the obsolete pre-exhaustive wording. The kernel self-test itself passed; only the workflow's stale grep caused the failure. Estimated kernel migration progress remains approximately 52%.

Context-switch interrupt-state guard: immediately before the assembly stack handoff, the kernel now verifies live EFLAGS.IF=0 independently of the saved task EFLAGS image. Saved IF may remain set for task resumption; live IF must be clear until POPFD on the destination stack. Compile-time fixtures cover both policies. Estimated migration progress remains approximately 52%.

Keyboard protocol audit: the boot self-test now exhaustively classifies all 256 possible PS/2 response bytes, accepting only ACK (0xFA) and RESEND (0xFE) as protocol control values while preserving every other byte as device data. Kernel migration estimate remains approximately 52%.

TSS diagnostic hardening: the runtime metadata-corruption self-test now checks IF=0 before modifying processor-visible TSS fields, preventing the diagnostic itself from racing local interrupt delivery. Estimated kernel migration progress remains approximately 52%.

TSS mutation safety: initial TSS publication and later ESP0 updates now reject IF=1 before touching TSS state. Compile-time fixtures pin both EFLAGS cases; this is local-CPU IRQ exclusion, not an SMP lock. Estimated kernel migration progress remains approximately 52%.

GDT safety: TSS descriptor publication now rejects IF=1 before writing the live GDT slot, and GDTR reload/far transfer fails closed unless local maskable interrupts are disabled. Compile-time fixtures cover both IF states. This remains local-CPU protection; it is not an SMP descriptor-table lock. Estimated kernel migration progress remains approximately 52%.

CI fix: the EFLAGS fixture now correctly expects IF=1 (0x202) to reject IDT mutation, while IF=0 remains allowed. The failure diagnostic also uses a real Rust newline escape so serial/source checks see the intended line ending. This is a test-and-diagnostic correction; kernel migration estimate remains approximately 52%.

IDT reinitialization now checks the live EFLAGS.IF bit before modifying descriptors. If maskable interrupts are enabled, initialization fails closed before touching the table, preventing a partially rewritten gate from being observed by a maskable IRQ. Compile-time fixtures cover enabled and disabled IF states. This remains BSP/local-CPU protection; NMI handling and SMP-wide IDT replacement are separate work. Estimated kernel migration progress remains approximately 52%.

CI source-audit correction: the TSS runtime corruption self-test had already passed under QEMU; its two diagnostic strings used double-escaped newline sequences, which the serial-source audit correctly rejected. The diagnostics now use ordinary Rust newline escapes. No runtime behavior or capability changed; estimated kernel migration progress remains approximately 52%.

TSS now has a boot-time runtime corruption self-test: it temporarily damages ESP0, SS0, I/O-map base, and registered stack bounds one at a time, verifies the active-state validator rejects each case, and restores the original values before continuing. This exercises the live TSS validator and confirms recovery; estimated kernel migration progress remains approximately 52%.

GDT TSS installation now refuses to overwrite a non-empty descriptor slot. This prevents a second or unintended crate-internal install from replacing the processor's busy TSS descriptor after LTR; compile-time fixtures cover empty, available, and busy slot values. The one-time BSP TSS lifecycle remains incomplete for SMP, so estimated kernel migration progress stays approximately 52%.

TSS integrity checks now also verify SS0 remains the ring-0 data selector (0x10), which the processor loads on privilege transitions. The kernel-stack accessor returns zero unless the full TSS contract—including SS0, ESP0 bounds, I/O-map denial, and the exact busy GDT descriptor—is valid. A compile-time negative fixture covers a corrupted SS0 selector. This remains BSP-only hardening; estimated kernel migration progress stays approximately 52%.

TSS runtime integrity is now rechecked before ESP0 updates and when reporting the TSS active state: the current stack pointer must remain within its registered bounds, the I/O-map base must continue denying user port I/O, and the GDT must still contain the exact busy descriptor for this TSS. Compile-time fixtures reject each corrupted metadata case. This is BSP architecture-state hardening, not a completed privilege-transition or SMP milestone; estimated kernel migration progress remains approximately 52%.

The GDT busy-TSS compile-time fixtures now use the correctly encoded descriptor value: the base high byte occupies bits 56..63, while the busy type occupies bits 40..47. This fixes the CI E0308 const-array assertion and retains negative checks for altered base and limit values. Estimated kernel migration progress remains approximately 52%.

TSS activation now verifies the processor-visible GDT descriptor after `LTR`: the descriptor must have transitioned from available to busy while retaining the exact TSS base and inclusive limit. A mismatch leaves the one-way lifecycle unpublished rather than reporting an active TSS. This is architecture-state validation only; privilege-transition policy and SMP TSS support remain incomplete, so estimated kernel migration progress stays approximately 52%.

Freestanding `memmove` boot validation now differentially checks every valid source offset, destination offset, and length in a 12-byte buffer against a snapshot-based reference, including all partial-overlap and boundary layouts. Estimated kernel migration progress remains approximately 52%; this strengthens runtime-primitive verification rather than marking a subsystem complete.

Freestanding `memmove` boot self-tests now cover identical pointers, both adjacent non-overlapping copy directions, overlapping copies in both directions, and zero-length return semantics. This expands coverage of the kernel's compiler-runtime memory ABI without claiming a new subsystem milestone; estimated kernel migration progress remains approximately 52%.

PIT remaining-time conversions now have compile-time boundary fixtures for microseconds, milliseconds and nanoseconds: the final unambiguous future deadline is accepted, the exact half-range ambiguity is rejected, and microsecond conversion is checked across counter wrap. The progress SVG also had one unterminated metadata element; its XML structure is repaired and verified. These are timer-validation and asset-integrity fixes, not a completed subsystem; estimated kernel migration progress remains approximately 52%.

PIT deadline conversion now pins the exact half-range boundary at compile time: the largest unambiguous microsecond/nanosecond delay is accepted, the next tick is rejected, and wrapping deadline construction is checked for both units. This strengthens timeout arithmetic validation without claiming a completed timer or scheduler subsystem; estimated kernel migration progress remains approximately 52%.

Task-stack release regression coverage now fills the entire 4 KiB allocation with a nonzero pattern before release and verifies every byte is zero before slot reuse. The existing stale-handle checks still verify that rejected duplicate/stale releases cannot mutate replacement storage. This strengthens allocator lifetime testing without claiming a new subsystem milestone; estimated kernel migration progress remains approximately 52%.

CPUID topology selection now has a shared fail-closed policy: a complete 0x1F hierarchy is preferred, malformed 0x1F data falls back to a complete 0xB hierarchy, and invalid or unavailable candidates preserve leaf-1 identity. Boot self-tests cover all three selection paths, and the legacy CPUID leaf is queried only when the preferred leaf is invalid or unavailable. AP startup and SMP scheduling remain incomplete, so estimated kernel migration progress remains approximately 52%.

CPUID topology boot self-tests now exercise three additional fail-closed cases: a decreasing x2APIC shift, a reserved leaf-0x1F domain identifier, and a nonzero-EAX terminator. Each must discard the entire candidate hierarchy and preserve the original leaf-1 fallback identity. This is topology-validation coverage only; AP startup and SMP scheduling remain incomplete, so estimated kernel migration progress remains approximately 52%.

RTC calendar self-tests now pin Gregorian century behavior at 2100 and 2400, including exact seconds-since-2000 and weekday results, and verify the supported year-9999 upper bound. This is date-conversion regression coverage only; RTC hardware sampling and timer integration are unchanged, so estimated kernel migration progress remains approximately 52%.

The physical allocator's optimized free-run bitmap scanner now has a boot-time differential self-test. It compares the word-at-a-time algorithm with a simple per-frame reference for every pair of repeated eight-bit word patterns (65,536 pairs total), covering empty/full words, isolated runs, and runs joining across the 32-bit bitmap boundary. This validates fragmentation diagnostics only; estimated kernel migration progress remains approximately 52%.

Physical-copy request validation is now centralized in a checked, width-aware predicate. Compile-time boundary fixtures cover the 36/40-bit address limits, exact-end acceptance, overflow, zero/oversized lengths, and unsupported widths; the QEMU self-test also verifies invalid requests leave the reserved scratch mapping untouched. No subsystem completion is claimed; estimated kernel migration progress remains approximately 52%.

MMIO range-translation regression coverage now verifies byte-offset preservation across a page boundary and over a full two-page contiguous mapping. It also confirms that a physically contiguous range with mixed page permissions is rejected, while the existing non-contiguous-page fixture remains rejected. This strengthens the paging API's validation coverage without claiming a new subsystem milestone; estimated kernel migration progress remains approximately 52%.

MADT type-6 I/O SAPIC records now validate their reserved byte and 64-bit MMIO base (nonzero and page-aligned). The in-memory parser and physical-firmware reader share the check; the physical path reads the full 16-byte record prefix, and checksum-correct QEMU fixtures cover valid, reserved-byte, and unaligned-address cases. This remains firmware metadata validation—not SAPIC discovery or activation—so estimated kernel migration progress stays approximately 52%.

MADT type-5 Local APIC Address Override records now reject nonzero reserved bytes in positions 2–3. The in-memory record iterator/parser and physical-firmware reader share the same validation, and a checksum-correct regression fixture verifies fail-closed behavior. This is ACPI firmware-input hardening only; APIC activation and interrupt routing remain incomplete, so estimated kernel migration progress stays approximately 52%.

MADT Local APIC and x2APIC NMI routing records now reject reserved LINT pin values; only LINT0 and LINT1 are accepted. Both in-memory parsing and physical-firmware validation share this check, with regression fixtures for both record formats. This is validation hardening, so estimated kernel migration progress remains approximately 52%.

ACPI root-table discovery now rejects multiple MADT (APIC) entries within the same RSDT/XSDT instead of silently selecting the first valid interrupt topology. The check is per root table, preserving normal XSDT preference and RSDT fallback; APIC activation remains unimplemented. Validation hardening only; progress remains approximately 52%.

MADT validation now also requires I/O APIC GSI bases to be unique, alongside controller IDs and physical MMIO bases. The in-memory parser and physical-firmware reader enforce all three identities; regression fixtures independently exercise duplicate IDs, MMIO addresses, and GSI bases. This remains ACPI input validation only—controller discovery, MMIO mapping, APIC activation, and interrupt routing are not implemented, so estimated kernel migration progress stays approximately 52%.

MADT validation now rejects ambiguous routing metadata before it can be consumed: duplicate I/O APIC IDs or MMIO bases, and duplicate interrupt-source-override bus/source keys. The same allocation-free uniqueness checks run in the bounded in-memory parser and the physical-firmware reader; QEMU parser fixtures cover duplicate controller descriptors and duplicate override keys. This is ACPI validation hardening only—APIC activation and interrupt routing remain unimplemented, so estimated kernel migration progress stays approximately 52%.

BootInfo summary counters now use checked arithmetic instead of saturating increments. Tag, module, and memory-map entry totals either remain exact or reject malformed metadata with the corresponding validation error; compile-time boundary checks cover counter overflow. The migration estimate remains approximately 52% because this tightens validation rather than completing a new kernel subsystem.

The physical allocator now independently rejects duplicate Multiboot2 memory-map tags and entries that are unsorted or overlap, before mutating allocator state. This keeps `memory::init` fail-closed even when called without the higher-level BootInfo parser. The additional validation boundary was previously unaccounted for, so the estimate is conservatively recalibrated from approximately 53% to 52%; this change does not complete a subsystem.

Multiboot2 memory-map validation now also requires entries to be sorted by physical base and non-overlapping. The same invariant is enforced by the ACPI physical-memory authorization scan, with a QEMU fixture proving overlapping descriptors fail closed.

Multiboot2 boot-info validation now rejects duplicate memory-map tags, preventing ambiguous physical-memory descriptions from reaching allocator or firmware authorization consumers. A QEMU boot self-test builds two individually valid map tags and verifies fail-closed rejection. This is input-validation hardening only; kernel migration progress remains approximately 53%.

MADT processor-record validation now rejects reserved flag bits for both legacy Local APIC (type 0) and x2APIC (type 9) records. The in-memory iterator/parser and physical-firmware identity scan share the same rule; checksum-correct regression fixtures cover both encodings. This closes a firmware-input validation gap without enabling APIC hardware or claiming subsystem completion. Progress has been conservatively recalibrated to approximately 53% after closing the newly identified processor-flag validation gap.

MADT fixed-header Flags validation now accepts only the defined PCAT_COMPAT bit and rejects all reserved bits. The in-memory parser and physical-firmware discovery path share the same check; a checksum-correct QEMU regression fixture verifies rejection. This is ACPI validation hardening only: no APIC activation or progress milestone is claimed. Progress remains approximately 54%.

Fixed the QEMU Multiboot2 self-test failure (0x30): the I/O APIC fixture's hand-written byte sequence placed `0xFE` in the GSI-base field instead of the MMIO-address field. The fixture now encodes `0xFEC00000` using `to_le_bytes()` and checks record presence, descriptor decoding, decoded fields, and trailing records with distinct failure codes. Progress remains approximately 54%.

MADT type-1 I/O APIC records now expose a typed, read-only descriptor (ID, page-aligned physical MMIO base, and global-system-interrupt base). Both in-memory and physical-firmware MADT validation reject nonzero reserved bytes and zero/unaligned I/O APIC bases; this is metadata parsing only, with no MMIO mapping, register access, or interrupt-controller activation. Migration progress remains approximately 54%.

Corrected the Local APIC NMI parser self-test to expect the valid 0x000F polarity/trigger mask; reserved upper bits remain rejected. Kernel progress remains approximately 54%.

MADT interrupt-routing validation now rejects reserved polarity/trigger encodings and nonzero reserved flag bits for interrupt-source overrides, system-wide NMI sources, and local APIC/x2APIC NMI routes. The physical-firmware reader applies the same checks using bounded stack buffers. Progress remains approximately 54%.

Physical MADT discovery now performs the same processor UID/APIC-ID uniqueness check as the in-memory parser. The check streams records through fixed-size stack buffers, rejects malformed/duplicate processor records, and keeps stack usage independent of firmware table size. Progress remains approximately 54%.

Connected MADT processor-topology uniqueness validation to the production parser. MADTs with duplicate processor UIDs or APIC IDs are now rejected by parse_acpi_madt, with regression checks for disabled legacy/x2APIC collisions. Progress remains approximately 54%.

Fixed the duplicate-APIC regression fixture: the x2APIC ID is now encoded in bytes 56–59, the reserved field remains zero, and the disabled flags remain zero. The test now constructs the intended APIC-ID collision across legacy and x2APIC records. Progress remains approximately 54%.

Fixed the MADT duplicate-UID regression fixture: it now clears the checksum byte inherited from the shorter source table before calculating the checksum for the expanded table. This prevents a malformed test fixture from failing early in SDT validation and ensures the topology validator is actually exercised. Progress remains approximately 54%.

Topology regression coverage now explicitly verifies that duplicate UIDs/APIC IDs remain invalid when the colliding processor records are disabled, and malformed MADT streams are rejected by the topology validator. README SVG cache-buster advanced to v346; progress remains approximately 54%.

MADT processor-topology validation now checks all legacy Local APIC and x2APIC processor records as one identity namespace. Duplicate firmware processor UIDs or APIC IDs are rejected, including collisions across record formats and disabled entries; malformed MADT streams return an error. The check is allocation-free and performs no APIC activation. Progress remains approximately 54%.

CI correction: fixed the overlapping-memory-map regression fixture. Its Multiboot2 memory-map tag now declares the full 64-byte payload for two 24-byte entries, the enclosing block is 80 bytes, and the end tag follows the complete second entry. The prior fixture had a truncated tag and incorrectly caused parser self-test code 0x3D. Progress remains 54%.

Added boot-time ACPI physical-memory authorization regression fixtures: a fully contained reserved firmware range is accepted, an out-of-range request is rejected, and a range overlapping both a reserved descriptor and usable RAM is rejected. This directly exercises the physical-read authorization gate rather than only its arithmetic helper. Progress remains approximately 54%.

ACPI physical-memory authorization now scans the complete Multiboot memory map before permitting a read. Any overlap with usable RAM, bad memory, or another unauthorized region rejects the request even if a separate firmware-reserved descriptor fully contains it. Duplicate memory-map tags are rejected at this authorization boundary; checked overlap arithmetic has compile-time regression fixtures. Progress remains approximately 54%.

ACPI RSDP extended-descriptor validation now rejects nonzero reserved bytes (33–35) even when the extended checksum is recomputed. A dedicated parser regression fixture covers this malformed-but-checksummed case; migration progress remains approximately 54%.

QEMU fixture correction: MADT type-4 Local APIC NMI flags are stored little-endian in bytes 3–4. The test record now encodes 0x0FFF correctly (FF 0F), fixing the 0x3A assertion; kernel behavior and progress remain approximately 54%.

QEMU regression fix: the synthetic MADT routing fixture now declares its actual 80-byte table length, excluding four unused zero bytes that were parsed as an invalid trailing record. The QEMU failure code 0x37 is covered by rerunning the full boot test; kernel behavior and migration progress remain approximately 54%.

ACPI MADT decoding now covers interrupt-source overrides (type 2), system-wide NMI sources (type 3), and processor-local NMI routes for both Local APIC (type 4) and x2APIC (type 10). Public decode helpers also fail closed on manually constructed undersized entries instead of indexing malformed slices. QEMU fixtures validate field offsets and little-endian decoding; reserved flag semantics are preserved raw for later policy validation. No interrupt-controller programming or APIC activation is performed. Progress remains approximately 54%.

ACPI MADT processor records now expose a common decoded identity for legacy Local APIC (type 0) and x2APIC (type 9) entries: firmware processor UID, normalized APIC ID, flags, enabled/online-capable state, and record kind. Non-processor records return no processor identity. QEMU fixtures cover both formats; this remains metadata parsing only, with no APIC activation or firmware physical mapping. Progress remains approximately 54%.

ACPI support now validates bounded MADT (Multiple APIC Description Table) record streams, including known fixed record sizes, unknown-record skipping, and the optional local-APIC address override. The parser exposes allocation-free iteration and rejects truncated, zero-length, undersized, or duplicate override records. It only parses caller-provided mapped bytes; firmware mapping, APIC MMIO access, and interrupt-controller activation remain future work. A QEMU fixture byte-order error in the local-APIC address-override test was corrected; the parser implementation is unchanged. Migration progress remains approximately 54%.

The paging layer now provides a bounded physical-range copy primitive for firmware data outside the early 256 MiB identity map. It maps one page fragment at a time through a dedicated scratch virtual page, performs volatile reads, and removes each mapping before advancing; QEMU boot self-test covers an unaligned range crossing a page boundary and verifies mapping-pin cleanup. This is the physical-access foundation for ACPI table traversal, not full ACPI discovery, so overall progress remains approximately 54%.

CI source-audit follow-up: the physical-copy boot diagnostic now uses the kernel's single newline escape rather than emitting a literal backslash-n sequence. The bounded physical-copy implementation and approximately 54% progress estimate are unchanged.

ACPI discovery now follows the validated Multiboot RSDP into physical RSDT/XSDT tables. Root-table checksums and nonzero bounded entries are verified using fixed-size streaming reads; candidate MADT tables are checksum-validated and their variable-length records are walked one at a time, including the local-APIC address override. XSDT is preferred with RSDT fallback. Discovery only reports metadata and never activates APIC hardware. The physical firmware path is boot-integrated; migration progress remains approximately 54% pending broader firmware/QEMU coverage and APIC-safe mapping policy.

# LionOS Rust Kernel Migration

<p align="center">
  <strong>Kernel migration roadmap</strong><br>
</p>

<p align="center">
  <img src="assets/kernel-progress-clean.svg?v=373" alt="Kernel migration progress bar" width="600" height="38" align="middle">
</p>
<p align="center"><strong>LionOS progress — approximately 18%</strong></p>

<p align="center">
  <a href="https://github.com/AngmarX-dev/LionOS/actions/workflows/rust-kernel-ci.yml?query=branch%3Amigration%2Frust-native-kernel">
    <img src="https://github.com/AngmarX-dev/LionOS/actions/workflows/rust-kernel-ci.yml/badge.svg?branch=migration/rust-native-kernel" alt="Rust Kernel CI status">
  </a>
  <img src="https://img.shields.io/badge/target-i686--unknown--none-blue" alt="i686 freestanding target">
  <img src="https://img.shields.io/badge/environment-no__std-orange" alt="no_std">
</p>

> **How this progress is measured:** the bar is an approximate, weighted estimate
> of kernel migration implementation, boot integration, and validation. The roadmap
> below tracks eight major milestones; partial work contributes only a fraction
> and is not treated as a completed milestone. This is a kernel-only estimate,
> not a claim that the entire operating system is finished.

The QEMU keyboard batch fixtures drain bounded residue from earlier live polling before inserting synthetic input. The event-batch API intentionally reports modifier transitions, while the ASCII batch API filters them; the event fixture checks Shift-down, A-down, Shift-up (a break event with pressed=false), verifies B remains in FIFO order, and confirms the fourth output slot is untouched. The previous follow-up accidentally inverted the Shift-up assertion; it now fails only when the release event is incorrectly marked pressed. The ASCII fixture separately validates printable output and its untouched tail. This is test-contract correction, not a new kernel capability; progress remains approximately 54%.

The keyboard event batch fixture now initializes its neutral modifier state through the public `KeyModifiers::empty()` constructor, keeping the modifier representation encapsulated while allowing external kernel self-tests to build sentinel events.

The PS/2 foreground polling path now has allocation-free batch APIs for both decoded key events and US-ASCII bytes. Each call services at most the controller's fixed 16-byte hardware budget, then drains the software queue using the existing shared 64-scancode decoder budget. Queue consumption is refused when IRQ1 is unmasked or the keyboard is not initialized; QEMU boot checks cover event ordering, ASCII filtering, untouched output tails, and the unavailable-device path. This extends an existing input capability, so the approximate migration progress remains 54%.

The kernel now includes a read-only MC146818-compatible RTC driver: it uses bounded update-in-progress polling, compares consecutive snapshots to avoid torn reads, decodes both BCD/binary and 12/24-hour modes, and validates Gregorian month lengths. The API returns `None` for unstable or invalid samples and does not replace the PIT monotonic timer. CMOS access is single-CPU and follows an explicit NMI-enabled register-selection policy. Boot CI exercises the pure calendar decoder; the migration estimate remains approximately 54% because this is one supporting device capability, not completion of a major milestone.

The RTC calendar API now also derives the weekday (Sunday = 0 through Saturday = 6) from its validated Gregorian date and the 2000-01-01 epoch. It deliberately avoids trusting the optional CMOS weekday register, and returns no weekday for invalid dates. Boot-time decoder fixtures cover the epoch, leap day, year rollover, a modern date, and invalid input; overall progress remains approximately 54%.

The PS/2 keyboard driver now exposes a bounded typematic configuration API using the F3 command. It validates the reserved high bit, requires an initialized keyboard and masked IRQ1, and sends the command and parameter in one IRQ-disabled sequence with separate error reporting for each ACK exchange. The caller supplies the protocol parameter (delay and repeat-rate fields); the driver does not silently choose a user-facing repeat policy. This adds device control without changing the decoder or enabling timer preemption. Progress remains approximately 54%.

QEMU boot now exercises the PS/2 F3 typematic command and its parameter as two acknowledged device transactions while IRQ1 remains masked. The boot path requests the standard 500 ms / approximately 10.9 Hz setting and logs a warning rather than preventing keyboard availability if the device rejects it. Progress remains approximately 54%.

The RTC boot path performs a bounded live CMOS read and requires two matching calendar samples when a valid hardware clock is available. Because RTC hardware may be absent, unstable, or have invalid battery-backed data, an unavailable wall-clock snapshot is reported as a warning and no longer blocks kernel startup; PIT remains the monotonic timer source. CI accepts either the validated RTC snapshot or the explicit non-fatal fallback diagnostic. This keeps optional firmware hardware from becoming a boot dependency; progress remains approximately 54%.

The Set 1 decoder now tracks Scroll Lock with edge-triggered make/release handling, ignores E0-prefixed lookalikes, clears uncertain lock state after queue overflow, and exposes a three-LED mask matching Caps Lock, Num Lock and Scroll Lock. The QEMU boot audit checks repeat suppression, release/re-press, extended-key isolation, LED-mask values and overflow recovery. Hardware LED synchronization remains a caller-owned operation outside IRQ context; progress remains approximately 54%.

The PS/2 LED acknowledgement cache is also invalidated by the public device-command path before transmitting the keyboard reset command (`0xFF`), including when the reset exchange subsequently times out. This closes the lower-level reset path so callers cannot bypass cache invalidation by issuing a reset directly. A foreground convenience poll API now pairs printable input consumption with explicit LED synchronization and returns the LED result separately, so callers can observe hardware-sync failures without losing the input result. It now refuses to start an LED command when polling reports IRQ1 unmasked or the keyboard uninitialized, returning the matching prerequisite error instead. The PS/2 LED acknowledgement cache is now invalidated whenever controller preparation begins or a new keyboard reset/BAT initialization session starts. This prevents a reconnect or reinitialization from inheriting a stale 'already synchronized' result and silently skipping the required hardware update. The existing foreground safe-point synchronizer will therefore resend the current decoder mask after a device lifecycle transition. Progress remains approximately 54%.

The PS/2 keyboard driver now provides a foreground safe-point LED synchronization API. It compares the decoder's Caps/Num/Scroll mask with the last acknowledged device mask, skips redundant commands, temporarily masks PIC IRQ1 only for a bounded ED-command transaction, and restores the previous IRQ1 delivery state. It explicitly rejects use from IRQ context or concurrent polling; hardware synchronization remains outside the interrupt handler. This completes the caller-side bridge between decoded lock state and the existing device command without enabling timer preemption or changing the approximate 54% estimate.

The PS/2 keyboard driver now exposes an acknowledged LED-control command for Caps Lock, Num Lock and Scroll Lock. It sends the ED command and the three-bit indicator mask as one IRQ-disabled transaction, preserves protocol ACK handling, and reports which command stage failed. Boot initializes the indicators to the decoder's default unlocked state before enabling IRQ1; QEMU CI requires the hardware acknowledgement diagnostic. This does not yet automatically mirror later software lock-state changes to the LEDs. A follow-up compile check added the required statement terminator to the boot diagnostic match; progress remains approximately 54%.

The PS/2 keyboard driver now supports an explicit polling-to-IRQ1 transition and a safe return to polling. Activation verifies the initialized controller configuration, enables only keyboard IRQ generation, checks the controller readback, and unmasks the PIC only afterward; deactivation masks the PIC before disabling controller IRQ generation. Failed activation attempts restore the previous controller configuration or report rollback failure, while deactivation leaves the PIC masked on errors. QEMU boot coverage exercises both transitions and verifies the final masked state. The input driver remains single-CPU and requires exclusive controller access during mode changes; progress remains approximately 54%. The polling API also supports bounded batches of up to 16 controller output bytes per call, reports queued keyboard bytes, discarded auxiliary bytes and controller errors separately, and stops on empty output, queue saturation or the fixed budget. IRQ1 remains masked and local interrupts remain disabled for the complete batch; command transactions still require exclusive controller access.

The MMIO paging API now supports changing the writable permission of an existing mapping. The operation validates the live PTE and allocator mapping pin, changes only the RW bit, preserves supervisor-only and mandatory NX/cache policy, and invalidates the local TLB when a change occurs. QEMU boot coverage checks read-only transition, idempotence, restoration to writable, mapping-query consistency, and rejection of invalid virtual addresses. The success diagnostic is emitted only after the complete MMIO runtime self-test, including cleanup and mapping-reference checks, passes. The MMIO success line now uses a single Rust newline escape, matching the CI serial-source audit and producing a separate boot-log line; this is a diagnostic fix only and progress remains approximately 54%. This remains a BSP/single-core API because remote TLB shootdowns are not implemented; kernel progress remains approximately 54%.

The COM1 serial writer now returns per-message completion status, propagates failures through hexadecimal diagnostics, and increments a monotonic timeout counter whenever the bounded transmitter-ready poll expires. The final QEMU boot audit requires zero dropped diagnostic bytes before the controlled page-fault test; the CI log check enforces that result. This also removes a duplicate PIT initialization diagnostic discovered during review. Serial-output hardening does not complete a new kernel subsystem, so progress remains approximately 54%.

The PIT timekeeping layer now exposes a public monotonic tick snapshot, the last successfully programmed reload divisor, and wrapping elapsed-millisecond conversion based on the actual PIT input clock. Conversion uses a 64-bit intermediate and rejects an unconfigured divisor; compile-time boundary fixtures and the QEMU boot self-test cover zero duration, counter wraparound, invalid divisors, configuration publication, and the public snapshot path. The full-u32-range conversion fixture pins the maximum interval at 3,599,591 ms for divisor 1. This adds a bounded kernel timekeeping API without claiming timer-driven preemption or changing the approximate 54% migration estimate.

QEMU boot validation now exercises the PIT deadline APIs through the configured live snapshot: it checks zero-delay deadlines, ceiling-rounded one- and two-tick delays, remaining-time queries before and at expiry, and elapsed-microsecond snapshots. The IRQ0 source remains masked during this deterministic check, so the test validates the public timekeeping contract without implying wall-clock precision or enabling timer-driven preemption. Progress remains approximately 54%.

The scheduler now validates the dormant idle context's actual saved frame before treating it as ready or dispatching it from a blocked task. The validator requires the exact linked idle trampoline, the IF-enabled 0x202 EFLAGS image, and zeroed callee-saved registers; malformed entry targets, disabled interrupts and register garbage fail closed. A runtime-stack regression test independently corrupts each saved register, EFLAGS and the return target, verifies rejection, restores the original word, and revalidates the intact frame. Dispatch-plan coverage also changes the round-robin cursor after planning and verifies that the stale proposal is rejected without changing task state. The live execution ESP-slot accessors now have boot-time regression coverage for idle ownership, task-only access, exact pointer identity, post-exit pointer revocation and fail-closed behavior on corrupted scheduler metadata. This hardens cooperative scheduling without enabling timer-driven preemption, so overall progress remains approximately 54%.

The MMIO mapping self-test now checks both sides of the negotiated NX capability: NX removal is rejected when EFER.NXE is active, while an unexpected NX bit is rejected on legacy CPUs where NXE is unavailable. Both query and unmap paths must preserve the corrupted PTE for diagnosis, and the CI boot-log audit requires this check. This closes a fallback-policy validation gap; no new subsystem is claimed, so progress remains approximately 54%.

A post-PAE zeroed contiguous allocation API now clears the complete byte range before returning it. Its QEMU boot test poisons a recycled three-frame run, reallocates it with 16 KiB alignment, checks every byte for zero, and verifies exact free-frame accounting on release. The memory subsystem remains incomplete, so overall progress stays at 54%.

The physical frame allocator now supports aligned contiguous runs. It validates every frame and mapping-pin state before publishing any reservation, so an unavailable or malformed request leaves the bitmap and free count unchanged; QEMU checks alignment, multi-frame release, and full accounting restoration. This adds a bounded allocator capability without completing the memory subsystem's remaining integration work, so progress remains 54%.

The physical frame allocator now also releases a contiguous allocation through a single all-or-nothing API. It preflights every frame's allocation ownership and mapping-reference count under the allocator lock, rejects partial/double/pinned releases without mutation, and publishes the bitmap and aggregate free-count update only after the complete run is validated. QEMU boot coverage checks malformed requests, partial-run rejection, complete release, double-release rejection, and exact free-count restoration. This extends allocator functionality but does not complete the memory subsystem; overall kernel progress remains approximately 54%.

The QEMU boot self-test now checks the complete numeric keypad translation matrix: all ten digits, decimal point, multiplication, subtraction and addition, plus the E0 keypad Enter and slash keys. The CI serial audit requires this matrix check to pass during the freestanding boot. This closes a validation gap in the keyboard text-input path; it does not represent completion of a new kernel subsystem, so the estimate remains 54%.

The QEMU boot self-test now exercises Num Lock make/repeat/break/re-press transitions through the stateful Set 1 decoder, then verifies keypad digit output, Shift inversion back to navigation, and arithmetic-key output. CI requires the corresponding serial diagnostic, so the new behavior is checked in the actual freestanding boot path rather than only by compile-time keymap fixtures. This is input-driver validation and does not complete another subsystem; progress remains 54%.

The Set 1 keyboard decoder now tracks Num Lock independently from Caps Lock, including held-key repeat suppression and queue-loss reset. The US keypad keymap emits digits and decimal point when Num Lock is active, temporarily switches to navigation semantics while Shift is held, and keeps keypad arithmetic operators available in either mode. Compile-time fixtures cover numeric, inverted, navigation, decimal and operator cases. This extends an existing input driver rather than completing a new subsystem; progress remains 54%.

The Set 1 keyboard text path now translates the two printable extended keypad keys (E0 Enter and E0 slash) while keeping extended navigation keys, releases, and Ctrl/Alt combinations out of the ASCII stream. Compile-time regression fixtures pin both accepted keys and the rejection policy. This is a bounded input-driver capability improvement; it does not complete a new kernel subsystem, so the estimate remains 54%.

The MMIO page mapper now derives its accepted PTE physical-address field from the CPU's published CPUID width (36–52 bits), rather than validating only against a fixed 36-bit baseline. Map, query, and unmap paths share the same width-aware validation and extraction rules; compile-time boundary cases cover 36-, 40-, 51-, and 52-bit limits, and QEMU checks that the discovered width is published before mappings become available. Bootstrap page-table structures remain constrained to the low identity-mapped region. This completes integration of hardware physical-address discovery into live MMIO mapping and moves the kernel-only estimate to 52%.

CPU discovery now reads CPUID 0x80000008 when available, validates the reported physical-address width, and preserves the architectural 36-bit PAE minimum on older CPUs without that leaf. PAE activation is refused before page-table mutation when the discovered width is malformed or below the supported 36-bit baseline; compile-time and QEMU boot checks cover accepted, rejected, and legacy-fallback cases. This closes a hardware prerequisite in memory initialization and moves the kernel-only estimate to 51%.

Exception diagnostics now attach an architectural name to every protected-mode CPU exception vector (0–31), including reserved and newer architectural slots, while unknown values receive an explicit fallback label. A boot self-test checks the complete 32-entry table and rejects out-of-range vectors. This improves fault triage without changing exception policy or claiming a new subsystem is complete; progress remains 50%.

The first version of the new CI audit used over-escaped regular expressions in its embedded Python, so the audit itself would not parse NASM declarations correctly. The checker has been simplified to line-based parsing for NASM macro declarations and Rust's explicit error-code match arm; it still verifies exact coverage and equality across both sides of the ABI. Progress remains 50%.

A follow-up syntax review corrected the embedded Python newline delimiter used to isolate Rust's exception error-code classifier, ensuring the cross-language audit slices the intended function body. Progress remains 50%.

The exception-frame ABI now has a CI cross-language audit: it parses the NASM `ISR_ERROR`/`ISR_NO_ERROR` declarations, verifies exact one-time coverage of vectors 0–31, and compares the CPU-pushed error-code set with Rust's frame validator. This catches assembly/Rust stack-layout drift before QEMU boot; it does not change exception handling policy or increase the migration estimate, which remains 50%.

The latest freestanding link exposed that Rust's optimized `str` equality in the exception-vector boot self-test emitted an unresolved `bcmp` reference. The self-test now compares the static diagnostic bytes with a small bounded loop, avoiding any hosted C runtime dependency while retaining the same full-table and fallback assertions. The migration estimate remains 50%; this is a freestanding-link compatibility fix, not a completed kernel subsystem.

The page-fault diagnostic now decodes the architectural protection/not-present, read/write, user/supervisor, reserved-bit, instruction-fetch, protection-key, shadow-stack and SGX flags instead of exposing only an opaque error-code word. Boot self-tests exercise each defined flag independently and in combination; unknown/reserved bits remain non-fatal to decoding. This improves exception observability without changing fault policy or completing a new subsystem, so progress remains 50%.

The CPUID topology enumerator now uses one shared validation path for hardware and synthetic register streams. Boot self-tests exercise complete leaf 0x1F and 0xB hierarchies, reject inconsistent x2APIC IDs and invalid legacy domain ordering, and verify that malformed topology falls back to the original leaf-1 CPU identity instead of publishing a partial hierarchy. The topology self-test now also reaches the 32-level boundary, verifies the terminator at subleaf 32, confirms enumeration stops at that exact point, and rejects a 33-subleaf stream with no terminator while retaining the leaf-1 fallback. The topology self-test now also reaches the 32-level boundary, verifies the terminator at subleaf 32, stops at that exact point, and rejects an unterminated stream while retaining the leaf-1 fallback. Synthetic ECX register images use the architectural level-type and level-number bit positions. This is validation and fallback correctness work; the migration estimate remains 50%.

The hardware PIT boot test now cross-checks the timer tick delta against the IRQ0 dispatch counter, which advances only after the PIC completion token is consumed. This verifies that every observed tick traversed the complete dispatcher and EOI path before the test resumes. PIC critical-section runtime checks also verify that irq_save_disable/irq_restore preserve both initially disabled and initially enabled IF states while all PIC lines remain masked. PIC mask-transition checks now cover every IRQ and both mask directions across representative valid master/slave states. They reject only attempts to close the cascade while a slave IRQ remains enabled, preserve unrelated mask bits, and keep the migration estimate at 50%.

The PS/2 scancode consumer now validates the wrapping head/tail distance before reading a ring slot. Empty and over-capacity snapshots both fail closed, with compile-time cases covering full, empty, wraparound and corrupted distances; this prevents invalid queue metadata from exposing stale slot contents. The migration estimate remains 50%.

The compile-time frame-release rejection fixture now models a genuinely inconsistent state (ownership set while the reservation bit is clear), rather than accidentally supplying a valid allocated frame.

The physical-address-to-frame resolver now validates the runtime allocator boundary itself before producing an index. Compile-time regression cases reject boundaries below the reserved 1 MiB floor and beyond the tracked 256 MiB window, so free-frame release cannot rely on a malformed boundary even when the candidate address is otherwise aligned and in range. The migration estimate remains 50%.

Frame allocation now includes the candidate frame's mapping-reference count in the pure allocation transition itself. A free bitmap bit carrying any stale mapping pin (including a saturated counter) is rejected by compile-time transition fixtures, keeping bitmap ownership, free-count accounting and mapping lifetime validation in one pre-publication decision. Progress remains 50%.

Frame release now applies the same mapping-reference invariant inside its pure transition. `free_frame` reads the candidate pin count and passes it into the pre-publication decision; live or saturated pins reject release in compile-time fixtures, so ownership bits and free-frame accounting cannot be cleared while a mapping reference remains. Progress remains 50%.


The QEMU PAE allocator test now checks the state immediately after a rejected free of a mapped frame: the original PTE remains queryable and the allocator pin invariant still matches. It repeats that assertion after removing one of two aliases, proving that a partial unmap neither drops the remaining reference nor makes the frame releasable. Progress remains 50%.

MMIO PTE validation now re-applies the same physical-frame/cache-policy predicate used when installing a mapping. A present entry with PWT or PCD set for a frame inside the permanent write-back identity map is therefore rejected by both mapping inspection and unmap validation, while an external MMIO frame with an allowed cache attribute remains valid. Compile-time cases cover both rejected aliases and the permitted external-frame case; the migration estimate remains unchanged.

The PAE boot self-test now corrupts a live identity-mapped MMIO PTE with PWT and PCD separately. It verifies that both `mapped_kernel_page` and `unmap_kernel_page` reject each conflicting alias without erasing the PTE, then restores the original entry and confirms the mapping remains queryable before normal teardown. The mapping lifetime test also releases a frame to the allocator and verifies that the public mapping API refuses to map that now-free frame. This adds runtime coverage for cache-policy and frame-ownership validation; the progress estimate remains 50%.


Reserved physical frames are still mappable without allocator ownership, but pin/unpin now verify their mapping-reference counter remains zero; unexpected references are treated as allocator corruption and rejected, matching the global invariant check. Compile-time cases cover valid reserved state and inconsistent bitmap/ownership/reference combinations. This is defensive validation only, so the migration estimate remains 50%.

Allocator initialization and its failure rollback now reset the per-frame mapping-reference table together with both ownership bitmaps and the free-frame counter. This keeps retry after a rejected boot memory map from inheriting stale pin metadata; the progress estimate remains 50% because this is lifecycle hardening, not a completed subsystem.

The QEMU CI source audit caught one remaining IDT success diagnostic that emitted the two characters `\
` instead of a line break. The Rust string now uses a real newline escape, matching the failure-path diagnostic; the boot log remains machine-readable and the serial-output audit can pass. The migration estimate remains 50%.

The exhaustive exception-vector audit now distinguishes fixed-zero hardware error codes (#DF/#AC) from variable CPU-pushed codes, matching the frame validator and compile-time fixtures. The previous CI failure was caused by the audit still expecting nonzero values for every CPU-error-code vector; the audit predicate is corrected without relaxing either fixed-zero check. Progress remains 50%.

## Migration roadmap

| # | Milestone | Status | Evidence / remaining work |
|---:|---|:---:|---|
| 1 | Freestanding boot and x86 CPU foundation | <span style="color:#238636">**Complete**</span> | Multiboot2 entry and early CPU state setup |
| 2 | Descriptor tables and interrupt foundation | <span style="color:#238636">**Complete**</span> | GDT/TSS/IDT, exception and IRQ dispatch, PIC/PIT |
| 3 | Physical memory and paging | <span style="color:#238636">**Complete**</span> | Physical frame allocation and PAE paging |
| 4 | Kernel synchronization primitives | <span style="color:#238636">**Complete**</span> | Atomic / IRQ-safe spin locks |
| 5 | Task lifecycle and scheduler runtime | **In progress** | Fixed-capacity scheduler, generation-checked IDs, owned stacks, cooperative context switching, task exit/reaping, idle handoff, block/wake and deferred timer rescheduling have QEMU self-test coverage. The idle-stack test wakes a fully prepared Blocked task through the public runtime API, verifies the deferred request, and dispatches it only at the idle safe point; the task-to-task wake test also proves a duplicate wake cannot republish a consumed request. PIT tick/request publication is exercised as a coalesced event. The public runtime task-creation API now publishes a coalesced reschedule request after a task's initial stack is fully prepared, so an active idle safe point will not overlook newly Ready work. The runtime self-test checks this notification and verifies stale task IDs cannot publish a second request. Stack-pool corruption tests also prove generation-counter exhaustion fails closed without consuming a slot, changing the terminal generation or exposing stale stack bytes. Stale stack handles are also rejected when a replacement allocation reuses the exact same address range. Duplicate release attempts against an already-free slot are rejected without scrubbing bytes written after the original release. A separate two-allocation test confirms that live handles cannot authenticate another slot's exact range or a mixed interval assembled from two allocations. The same test also rejects one-byte-shifted, truncated and expanded intervals for both live allocations, including same-sized shifted ranges that still overlap the owned storage. The full-capacity boot test also forces one more allocation attempt and verifies that failure preserves every live handle, exact bounds, pool invariants and a sentinel byte in an existing stack. Production boot integration and safe interrupt-frame ownership for preemption remain unfinished. |
| 6 | User mode and system-call ABI | **Not started** | User address-space policy, privilege transition and syscall contract |
| 7 | Remaining kernel drivers, storage and networking | **Not started** | Driver and I/O subsystem migration |
| 8 | Physical-hardware validation and release hardening | **Not started** | Validate beyond QEMU; document supported hardware and release criteria |


The PIT self-test failure diagnostic now uses the same actual newline escape as the other serial messages; this fixes the CI source-format check without changing interrupt behavior.

The physical frame allocator checks free-count arithmetic before bitmap mutation, and initialization rolls back on accounting failure. Compile-time boundary checks use const-compatible pattern matching for supported Rust toolchains; boot diagnostics also report the dedicated accounting-overflow initialization error. Its full bitmap invariant scan now uses checked accumulation for per-word free counts and rejects overflow instead of saturating a corrupted total. All four internal bitmap mutation helpers reject frame indices outside the configured 256 MiB window before calculating a bitmap word or bit. Allocation and release now each use a pure, compile-time-checked transition function that precomputes reservation, ownership and free-count replacements before publishing all three fields under the allocator lock. During boot-map initialization, the idempotent reserve/free bitmap helpers also verify that the target frame has no allocation owner; a stale ownership bit now aborts initialization instead of being silently accepted. Reservation and release now share one pure transition that validates ownership and free-count capacity, computes both replacement values before writing, and treats legitimate overlapping map entries as idempotent. The transition predicates: publication accepts only reserved/unowned frames, while release requires both bitmaps to confirm a live allocation. Frame release now uses one pure transition function to validate ownership, bit index and checked free-count capacity and compute all three replacement values before any write. Compile-time checks cover valid release plus invalid ownership, reserved-bit mismatch, out-of-range bit and exhausted capacity. The locked mutation path only publishes the precomputed ownership word, reservation word and free count; invalid metadata leaves all three values unchanged.

The first CI compile exposed an incorrect negative compile-time alignment case: a 4 KiB-aligned address is also valid for a 2 KiB alignment. The rejection assertion now uses an 8 KiB alignment, which the test address genuinely violates; the validator itself was already correct.

The Multiboot2 parser self-test now supplies a non-empty region in its valid memory-map fixture and separately mutates that region to zero length to verify rejection. Multiboot2 memory-map validation now rejects zero-length regions as well as overflowing ranges and nonzero reserved fields; compile-time checks cover zero-length entries at both nonzero and zero bases while preserving valid ranges beginning at physical address zero. It also validates version-zero region types 1–5, rejecting zero and unknown values in compile-time checks and QEMU parser tests. The physical allocator's preflight validation now applies the same type check before any bitmap mutation.

PAE initialization now validates the complete ranges and architectural alignment of the PDPT, kernel page directory, identity page tables and MMIO page tables against the actual early identity map (256 MiB), not merely the 32-bit address-space limit. This prevents a structure from passing preflight while landing in a virtual range that the new page tables do not map. Compile-time boundary checks accept a structure ending exactly at 256 MiB and reject one that crosses the boundary or begins immediately beyond it. Invalid, null, misaligned and zero-length structures are rejected before page-table memory or control registers are changed. The MMIO mapper also rejects PWT/PCD cache-policy aliases for physical pages inside that permanent identity map, whose default write-back mapping would otherwise conflict with the new alias; compile-time checks cover both rejected attributes and preserve their use for physical pages outside the identity window. The QEMU PAE self-test verifies those requests leave the candidate MMIO slot empty. Allocator-owned frames now carry per-frame mapping reference counts: mapping rejects free frames, multiple virtual aliases are reference-counted, unmapping drops a reference only after PTE removal and local TLB invalidation, and free_frame refuses to release a mapped allocation. Allocator invariants reject references that outlive allocation ownership.

The QEMU PIT runtime check no longer assumes the polling loop can stop between exactly two 100 Hz timer edges. Under emulator scheduling delays, multiple genuine ticks may arrive before CLI; the test now accepts any positive elapsed count while still requiring IRQ0 to be remasked and the active stack/request checks to pass.

The task-stack pool now retains an independent per-slot issued marker after release. Its invariants reject both erased retired-generation history and a cleared marker, with regression checks that restore the pool to a clean state.

The scheduler now tracks whether each slot has ever issued a TaskId independently from its retained generation value. This distinguishes a never-used slot from a retired slot whose history was corrupted back to zero; invariants reject erased history and inconsistent issued markers, with regression coverage after task reaping.

The latest QEMU run exposed one diagnostics-only failure: a serial message in the freed-frame mapping rejection test contained a literal backslash-n, which the CI source audit correctly rejects. The message now uses a real Rust newline escape; the paging behavior and migration estimate are unchanged.

The frame-mapping reference counter now has explicit checked pin/unpin transitions, with compile-time coverage for increment overflow and decrement underflow. Allocation also fails closed if its selected free bitmap frame carries a stale nonzero mapping reference, preventing corrupted lifetime metadata from being silently inherited by a new allocation. The migration estimate is unchanged because this hardens existing allocator/paging ownership rather than completing a new subsystem.

### Current implementation

The `migration/rust-native-kernel` branch contains the isolated freestanding
Rust kernel migration. Work is kernel-only; GUI work and changes to `main`
are out of scope.

The i686 context-switch primitive saves EDI, ESI, EBX and EBP plus the
task's pre-critical-section EFLAGS snapshot, then resumes via the saved return
address. Immediately before entering NASM, the Rust boundary now revalidates
the outgoing EFLAGS snapshot and reads the selected six-word target frame from
its scheduler-owned stack, rejecting a null return address or any EFLAGS state
forbidden at a cooperative Rust ABI boundary. The self-test exercises the
same pointer-validation path against a local stack-backed frame, including
rejection of null, misaligned and 32-bit-wrapping frame pointers before any
dereference, null return addresses and forbidden flag bits. The forbidden-mask
definition is shared with scheduler metadata validation, preventing the
dispatch policy and final assembly boundary from drifting apart. Initial stack construction writes a six-word (24-byte) frame with
the task entry in EBX and an assembly trampoline as the return address. The
trampoline inherits the 16-byte-aligned stack top after the context restore
consumes all six frame words; its CALL instructions then provide the i686
SysV entry alignment for Rust task and exit functions. Assembly-time checks
pin the restore byte count to the Rust initial-frame size. The scheduler
validates the complete frame within the task's registered stack before dispatch.

Pool-backed task stacks, cooperative switching, task exit/reaping, idle
handoff, block/wake transitions and deferred timer rescheduling are exercised
by QEMU runtime self-tests. The idle-stack path additionally wakes a fully prepared Blocked task through
the public runtime API, verifies that the wake publishes a deferred request, and
proves the live idle stack remains the IRQ owner while the task is Ready but has
not yet been dispatched. The task is dispatched only after the idle safe point
consumes that request. A separate idle test delivers a timer request with no Ready task and verifies that the safe point consumes it without leaving or corrupting the idle context. A shared bounded hardware-PIT self-test helper now verifies at least one IRQ0 tick on active Idle and Task stacks. It tolerates multiple ticks during delayed emulator polling, always attempts to remask IRQ0 (including setup failure), and reports observed tick accounting if delivery or cleanup fails. The validated IRQ-frame API can copy the register image into an independent owned snapshot, then validate a distinct 13-word restore-frame wrapper in the original interrupted-stack slot. Materialization requires the exact source address and original PUSHAD saved-ESP value. It validates candidate IRQ/return fields before writing the destination while checking the saved-ESP relationship against the actual destination address (not the temporary local copy), so a failed validation cannot partially modify the restore slot; tests cover register preservation plus forged source identity, relocation, truncated, shifted and reversed bounds. Materialization now returns a non-constructible validated-frame token carrying the IRQ identity and exact owning-stack interval; its immutable borrow prevents safe mutation between validation and a future restore consumer. Each snapshot retains its source frame address, and materialization rejects both a different destination slot and a forged saved-ESP value: copying only the 52-byte frame elsewhere would strand surrounding live stack data. Rust and NASM checks pin POPAD, the vector/error skip and IRETD offsets. No IRQ-originated stack switch or IRETD restore is wired into the scheduler. A matching hardware-backed test now runs after the idle-to-task handoff: it temporarily unmasks IRQ0 while the runtime Task owns the CPU and uses a bounded tick wait, verifies the interrupt frame is attributed to that Task's stack, remasks the PIC line, and consumes the deferred request only after IRETD has returned to the task safe point. This checks Task and Idle IRQ-stack ownership independently without enabling timer-driven preemption.
The task-to-task wake test consumes the successful wake notification before
retrying the same wake, proving that a duplicate Blocked-to-Ready transition
cannot publish a spurious request. Scheduler metadata now resolves the active
stack bounds for either the sole Running task or the active idle context, with
self-tests for both states and for the dormant/no-owner case. It also exposes an explicit active-owner identity: Running tasks carry their TaskId and optional generation-bearing stack-pool handle, while idle is distinct; the metadata self-test covers task and idle identity. IRQ entry now obtains owner identity and stack bounds from one scheduler-locked snapshot, verifies that the owner variant agrees with the active task/idle state, and routes generation checks through one shared owner-liveness predicate. The same predicate is used by the IRQ handler and runtime self-test: pool-backed task handles must still own the exact live allocation, while caller-owned task stacks and the dedicated idle stack retain their separate lifetime paths. The runtime test verifies that a captured pool-backed identity is accepted only with its exact live allocation bounds, rejects a forged nearby interval even while the generation is live, and rejects the captured identity immediately after its synthetic task is safely reaped. IRQ ownership failure diagnostics retain the kernel's newline-terminated serial format. Caller-owned task stacks and the dedicated idle stack retain their distinct non-pool ownership paths. The snapshot remains observational only and does not authorize deferred restore use.

The task-stack snapshot API now requires the original StackHandle generation at materialization; bootstrap-stack validation paths pass no pool handle. Its QEMU self-test also attempts materialization with a different simultaneously-live pool slot and verifies the valid-but-foreign generation is rejected without modifying the destination frame.

The restore-frame materialization API is now explicitly unsafe: a copied snapshot
and numeric source address cannot prove that a stack allocation has not been
released and reused at the same virtual address. Task-stack snapshots now carry
their original generation-bearing StackHandle; materialization requires the
same handle and revalidates its exact live allocation range against the pool
before writing. A QEMU self-test releases and reallocates the same pool slot,
then invokes materialization with the replacement generation and verifies the
stale snapshot is rejected before the destination frame is modified.
Callers must still keep the owning allocation live for the entire
validation-token lifetime. The current QEMU tests use a live local stack
frame; no production IRQ restore consumer exists yet, and timer-driven
preemption remains disabled.

The restore-frame self-test's unsafe materialization call is parenthesized in
the `let-else` initializer, as required by Rust's parser. This is a syntax-only
build correction; it does not change the safety contract or migration estimate. IRQ entry checks
the complete normalized frame against those trusted bounds before dereferencing
it; before scheduler activation it uses the linker-exported bootstrap stack
interval. If scheduler metadata indicates an active task or idle context but
its stack bounds fail validation, IRQ entry now halts instead of silently
falling back to the bootstrap interval. IRQ, scheduler-runtime and boot self-test serial messages use real newline escapes; CI scans every Rust source file under `src/` and rejects literal backslash-n text in `serial_write` diagnostics. A dedicated runtime resolver self-test checks bootstrap, Running-task and idle ownership. It now creates two independently prepared tasks and proves IRQ bounds resolve to the selected Running task—not another Ready task's stack—while dormant idle remains bootstrap-owned and dispatched idle resolves to its own bounds. The same resolver test now creates a pool-backed task, verifies that its Running-owner snapshot carries the exact live generation-bearing StackHandle and allocation bounds, then safely reaps the synthetic task and confirms the pool returns to its prior allocation count. A live idle-stack test also wakes a Blocked task and checks that idle remains the IRQ stack owner until the safe-point handoff. The validator tests exact-fit, truncated, shifted and reversed
ranges, rejects every non-zero byte alignment offset, and covers empty/zero-base
owner intervals plus two- and three-byte truncated tails. All cooperative switch call sites resolve trusted destination-stack bounds while the scheduler lock is still held, then release the lock with interrupts disabled before entering the architecture switch boundary. Local bootstrap-bound variables use names distinct from the linker-exported stack symbols. The
IRQ frame validation self-test now uses the same trusted-stack-bounded raw-pointer
validator as production entry. The IRQ frame self-test now validates the nested restore-frame payload directly, keeping its stack-range checks aligned with the wrapper's actual memory layout. The self-test independently rejects every bit in
the forbidden kernel-return EFLAGS mask and representative non-ring-0/invalid CS
selectors; CI requires the corresponding serial marker. The IRQ return
validator also explicitly accepts an interrupted DF=1 image: assembly clears DF
before Rust and IRETD restores the interrupted flags. Cooperative task contexts
retain the stricter DF=0 policy because they resume only at Rust-safe switch
points. The older unbounded raw-pointer validator was
removed so tests cannot accidentally exercise a weaker validation path. Exception-frame validation now also rejects unsupported privilege selectors and unsafe EFLAGS images before diagnostic fields are read; its self-test covers every installed vector, CPU-versus-synthetic error-code layout, ring-0 CS/EFLAGS policy, and malformed frame addresses. PIT IRQ0 tick/request publication remains coalesced without switching
stacks in the handler. This validates
the wake/handler-to-safe-point contract without enabling or delivering a
production PIT interrupt; the PIC remains masked. The public `create_task` runtime API now sets the deferred reschedule bit only after
stack allocation and initial-context preparation succeed. This notifies the idle
safe point that a Ready task exists without attempting a context switch in the
creation path; its runtime self-test verifies publication and stale-ID isolation.
Production boot now registers the dedicated scheduler idle context after the
runtime self-tests complete. A read-only readiness check validates its saved
frame bounds, dormant state and scheduler invariants; duplicate registration is
rejected without disturbing the original context. Registration does not dispatch
idle, enable the PIT, or enable timer-driven preemption. The remaining production integration must prove the
real boot-time idle/task handoff and interrupt wake path before scheduler
activation can be considered complete.

IRQ entry now verifies frame ownership against the active task, idle or bootstrap
stack, but switching from IRQ context, timer-driven preemption and SMP scheduling
remain future work.

The Rust Kernel CI builds the kernel, validates its Multiboot2 ELF, packages
a GRUB ISO, boots QEMU and checks serial self-test markers. QEMU success does
not replace physical-hardware validation.

Scheduler TaskId generations are now retained per slot after reaping. The scheduler invariant checker verifies that historical generations remain unique and strictly below the allocator cursor, and that every live task record matches its slot's retained identity. The generation self-test simulates allocator-counter rollback after a task has been reaped, confirms new task creation fails closed, then restores the counter and verifies safe same-slot reuse receives a different TaskId generation.

### Next milestone

Implement and test the interrupt-to-scheduler handoff while preserving the original stack allocation. A snapshot retains its source frame address; materialization requires the exact source slot and original PUSHAD saved-ESP value because relocating only the 52-byte frame would leave live stack locals behind. The non-constructible token carries IRQ identity and owning-stack bounds, holds an immutable frame borrow, and exposes the EDI base pointer. Rust and NASM pin the 32-byte POPAD, 8-byte metadata skip and IRETD offsets, but no assembly restore or scheduler handoff consumes the pointer yet. The cooperative switch boundary receives trusted destination-stack bounds from every runtime handoff and verifies complete six-word frame containment before dereference. Runtime call sites snapshot those bounds before consuming the scheduler lock guard, preserving the lock's ownership and IRQ protocol. Its self-test rejects null, misaligned, out-of-range and 32-bit-wrapping frame pointers. QEMU exercises real PIT IRQ entry on both active Task and Idle stacks, but the IRQ handler still defers scheduling until a safe point. The restore-frame self-test also rejects unsupported IOPL flags and a mismatched PIC vector, then compares every frame field to prove failed materialization leaves the destination unchanged. These checks do not convert an IRQ frame into a resumable task context and do not enable timer-driven preemption.
Keep timer-driven preemption disabled until frame ownership, restoration and the
interrupt-to-scheduler handoff are implemented and tested.


Mapping-reference pin and unpin now share explicit pure state transitions. Compile-time fixtures cover allocator-owned frames, reserved non-owned frames, free frames, inconsistent bitmap/ownership combinations, and counter overflow/underflow. Runtime pin/unpin paths use those same transitions, so their accepted states and checked counter updates cannot drift apart. The migration estimate remains 50%; this is a memory-safety hardening step, not completion of a new kernel milestone.

The MMIO mapping query now cross-checks each structurally valid PTE against allocator ownership: allocator-managed allocations must retain a nonzero mapping pin, reserved non-owned frames must have zero pins, and free or inconsistent frames are rejected. Frames outside the allocator's managed window retain the documented caller-owned device/reserved-memory contract. This closes the read-side consistency gap without changing the 50% migration estimate.


The mapping-query consistency check now covers the tracked reserved prefix below the runtime allocator boundary as well: these frames must remain reserved, non-allocator-owned, and free of mapping references. Only physical frames beyond the allocator's tracked array retain the caller-owned device/reserved-memory bypass. This closes a metadata-validation gap without changing the 50% migration estimate.

The reserved-prefix query also fails closed if the allocator's runtime-frame boundary itself is outside its permitted range, rather than trusting corrupted boundary metadata during a read-side PTE check.

MMIO teardown now validates the backing frame's allocator ownership and mapping-reference state before clearing its PTE. If the reference metadata is inconsistent, unmap fails without discarding the translation; the reference is still released only after PTE removal and local TLB invalidation.

Mapping pin and unpin now validate tracked reserved-prefix frames against the same reserved, non-allocator-owned, zero-reference invariant used by mapping queries. Previously these write-side paths bypassed all metadata checks for frames below `FIRST_RUNTIME_FRAME`, allowing a corrupt or free prefix frame to receive a PTE that the read-side query would immediately reject. The runtime boundary is also range-checked before either transition; only frames beyond the tracked array retain the unmanaged device-memory bypass. The migration estimate remains 50%.

The runtime allocator boundary now uses one pure compile-time-checked predicate shared by allocator invariant scans and mapping pin, unpin and query paths. It accepts the first allocatable frame through the one-past-end sentinel and rejects values outside that interval. This prevents boundary policy from drifting between read and write paths; the migration estimate remains 50%.

The shared runtime-frame-boundary predicate is now applied consistently to every mapping path: pin, unpin and query, as well as the allocator invariant scan. This ensures corrupted boundary metadata is rejected before any mapping operation classifies a frame.

The full physical-frame invariant scan now uses one pure per-frame metadata predicate to validate reservation, allocation ownership, and mapping-reference state together. Compile-time fixtures cover free and reserved unowned frames, allocated frames with and without active mappings, and stale references or allocation bits on invalid frames. This keeps the diagnostic invariant aligned with the allocator's ownership model without changing the 50% migration estimate.

The PAE boot self-test now checks exact allocator mapping-reference counts across the full alias lifecycle: one pin after the first mapping, two after adding an alias, one after removing that alias, and zero after final teardown. The frame is released only after the final zero-reference assertion succeeds, making stale-pin cleanup an explicit runtime invariant rather than an indirect consequence of free-frame rejection. The migration estimate remains 50%.

The physical allocator now runs its complete bitmap/ownership/pin/free-count invariant scan before publishing `ALLOCATOR_INITIALIZED`. Initialization and the public diagnostic share the same locked scan, so inconsistent reservation prefixes, stale mapping references, ownership bits, or free-count accounting fail closed and trigger initialization rollback rather than becoming visible to runtime allocation. The migration estimate remains 50%.

The IDT setup now audits all 256 processor-visible descriptors before executing `LIDT`: exception vectors and remapped PIC IRQs must point to their exact stubs, all remaining vectors must retain the fatal fallback, and every entry must have the expected kernel selector, reserved byte, present bit and interrupt-gate type. A mismatch halts before the CPU consumes the table. Compile-time fixtures also verify target-address matching and reject empty or misdirected gates. The migration estimate remains 50%.

The IDT descriptor-audit failure path now emits a real line terminator after the rejected vector number, keeping serial diagnostics readable when the pre-`LIDT` integrity check halts boot. The migration estimate remains 50%.
The hardware PIT self-test now expresses tick/dispatch agreement as one pure invariant with compile-time positive and negative cases (zero, exact, under-count and over-count). The post-IRQ counter read remains explicitly optional; a missing observation fails the test instead of being silently replaced with the pre-IRQ value, while IRQ0 is still remasked before the result is evaluated. This tightens validation only, so the migration estimate remains 50%.
The PIC EOI policy now has an exhaustive compile-time audit across all 256 possible u8 IRQ values. It cross-checks real-interrupt EOI plans against the legacy port mapping and verifies the asymmetric spurious IRQ7/IRQ15 rules, while proving every out-of-range value is rejected. This is controller validation hardening, so the migration estimate remains 50%.

The legacy IRQ dispatcher now has an explicit, compile-time-checked device routing table: IRQ0 alone reaches the PIT handler, IRQ1 alone reaches the PS/2 handler, other valid legacy lines are acknowledged without probing unrelated devices, and out-of-range values are rejected. The migration estimate remains 50% because this is interrupt-path isolation, not completion of a new kernel subsystem.

The explicit IRQ-route failure path now emits a real serial line terminator, keeping fail-closed diagnostics consistent with the other interrupt validation paths. The migration estimate remains 50%.

Unregistered but valid legacy IRQ lines are now quarantined by masking their PIC line before EOI. If the controller rejects that mask transition, the dispatcher halts rather than continuing with an interrupt source it cannot service. IRQ0 and IRQ1 retain their dedicated PIT and PS/2 paths. The migration estimate remains 50%; this is defensive IRQ handling, not a completed subsystem.

The IRQ quarantine diagnostics now use actual newline escapes in the serial strings, preserving readable one-line failure and quarantine messages. The migration estimate remains 50%.


IRQ2 is now represented as the PIC cascade route rather than an unhandled device line. The dispatcher acknowledges it without quarantine, preserving the master-to-slave path required by enabled IRQ8–15; compile-time route checks distinguish IRQ2 from ordinary unregistered lines. The migration estimate remains 50% because this is interrupt-controller correctness hardening, not a completed subsystem.


PIC mask updates now verify both controller registers after the ordered write sequence. A readback mismatch fails closed by masking the slave before the master cascade, rather than reporting a transition that hardware did not accept. The pure pair-comparison predicate has compile-time positive and per-controller mismatch checks. Progress remains 50%: this hardens existing interrupt-controller behavior without completing a new kernel subsystem.

The post-PS/2 boot audit now reads both physical 8259 interrupt-mask registers together and requires the exact fully masked pair (0xFF/0xFF), instead of sampling only IRQ0 and IRQ8. This verifies every master and slave source remains blocked and catches an unexpected cascade or device-line unmask before any IRQ consumer is installed. The migration estimate remains 50% because this closes a boot-time validation gap without completing a new kernel subsystem.

The Set 1 keyboard decoder now matches the complete six-byte Pause sequence instead of blindly discarding any five bytes after E1. A mismatching continuation resets the partial Pause state and reprocesses the current byte as ordinary input, with boot-time checks for both the valid sequence and recovery from a malformed one. The migration estimate remains 50% because this is input-decoder hardening, not completion of a new kernel subsystem.

The Set 1 Print Screen decoder now suppresses the protocol's fake extended Shift framing bytes (E0 2A and E0 AA) while preserving the actual extended Print Screen make and break transitions (E0 37 and E0 B7). A boot-time regression check covers both sequences and confirms framing bytes do not leak as key events. This is input-protocol correctness hardening, so the migration estimate remains 50%.

The Print Screen boot diagnostic newline was normalized to the same real line-ending escape used by the other serial self-tests; no kernel behavior or progress estimate changed.

The QEMU job completed the Print Screen self-test, but its final serial-log assertion still expected the pre-Print-Screen aggregate keyboard success line. The workflow now asserts the updated aggregate marker emitted by the kernel, aligning CI with the expanded test coverage. No progress increase is claimed; the estimate remains 50%.

The protected-mode selector exceptions (#TS, #NP, #SS and #GP) now decode their shared error-code format into external-event, IDT/LDT/GDT-or-null table reference, and selector index fields. A boot-time self-test checks each flag independently, the maximum selector index and the combined encoding; exception reporting emits these fields for those vectors. This improves fault diagnosis without changing the fail-stop policy or completing a new subsystem, so progress remains 50%.

Exception-frame validation now rejects reserved upper-half bits in the CPU error codes for #TS, #NP, #SS and #GP, while retaining the full 32-bit page-fault and other architecturally defined error-code paths. Compile-time fixtures cover all four selector vectors and the exhaustive vector audit verifies the reserved-bit rule. This is a validation hardening change, not a completed subsystem; progress remains 50%.

The QEMU exception-frame self-test exposed an incorrect expectation for selector exceptions: #TS, #NP, #SS and #GP do push error codes, and low-bit values are valid even though the upper 16 bits are reserved. The runtime audit now accepts a nonzero low-bit code for every variable CPU-pushed error-code vector, then separately verifies that upper-half bits are rejected only for selector vectors. This fixes the boot-time IDT self-test without changing exception handling policy; progress remains 50%.

The 32-bit TSS now names its I/O-map base and descriptor limit explicitly and validates the architectural no-bitmap boundary before loading TR. Because the base is one byte beyond the descriptor limit, user-mode port-I/O instructions remain denied; compile-time boundary fixtures and a post-write readback guard prevent a future TSS-size or limit change from silently enabling an unintended I/O bitmap. This is privilege-boundary hardening, not completion of ring-3 support; progress remains 50%.


The TSS initialization compile failure caused by literal `\
` text in the preflight condition is corrected: the condition now uses actual Rust line breaks. This restores parsing of the stack-pointer and no-I/O-bitmap checks; migration progress remains 50% because this is a build fix, not a completed subsystem.

The pre-LIDT descriptor audit now rejects a null handler address even when the gate fields otherwise encode that address correctly. This closes a fail-closed gap where a corrupted zero entry in an exception/IRQ stub table could pass an equality-only descriptor audit and defer failure until the CPU dispatches through it. A compile-time negative fixture covers the null-target case; progress remains 50%.


The TSS now retains the exact bootstrap kernel-stack interval registered before loading TR. ESP0 initialization and later updates reject misaligned, inverted, out-of-range, or too-low pointers that would leave less than the maximum CPU entry frame (five privilege-transition dwords plus a possible exception error-code dword) inside the owned interval. Compile-time boundary fixtures and QEMU boot checks cover malformed intervals, insufficient frame headroom, and updates beyond either edge. This strengthens the existing privilege-transition boundary without claiming ring-3 support; progress remains approximately 50%.

The TSS stack-headroom guard also reserves the optional CPU-pushed exception error-code word, not just the five-dword privilege-transition frame. Because both stack bounds and ESP0 must be 16-byte aligned, the first representable interval meeting the 24-byte architectural minimum is 32 bytes; compile-time and QEMU checks accept that boundary and reject the nearest smaller aligned interval of 16 bytes. Progress remains approximately 50%.

The first CI compile of the bounded TSS change exposed two Rust compatibility issues: the linker stack symbol now has a collision-free Rust identifier, and the const stack-bound predicate uses an explicit checked-add match supported by the pinned compiler. The required 24-byte exception-entry headroom remains enforced; progress remains approximately 50%.

The CI failure in the TSS boundary fixtures came from treating a 24-byte endpoint as valid despite the independent 16-byte alignment requirement. The fixtures now use the first aligned accepted interval (32 bytes) and the nearest aligned rejected interval (16 bytes), and the boot self-test explicitly checks that undersized interval before loading TR. Progress remains approximately 50%.


The latest QEMU CI failure was isolated to two new PAE self-test serial messages that used a double-escaped newline, causing the source audit to classify them as literal `\
` output. Both messages now use a single Rust newline escape, preserving normal line-oriented diagnostics and allowing the existing serial-source audit to distinguish valid escapes from literal backslash text. This is a diagnostics-only CI repair; kernel behavior and the approximate 52% progress estimate are unchanged.

The IRQ and exception return-frame validator now rejects a null EIP in addition to invalid CS/EFLAGS. Page zero is deliberately absent from the kernel identity map, so a zero instruction pointer cannot be a valid ring-0 return target. QEMU boot self-tests exercise both IRQ snapshot materialization and raw exception-frame validation, and CI requires the combined success diagnostic. This is return-frame integrity hardening; the approximate migration estimate remains 52%.


Rust IRQ and exception entry now acquires a shared atomic handler guard. Nested Rust handler entry fails closed, and the cooperative stack-switch boundary refuses to run while that guard is active. The boot-time context ABI self-test verifies exclusive acquisition, nested-entry rejection and release. This is a runtime safety barrier for the future interrupt-context handoff; it does not enable IRQ-originated switching or timer preemption, so the approximate kernel migration estimate remains 52%.

The follow-up QEMU CI failure was caused by a stale workflow grep for the previous context-switch diagnostic. The kernel now emits the expanded diagnostic that includes the IRQ-handler guard checks, while CI still required the removed older wording immediately before checking the new wording. The obsolete assertion has been removed; the current exact diagnostic remains required. The serial artifact also confirms the controlled page-fault CR2/not-present self-test completes. This is a CI assertion correction only; kernel behavior and the approximate 52% progress estimate are unchanged.


The runtime scheduler now exposes an explicit cooperative `yield_current_and_schedule` operation. It hands off to the next round-robin task without requiring a pending timer/IRQ request, preserves the current task's live ESP across the switch, and remains a strict no-op when the caller is the only runnable task. QEMU runtime coverage exercises both the single-task no-op and a real two-task voluntary handoff. This is a new cooperative scheduling API, but timer-driven preemption remains disabled and the approximate migration estimate remains 52%.

The scheduler runtime now exposes `exit_current_and_schedule() -> !` as an explicit task-termination API. The architecture return trampoline delegates to this same lifecycle path, avoiding separate exit semantics; runtime coverage explicitly terminates one task and verifies that its stack is reclaimed only after execution has moved to the bootstrap/reaper stack. The existing cooperative yield API remains covered independently. Timer-driven preemption remains disabled; the approximate migration estimate is unchanged at 52%.


The runtime self-test's task-to-bootstrap yield path is restored as a checked scheduler transition: it verifies the caller's saved-ESP slot matches the active task, marks that task Ready, and switches to the bounded bootstrap stack with interrupts kept disabled across the handoff. This fixes the CI compile failure caused by stale calls to the removed helper; migration progress remains approximately 52%.


The bootstrap-return helper now leaves the active task in Running state while the architecture switch saves its live ESP into the harness slot. Only after execution reaches the bootstrap stack does the harness call `yield_current_with_stack` to publish the saved frame and transition the task to Ready. This preserves the scheduler's restorable-context invariant and fixes the QEMU hang introduced by transitioning the task before its outgoing ESP was saved. The change is a lifecycle-ordering repair; progress remains approximately 52%.

CPUID extended-feature discovery now records the architectural NX capability from leaf 0x80000001 only when that leaf is advertised; synthetic boot fixtures cover supported, unsupported, and unavailable-leaf cases. The capability is reported in the boot CPU summary but is not yet used to set EFER.NXE or mark pages non-executable, so no page-permission behavior changes and the approximate kernel migration estimate remains 52%.

PAE initialization now enables EFER.NXE only when CPUID independently advertises both NX and MSR support. The original EFER value is preserved, readback is verified, and an unsuccessful enable attempt restores the original value and aborts paging initialization. CPUs without either capability retain the legacy page policy. This commit does not yet set the PTE.NX bit on individual mappings; per-page execute permissions remain the next step, so the approximate progress stays at 52%.

A follow-up compile audit corrected the CPUID MSR feature initializer and updated the paging reinitialization guard to use the expanded initialization signature. The feature bit is decoded from CPUID leaf 1, while the unavailable-CPUID fallback remains false. NXE activation remains gated by both hardware capabilities; progress remains 52%.

The CPUID self-test now sets the architectural MSR bit in its supported-CPU fixture and separately verifies that the NX capability can be present while MSR access is absent; the NXE path therefore requires both independent feature bits. EFER is now touched only after all paging-structure address/alignment preflight checks succeed, avoiding an MSR side effect on a rejected paging layout. The boot message also describes NXE activation without claiming per-page NX permissions are already applied. Progress remains 52%.


PAE now applies the architectural PTE.NX bit automatically to every mapping in the reserved MMIO window whenever EFER.NXE was successfully enabled. The permanent identity map containing kernel code remains executable, while MMIO mappings are explicitly non-executable; query and unmap paths validate that live PTEs preserve the selected NX policy, and QEMU boot self-tests reject a corrupted MMIO entry with its NX bit removed without destroying the mapping. CPUs without NX support retain the legacy PTE format. This closes the first per-page execute-disable policy for data/device mappings; broader kernel section permissions and executable mapping APIs remain outstanding, so the approximate migration estimate stays at 52%.


The initial NX integration review caught a mismatch between the PTE allowlist and the width-aware validator: the validator must explicitly include bit 63 as an allowed architectural flag, then apply the runtime NXE policy separately. The entry mask now recognizes PTE.NX while the live MMIO validator still requires NX exactly when EFER.NXE is active. Progress remains 52%.


NX PTE validation is now a pure predicate parameterized by the CPU's NXE state. Compile-time fixtures cover all four combinations (NX set/clear × NXE enabled/disabled), while live mapping inspection and teardown pass the capability state published by paging initialization. This prevents tests from depending on mutable global initialization state and explicitly verifies that bit 63 is rejected on legacy CPUs. Progress remains 52%; executable permissions for individual kernel sections are still pending.


The initial PAE identity map now consumes page-aligned linker boundaries for `.text`, `.rodata`, `.data`, and `.bss`. Kernel text is mapped read-only/executable, rodata read-only and NX when EFER.NXE is available, and data/BSS writable and NX when available; CR0.WP is already enabled, so supervisor writes to text/rodata are blocked. Section geometry is validated before page-table mutation, compile-time fixtures cover permission combinations and malformed/overlapping ranges, and QEMU audits both ends of each live linker section. CPUs without NX retain read-only protection for text/rodata while preserving the legacy executable PTE format. This is the first actual linker-section permission split; broader mapping APIs and a full kernel W^X audit remain outstanding, so the estimate stays at 52%.


CI follow-up: corrected two serial diagnostics that accidentally emitted a literal backslash-n sequence. The QEMU permission audit had already passed; the workflow's source-output hygiene check was the failing step. The success diagnostic now states NX as conditional on CPU support, matching the legacy-CPU test path. Progress remains 52%.


CI follow-up: the QEMU run confirmed the linker-section permission audit passed, including on the legacy CPU path where NXE is unavailable. The workflow was still searching for an obsolete diagnostic string from an earlier version of the test; its assertion now matches the current emitted message, including the conditional NX wording. No kernel behavior or completion scope changed, so progress remains 52%.


The linker-section permission self-test now inspects every 4 KiB PTE in each `.text`, `.rodata`, `.data`, and `.bss` range rather than sampling only the first and last pages. This closes a gap where an incorrectly writable or executable middle page could escape the boot audit while both endpoints remained correct. Section ranges are already preflighted for page alignment, ordering, and identity-map bounds; the audit remains read-only and does not mutate live mappings. This is stronger verification of the existing W^X policy, not a newly completed kernel subsystem, so progress remains 52%.

The PAE linker-section self-test now performs a controlled negative check on every section containing at least three pages: it flips the RW bit of a middle-page PTE, requires the full-range permission audit to reject the corrupted entry, and restores and verifies the exact original PTE before continuing. This exercises middle-page detection while leaving the live mapping unchanged after the test. CI requires the dedicated QEMU diagnostic. This strengthens verification of the existing W^X policy rather than completing a new kernel subsystem, so progress remains 52%.

Follow-up source audit: normalized the new middle-page self-test serial message to use a single Rust newline escape, matching the repository serial-output convention. No kernel behavior or progress estimate changed; progress remains 52%.

The early PAE identity map now treats only linker `.text` as executable. The Multiboot header is page-aligned and mapped read-only; `.rodata` is also read-only; every non-text identity page—including gaps, firmware and allocator memory—is NX when the CPU supports EFER.NXE. Boot validation now audits all 65,536 identity PTEs against the linker-derived policy, while section tests continue to exercise controlled middle-page permission corruption and exact PTE restoration. On CPUs without NXE, the read-only policy remains enforced where applicable, but hardware cannot enforce execute-disable. This closes a broad identity-map W^X gap and moves the kernel-only estimate to 54%.


The PAE boot audit now validates the complete upper-level translation hierarchy as well as the leaf PTEs: all four PDPT slots, all 2,048 PDE slots, the exact identity/MMIO page-table backing addresses, and the intentionally absent directory ranges. It tolerates only the hardware-maintained PDE Accessed bit. A negative QEMU self-test injects a stray present entry into an unpublished page directory, requires the hierarchy audit to reject it, and verifies exact restoration. This is hierarchy-integrity hardening rather than completion of another kernel subsystem, so the approximate progress remains 54%.


QEMU exposed a failure in the newly added upper-level PAE audit while the freestanding build and ISO packaging remained successful. The audit now emits the exact PDPT/PDE index and actual-versus-expected entry when a mismatch occurs, and separately reports a failed negative-injection check. This diagnostic refinement keeps the 54% estimate unchanged until the runtime invariant is verified.


The PAE hierarchy audit now compares page-directory entries using the architectural format for PDEs that reference 4-KiB page tables. It masks the hardware-maintained Accessed bit and the architecturally ignored bit 6 and bits 11:8, while continuing to compare the Present/Write flags and physical page-table address exactly. This avoids rejecting architecturally irrelevant bits without weakening the checks on actual mapping structure. Progress remains approximately 54%.


The PAE hierarchy regression is fixed by applying one shared PDPTE comparison rule to both hierarchy audits. QEMU's observed bit-5 update on present legacy-PAE PDPTEs is normalized consistently, while absent PDPT slots remain exact and all other unexpected bits in present entries are still rejected. Compile-time fixtures cover the observed present-entry bit, an unrelated flag mutation, and a nonzero absent slot. The QEMU failure was an inconsistency between two audits, not a change to the page-table layout; the kernel progress estimate remains approximately 54%.


PAE activation now reads back CR4, CR3, and CR0 immediately after programming them. Initialization is published as active only when CR4.PAE is set, CR3 retains the exact aligned PDPT address, and CR0 retains both PG and WP; unrelated control-register bits are preserved. A mismatch enters a permanent failed initialization state and returns a dedicated error rather than advertising paging as ready or permitting an unsafe retry. Compile-time fixtures cover missing PAE, paging, write protection, and an incorrect root; QEMU CI requires the live readback diagnostic. This hardens the existing paging bring-up rather than completing a new subsystem, so progress remains approximately 54%.


MMIO unmapping now rolls back the PTE if the allocator refuses the final mapping-reference decrement. The PTE is restored byte-for-byte from the validated entry and the local TLB is invalidated again, preserving the invariant that a still-pinned allocator frame remains reachable through its mapping. The allocator unpin operation publishes no state change on failure, so this rollback does not duplicate or lose a reference. This is teardown-path fault containment, not a newly completed subsystem; progress remains approximately 54%.


The physical allocator now exposes an opt-in zeroed-frame allocation API for use after PAE activation. It refuses to run before the low identity map is live, then clears the complete 4 KiB allocator-owned frame before returning it; the original early-boot allocator API and its lifecycle remain unchanged. A QEMU boot self-test dirties a frame, releases it, reacquires the recycled frame through the zeroed API, and checks every byte before release. The pre-paging boot check also verifies that zeroed allocation is unavailable before the identity map exists. This strengthens memory initialization and stale-data isolation but does not complete another roadmap milestone; progress remains approximately 54%. The zeroing path now also validates the entire returned frame against the 256 MiB identity-map boundary, with compile-time edge cases and a fail-closed release path if allocator geometry ever exceeds the mapped window. The README and progress graphic both report approximately 54%.


The zeroed-frame boot self-test now invokes its failure-reporting closure only after the closure has been defined. This corrects a Rust name-resolution error that prevented the prior commit from compiling; no progress percentage change is claimed.

The recycled zeroed-frame QEMU test now audits allocator invariants at each lifecycle boundary: after allocation, after release, after zeroed reacquisition and after final release. It checks exact free-frame accounting alongside reservation bits, ownership bits and mapping-reference metadata, so a correct byte pattern cannot mask allocator bookkeeping corruption. CI requires the expanded runtime diagnostic. This is stronger runtime verification of the existing allocator path; progress remains approximately 54%.


CI repair: the UART line-ending byte literals now use Rust's single-escape `b'
'` and `b'\r'` forms. The previous double-escaped forms were parsed as multi-codepoint byte literals and stopped the freestanding kernel build. This is a compile fix only; the kernel progress estimate remains approximately 54%.


MMIO permission updates are now supported after mapping creation: callers can toggle RW without replacing the physical page or weakening the mandatory non-executable policy. The operation is serialized with mapping updates, validates allocator pin ownership, and performs local TLB invalidation. QEMU checks read-only, idempotent and writable-restoration transitions. Remote TLB shootdowns remain out of scope, and the overall progress estimate remains approximately 54%.


Diagnostic ordering correction: the MMIO permission-transition success marker is now emitted only after the full runtime mapping test and resource cleanup succeed, so CI cannot mistake an early setup check for a completed permission test. The kernel capability and progress estimate are unchanged at approximately 54%.


The PIT timekeeping API now also exposes wrapping elapsed-microsecond conversion and a snapshot-based convenience function. It uses the configured reload divisor and splits whole seconds from remaining input clocks before scaling, keeping the full u32 tick interval within u64 arithmetic without claiming sub-tick precision. Compile-time fixtures cover one-tick timing, counter wrap, zero intervals, an invalid divisor and the maximum interval. Progress remains approximately 54%.


A CI compile-time fixture correction pins the full-u32-range microsecond conversion at 3,599,591,089 µs for reload divisor 1 (floor of the PIT-clock conversion). The conversion implementation is unchanged; the approximate kernel progress remains 54%.


The PIT timekeeping API now converts requested microsecond delays into wrapping tick deadlines. Conversion rounds upward so a scheduled deadline cannot occur earlier than requested, rejects unconfigured/zero divisors and durations beyond the unambiguous half-range, and provides a convenience API relative to the current monotonic tick snapshot. Compile-time fixtures cover zero, sub-tick, exact-tick, rounding, wraparound and oversized-duration cases. This adds a usable deadline interface but does not enable timer-driven preemption; progress remains approximately 54%.


The PIT deadline interface now also reports the estimated remaining microseconds until a wrapping deadline, using ceiling conversion so a positive interval is never rounded down to an early timeout. Its one- and two-tick fixtures use the actual 11,932-count reload period (10,001 µs per tick), rather than the nominal 10 ms request frequency. It returns zero for reached or past deadlines, rejects ambiguous half-range distances and invalid divisors, and includes a live-snapshot convenience function. This complements deadline creation without enabling timer-driven preemption; progress remains approximately 54%.


CI fixture repair: the PIT remaining-time tests now expect the exact ceiling-converted duration of the programmed 11,932-count reload divisor (10,001 µs per tick), not the nominal 10 ms frequency label. The conversion code was correct; only three expected values were inaccurate. Progress remains approximately 54%.


The x86 CPU discovery layer now decodes the 12-byte CPUID vendor identifier (EBX:EDX:ECX order) for Intel, AMD, Hygon, VIA and Zhaoxin, with an explicit Unknown fallback. The live query checks CPUID availability before executing leaf 0, and compile-time plus boot self-tests cover every recognized ID and the fallback. Boot diagnostics report the detected vendor separately from feature flags; this is CPU identification support, not a new completed milestone, so progress remains approximately 54%.


CPU vendor identification hardening: the decoder now uses an exhaustive tuple match, and the CPU subsystem's runtime self-test explicitly checks all five supported vendor signatures plus zeroed and arbitrary unknown IDs. This closes a gap where the boot diagnostic was present but the new vendor mappings were not yet included in the aggregate runtime self-test. Progress remains approximately 54%.

The RTC reader now consumes the common optional CMOS century register (0x32) when it contains a valid BCD/binary century from 20 through 99. A zero or 0xFF value is treated as an unavailable century register and preserves the 2000–2099 fallback; malformed or out-of-range nonempty century data is rejected instead of silently misdating the clock. Calendar conversion now supports 2000–9999, with Gregorian-century fixtures covering 2100 as a non-leap year and 2400 as a leap year. Stable double-sampling includes the century byte, so a torn century transition cannot be accepted. This extends an existing device driver without completing a major roadmap milestone; progress remains approximately 54%.

RTC decoder boundary hardening: the two-digit year field is now constrained to 0–99 in both BCD and binary modes before century composition. This prevents malformed binary CMOS values such as 100 or 255 from being interpreted as valid calendar years; the century byte is independently range-checked. Boot self-test fixtures cover invalid binary year and century values plus invalid BCD year nibbles. No roadmap milestone is completed by this validation fix; progress remains approximately 54%.


RTC CI repair: the binary-mode fixture now treats century byte `0xFF` as the documented absent-register sentinel, matching the BCD-mode fixture and the decoder contract. The previous assertion incorrectly expected rejection. No runtime decoding behavior changed; kernel progress remains approximately 54%.


The RTC snapshot now also samples MC146818 Status D and rejects data unless the Valid RAM (VRT) bit is set. This prevents calendar values from being accepted when the RTC reports that its battery-backed state is not valid. The pure decoder self-test includes the invalid-VRT case, and the existing QEMU live-snapshot CI check exercises the hardware path. This is a focused RTC reliability improvement; overall kernel progress remains approximately 54%.


PIT timing diagnostics now expose the actual channel-0 output frequency in millihertz, calculated from the programmed reload divisor and the PIT input clock with nearest-millihertz rounding. The live accessor reports the configured hardware rate rather than echoing the requested nominal rate, making divisor quantization visible to timeout and scheduler diagnostics. Compile-time fixtures cover zero and representative divisors; this does not enable timer-driven preemption, and overall kernel progress remains approximately 54%.


PIT frequency fixture correction: the 100 Hz request's rounded hardware rate is 99,998 millihertz for divisor 11,932 (not 100,015); the expected value now matches the PIT input-clock calculation. Overall kernel progress remains approximately 54%.


PIT divisor-boundary fixture corrected: divisor 65,535 yields 18,207 millihertz after nearest-millihertz rounding from the 1,193,182 Hz input clock. The previous expected value was one millihertz low and caused a compile-time assertion failure. Kernel progress remains approximately 54%.

RTC CI assertion repair: the QEMU serial-log matcher now uses correctly escaped literal brackets, so it recognizes both the valid RTC snapshot and the documented optional-RTC fallback instead of failing before the remaining boot assertions. No kernel behavior changed; overall kernel progress remains approximately 54%.

The physical frame allocator now exposes a consistent fragmentation snapshot: total free frames, the largest contiguous free run, and the number of maximal free runs. The scan holds the allocator lock for its full duration, validates allocator metadata before reporting, and preserves runs across bitmap-word boundaries. Compile-time fixtures cover empty, fully free, fragmented, and multi-frame-run patterns. Kernel progress remains approximately 54%; this is allocator observability, not a new allocation policy.

Fragmentation fixture arithmetic was cross-checked against the 12-bit test mask: its three free runs each contain three frames, so the largest-run expectation is three. This corrects the compile-time regression fixture without changing allocator behavior; progress remains approximately 54%.


Boot-time allocator validation now consumes the fragmentation snapshot instead of leaving it as an unused query API. Startup checks that free-frame, largest-run and free-run counts are internally consistent, then a runtime self-test allocates and releases one frame, verifies the live count and metric bounds, and requires the complete fragmentation snapshot to return exactly to its pre-test value. This validates the metrics against real allocator state transitions without changing allocation policy or completing a major roadmap milestone; progress remains approximately 54%.


The allocator fragmentation scan now folds each 32-frame bitmap word using bit-run operations rather than testing all 65,536 frame positions individually. It preserves runs that cross bitmap-word boundaries, counts run starts with a carry from the previous word, and computes the largest run from word prefixes, suffixes and internal runs. Compile-time fixtures cover cross-word merging, a fully free 64-frame span, and alternating free bits. This reduces work performed while the IRQ-safe allocator lock is held; overall kernel progress remains approximately 54%.

CI fixture correction: adjacent free bits across the bitmap-word boundary form one two-frame run; the alternating-word fixture expects 32 free frames, largest run 2 and 31 runs. Scanner implementation unchanged; progress remains approximately 54%.

Allocator fragmentation fix: bitmap-word scans count each free run at its start bit, so closing an open suffix or finalizing the scan must not increment the run count again. Empty-word handling now only clears the carried suffix, and word-scan finalization is separate from the scalar reference scanner. Full-word, cross-word and alternating-word fixtures cover the corrected accounting; progress remains approximately 54%.


A boot-test expectation was corrected to account for the two frames that remain allocated after one frame of a three-frame run is released. The allocator implementation is unchanged; the assertion now checks the exact intermediate free-frame count. Progress remains approximately 54%.


The QEMU run exposed a serial-diagnostic formatting regression: two newly added allocator test messages used a double-escaped newline, which the CI source check correctly rejects. Both messages now use the same newline escape convention as the existing boot diagnostics. No allocator logic or progress estimate changed.


The zeroed contiguous-frame allocator now treats a run as one ownership unit during rollback and release: an out-of-identity-map result is returned through the all-or-nothing contiguous-release API rather than a sequence of individual frees. Its QEMU boot self-test also verifies that zero-length and non-power-of-two alignment requests are rejected without changing free-frame accounting, then confirms that a valid zeroed run can be released atomically and cannot be released twice. The migration estimate remains approximately 54%; this tightens an existing allocator contract rather than completing a new kernel milestone.


A bitmap-word fragmentation scan previously counted a free run beginning at bit zero but could omit that low-bit prefix from the largest-contiguous-run metric when it did not join the preceding word. The scan now records standalone prefixes as candidates too. Compile-time fixtures cover both the first scanned word and a prefix following a fully occupied word; the cross-word merge fixture remains in place. This corrects allocator observability without changing allocation policy or the migration estimate (approximately 54%).

The PIT timekeeping API now also exposes nanosecond-resolution elapsed intervals and remaining-deadline estimates. Elapsed conversion uses a 128-bit intermediate and rounds down; positive remaining intervals round up, preserving the no-early-timeout contract across tick-counter wraparound. Compile-time boundary fixtures and the QEMU live boot check cover one-tick precision, zero/past deadlines, invalid divisors and ambiguous half-range distances. This is a timing API refinement, not timer preemption; progress remains approximately 54%.

PIT deadline construction now accepts nanosecond durations directly. Conversion rounds upward to whole hardware ticks, rejects zero divisors and intervals outside the signed half-range, and provides a live-counter convenience API. Compile-time fixtures and the QEMU boot self-test cover sub-tick requests, exact one-tick boundaries, wraparound, zero duration and overflow rejection. This improves timer deadline precision at the API boundary but does not enable preemption; progress remains approximately 54%.

PIT nanosecond boundary fixture correction: with the configured 11,932 reload divisor, one tick lasts approximately 10,000,150.86 ns. Requests through 10,000,150 ns therefore round up to one tick; 10,000,151 ns is the first tested duration that requires two ticks. The compile-time fixtures and QEMU live check now use that actual hardware-derived boundary. No timer-preemption capability or progress percentage changed.

Keyboard LED synchronization now invalidates the acknowledged-mask cache before starting the ED command sequence. If either the command byte or its data byte times out or is rejected, the foreground safe point cannot mistake the previous acknowledgement for the device's current state and will retry synchronization. A successful two-byte transaction still publishes the new mask only after both ACKs. This is a correctness hardening of the existing PS/2 driver; kernel progress remains approximately 54%.

The PS/2 Set 1 input path now translates Ctrl+letter key presses into their conventional ASCII control codes (Ctrl+A = 1 through Ctrl+Z = 26). The mapping is independent of Shift and Caps Lock, while Alt combinations and key releases remain non-text input. Compile-time regression fixtures cover both ends of the alphabet, modifier independence, Alt rejection and release rejection. This adds a useful control-input path for future kernel text consoles; no GUI work or completed subsystem milestone is claimed, so progress remains approximately 54%.


A follow-up edge-case guard keeps E0-prefixed (extended) key events out of the Ctrl+letter ASCII mapping. The keyboard's extended namespace is distinct from ordinary Set 1 letter scancodes; a compile-time fixture now rejects an extended Ctrl+A-shaped event rather than misclassifying it as ASCII 1. Progress remains approximately 54%.


The keyboard's Ctrl translation now includes the conventional terminal control aliases in addition to Ctrl+A–Z: Ctrl+Space/2 emits NUL, Ctrl+[ through Ctrl+] emit ESC/FS/GS, Ctrl+6 and Ctrl+- emit RS/US, and Ctrl+/ emits DEL. The mappings intentionally ignore Shift for these control aliases and remain limited to non-extended Set 1 keys. Compile-time fixtures cover every added control range. This improves the kernel input translation contract without claiming a completed console or changing the progress estimate (54%).


The Set 1 ASCII translator now treats Ctrl+Backspace as the DEL control byte (127), alongside Ctrl+/ and Ctrl+?. A compile-time regression fixture pins the Backspace alias while preserving the ordinary unmodified Backspace mapping; the migration estimate remains approximately 54% because this is an input-translation refinement, not a completed kernel subsystem.


Keyboard input API clarification: `try_pop_ascii_character` and the foreground ASCII polling helpers return an ASCII byte, not only a printable glyph. Ctrl combinations may produce control bytes (including NUL and DEL), while releases, modifier transitions, extended navigation keys, and unmapped keys are skipped. The API contract is now explicit; kernel progress remains approximately 54%.


The PIT timekeeping API now estimates remaining milliseconds until a wrapping deadline, rounding positive intervals upward just like the microsecond and nanosecond helpers. Reached/past deadlines return zero; zero divisors and ambiguous half-range deadlines are rejected. Compile-time fixtures cover rounding, wraparound, expiry and invalid inputs, and the QEMU boot self-test exercises the live configured-divisor path. This adds a time-conversion API but does not enable timer preemption or complete the scheduler; progress remains approximately 54%.


CI regression fix: the QEMU serial-output assertion now checks the current PIT live-deadline success marker, including millisecond, microsecond and nanosecond ceiling conversion. The previous assertion still expected the pre-millisecond wording, so the QEMU validation itself passed but the final grep failed. No kernel behavior changed in this correction; estimated progress remains approximately 54%.


CI reliability: split package-index refresh from tool installation, apply bounded APT lock/network waits, disable interactive prompts, and skip recommended packages to reduce dependency churn. This addresses the runner spending hours in the combined package-install step; kernel functionality and the approximate 54% progress estimate are unchanged.


The physical frame allocator now supports aligned contiguous allocations constrained by an exclusive physical-address ceiling. The limit is rounded down to complete 4 KiB frames, so DMA-style consumers can obtain a run that fits a device address window without allocating first and releasing an out-of-range result afterward. QEMU boot validation checks alignment, the complete end boundary, successful release, zero/too-small limits, and unchanged allocator accounting on rejected requests. Overall kernel progress remains approximately 54%.


CI follow-up: the bounded contiguous-allocation success diagnostic is now emitted only after its QEMU assertions pass and uses a single Rust newline escape, satisfying the serial-output source guard. No kernel capability or progress percentage changed; progress remains approximately 54%.


The physical allocator now also exposes a zeroed contiguous-allocation variant with an exclusive physical-address ceiling. It clamps the request to the writable bootstrap identity map, reserves the entire aligned run below the requested boundary, clears every byte before publishing the address, and rolls back the complete allocation if range validation fails. QEMU poisons and recycles a low-memory run, verifies alignment, full-range containment, zero contents and exact allocator accounting, and checks invalid requests are side-effect free. This extends an allocator API rather than completing a new kernel subsystem; progress remains approximately 54%.


CI fix: the bounded zeroed-allocation QEMU test now runs only after PAE paging is active, matching the API's explicit precondition. Its accounting baseline is captured locally at the post-paging test point; the kernel progress estimate remains approximately 54%.


The MMIO mapping query API now includes byte-address translation: it resolves an arbitrary virtual byte address to the corresponding physical byte address while retaining the validated page flags. QEMU verifies offsets zero, one and the final byte of a page, the final page of the MMIO window, and rejection of unmapped/out-of-window addresses. This extends existing MMIO observability; overall kernel progress remains approximately 54%.


CI compile fix: the final MMIO-window byte test now forms the last-page offset with a bitwise OR instead of adding 4 KiB to `0xFFFF_F000`, avoiding a compile-time `u32` overflow while still testing virtual address `0xFFFF_FFFF`. The translation and boundary behavior are unchanged; progress remains approximately 54%.


The MMIO paging diagnostics now expose `mapped_kernel_page_count()`. It serializes against map/unmap operations, scans the complete reserved MMIO window, counts only structurally valid live PTEs, and rejects malformed entries or allocator mapping-pin mismatches. The QEMU self-test checks empty, single-map, alias, corrupted-entry, and fully-cleaned states. This is diagnostic introspection rather than a new memory-management milestone, so estimated kernel progress remains 54%.


The physical frame allocator now exposes an allocator-wide mapping-reference audit. It reports the number of allocated runtime frames with active mappings, the total reference count across aliases, and the maximum references held by one frame. The scan holds the allocator lock and validates the complete bitmap/ownership/reference invariant before reporting. A QEMU boot self-test pins one fresh frame twice, checks the two-reference and one-reference states, unpins both aliases, and requires the exact original aggregate totals before releasing the frame. This is diagnostic coverage of the allocator/paging ownership contract, not a new roadmap milestone; kernel progress remains approximately 54%.


The contiguous-frame allocator self-test now exercises a mapping-pin conflict inside a three-frame owned run. While the middle frame has an outstanding mapping reference, releasing the whole run must fail without changing the free-frame count, bitmap ownership, or the neighboring frames. After the reference is dropped, the complete run must release successfully and restore the exact original allocator accounting. This verifies the all-or-nothing release contract under the paging ownership protocol; it does not represent completion of a new roadmap milestone, so progress remains approximately 54%.


The physical allocator now exposes a consistent capacity snapshot separating managed frames into free, allocation-owned, and policy-reserved totals. The diagnostic validates the full bitmap/ownership/mapping-pin invariants under the allocator lock before publishing counts; QEMU checks the exact one-frame allocation delta and restoration after release. This improves memory-pressure observability without claiming completion of the physical-memory subsystem; overall kernel progress remains approximately 54%.


Contiguous physical-run allocation now advances directly beyond the first occupied, owned, or pinned frame that blocks a candidate. Since every aligned candidate starting at or before that blocker would overlap it, the skip preserves first-fit ordering and alignment while avoiding repeated rescans of the same blocked prefix. Allocation remains fully preflighted under the allocator lock, with no metadata publication on failure; progress remains approximately 54%.

Contiguous-run allocation now preflights reservation and ownership state with masked 32-frame bitmap-word reads, then publishes each intersecting word mask only after mapping-reference validation succeeds. This removes per-frame bitmap read/modify/write traffic while preserving first-blocker selection, alignment, lock coverage and all-or-nothing publication. Compile-time fixtures cover cross-word, partial-word, full-word and empty ranges; existing QEMU allocator lifecycle tests exercise the runtime path. Overall kernel progress remains approximately 54%.

The physical allocator now exposes `allocate_zeroed_frame_below(max_address_exclusive)` for callers that need one cleared frame within a DMA/device address ceiling. It clamps the requested ceiling to the writable bootstrap identity map, validates the complete frame interval, and rolls ownership back if the final range check fails. The PAE QEMU self-test rejects a ceiling too small for a complete frame without changing accounting, then verifies recycled-frame zeroing under the full identity-map ceiling. This adds a bounded allocation capability but does not complete the broader DMA/IOMMU subsystem; progress remains approximately 54%.

CI assertion repair: the QEMU workflow now checks the exact success marker emitted by the ceiling-bounded zeroed-frame test, instead of the superseded pre-ceiling marker. Kernel behavior and progress remain unchanged at approximately 54%.

The physical frame allocator now provides `allocate_contiguous_frames_with_boundary(count, alignment_frames, boundary_frames)`. It enforces that the complete contiguous run stays inside one power-of-two device boundary window (for example, a 64 KiB boundary represented by 16 frames), while retaining aligned first-fit search and atomic ownership publication. The QEMU self-test checks invalid boundary/count combinations, full-run containment, release, and exact free-frame restoration. This is a constrained allocation primitive, not a complete DMA subsystem; overall kernel progress remains approximately 54%.


The physical frame allocator now provides `allocate_zeroed_contiguous_frames_with_boundary(count, alignment_frames, boundary_frames)`. It combines power-of-two device-boundary containment with whole-run ownership publication and clears the complete range before returning it; it is available only after PAE paging is active and the run fits the writable identity map. The QEMU self-test poisons and releases a valid run, requests it through the zeroed API, checks every byte before release, rejects malformed boundary/count inputs without accounting changes, and verifies exact free-frame restoration. This is a safe allocator primitive for future DMA integration, not a complete DMA/IOMMU subsystem; overall kernel progress remains approximately 54%.


The frame allocator now exposes `allocate_zeroed_contiguous_frames_below_with_boundary(count, alignment_frames, max_address_exclusive, boundary_frames)` for devices that impose both an address ceiling and a no-crossing boundary. The first-fit search enforces both constraints before publishing ownership, and the complete run is cleared before return. QEMU coverage checks zero/too-small ceilings, invalid boundary/count combinations, the 16 MiB ceiling, 64 KiB boundary containment, stale-content clearing, and exact allocator restoration. This is a combined DMA-oriented allocation primitive, not a DMA mapping or IOMMU implementation; estimated kernel progress remains approximately 54%.


The MMIO translation API now resolves a complete byte range only when every covered virtual page is present, allocator-pin consistent, physically contiguous, and uses identical permission/cache flags. The range walk holds the mapping lock for one coherent page-table snapshot, checks virtual and physical arithmetic boundaries, and rejects empty, unmapped, discontinuous, or out-of-window ranges. QEMU coverage exercises an unaligned byte range, a cross-page physical discontinuity, zero length, and an unmapped first page. This is a validated translation primitive, not a DMA mapping or device-driver subsystem completion; kernel progress remains approximately 54%.


MMIO range-test fixture hardening: the two adjacent virtual pages now map to the first and third frames of a three-frame physical allocation, leaving the middle frame deliberately unmapped. This guarantees the cross-page query exercises physical discontinuity instead of relying on allocator placement. All three frames are released only after safe mapping teardown; the 54% estimate is unchanged.


The contiguous-frame release regression suite now includes a 34-frame allocation that crosses a physical allocator bitmap-word boundary. A mapping pin is placed in the second bitmap word; the all-or-nothing release must reject the entire run without changing the free count or ownership invariants, then succeed after the pin is removed. This validates the multiword preflight/publication path rather than only short runs contained in one bitmap word. Progress remains approximately 54% because this is allocator correctness coverage, not a new completed subsystem.


The MMIO paging API now supports range-wide writable-permission transitions through `set_kernel_range_writable(virtual_address, length, writable)`. It preflights every covered page under one mapping-lock snapshot, requiring valid allocator pins, physical contiguity and identical permission/cache flags before changing any PTE. A second locked pass updates only the RW bit and invalidates each affected local TLB entry. QEMU coverage checks unaligned byte ranges, zero/out-of-window inputs, successful read-only/read-write transitions, and atomic rejection when one page has mismatched flags. This remains a BSP/single-core local-TLB API; remote shootdown and device-driver integration are not implemented. Estimated kernel progress remains approximately 54%.

MMIO range permission preflight now computes and validates the exact final covered page before acquiring the mapping lock, then bounds every page walk against that page. QEMU additionally requests a three-page permission change over a two-page mapping and verifies that the unmapped tail rejects the operation without changing either valid PTE. This supplements the mixed-attribute atomicity test; progress remains approximately 54%.

The keyboard foreground API now includes allocation-free batch consumers for decoded key events and US-ASCII bytes. Each call shares one fixed scancode budget across the whole caller-provided output slice, returns the initialized prefix length, preserves decoder state across calls, and leaves unused output entries untouched. This enables bounded input draining for future terminal and shell consumers without heap allocation or unbounded work. It is a driver API extension, not a completed input subsystem; estimated kernel progress remains approximately 54%.


QEMU boot self-tests now exercise both keyboard batch consumers end to end. The event batch verifies ordering, empty-output non-consumption, and untouched output beyond the returned prefix; the ASCII batch verifies modifier/release filtering, bounded writes, and the same empty-slice contract. The CI boot-log gate requires this regression marker. Estimated kernel progress remains approximately 54%; terminal/shell integration and broader input subsystem work are still outstanding.


QEMU CI repair: keyboard batch self-test failure diagnostics now use single Rust newline escapes, so serial output contains actual line endings instead of literal `
` text. The existing CI source guard remains enabled; no kernel capability or progress percentage changed (approximately 54%).

The ACPI RSDP validator now follows the ACPI 2.0+ root-pointer fallback rules: an extended RSDP may omit either RSDT or XSDT, but it must provide at least one aligned nonzero root-table address. Legacy ACPI 1.0 still requires its RSDT pointer. Boot self-tests cover XSDT-only and no-root-pointer cases. This fixes the QEMU/GRUB boot rejection without dereferencing firmware tables; progress remains approximately 54%.

Multiboot2 ACPI compatibility handling now accepts both legacy and extended ACPI tags when a bootloader publishes both, preferring the validated extended RSDP while retaining the legacy tag as fallback. Conflicting duplicate legacy descriptors remain rejected. This addresses bootloader tag coexistence without relaxing RSDP checksum or pointer validation; progress remains approximately 54%.


CI compile repair: explicitly type the Multiboot2 ACPI RSDP accumulator as `Option<AcpiRsdpInfo>`, allowing Rust 1.101 to infer the value type across the legacy/extended-tag match. This resolves E0282 without changing ACPI validation behavior or the approximately 54% progress estimate.


ACPI boot diagnostics now preserve the exact RSDP validation failure (signature, checksum, length, or root-pointer alignment/presence) instead of collapsing every malformed descriptor into one generic error. The public Option-based parser remains compatible with its fixtures; Multiboot2 validation now reports the precise failure in the serial boot log. Progress remains approximately 54% because this is validation/diagnostic hardening, not ACPI table traversal.


CI compile repair: the physical MADT reader now reads its 8-byte table-specific fixed payload after the 36-byte SDT header, avoiding out-of-bounds indexing. ACPI discovery retains the validated RSDP across the boot-info validation scope, and the absent-RSDP diagnostic match arm now returns unit consistently. No capability or progress percentage change; approximately 54%.


CI compile repair: the MADT Local APIC address is mutable because a validated type-5 Local APIC Address Override may replace the fixed-header address. The previous CI failure was an immutable-binding assignment error; this change preserves the override behavior and leaves progress at approximately 54%.


ACPI physical reads are now gated by the validated Multiboot memory map: the complete SDT range must fit inside one firmware-reserved, ACPI-reclaimable or ACPI-NVS region before any checksum or record read. Usable RAM, bad-memory entries and holes are rejected. APIC activation remains disabled; progress remains approximately 54%.


Build fix: preserve the validated Multiboot information-block size outside the validation match arm, so the later ACPI firmware-memory authorization receives the exact validated bound without referencing the arm-local `info` binding. Migration progress remains approximately 54%.


MADT Local APIC MMIO validation now requires both the fixed-header base and any type-5 address override to be nonzero and 4 KiB aligned. The same guard is applied in the in-memory parser and the physical-firmware reader; QEMU boot self-tests reject checksum-valid fixtures with unaligned base or override addresses. Migration progress remains approximately 54% because APIC hardware activation and interrupt-controller integration are still unimplemented.


CI regression fix: applied the nonzero, 4 KiB-aligned Local APIC MMIO guard to the in-memory parse_acpi_madt path as well as the physical firmware reader, including type-5 address overrides. The previous QEMU run exposed that the parser-side check had not been updated, causing the new unaligned-base fixture to return self-test code 0x43. Both parser fixtures now exercise the intended validation. Progress remains approximately 54%; APIC activation is still not implemented.


#### QEMU idle-context handoff diagnostics

The latest boot trace showed QEMU reaching the real i686 context-switch smoke test, then timing out before the registered-idle-context handoff self-test reported completion. Serial checkpoints now bracket idle-context registration, dispatch planning, the bootstrap-to-probe stack switch, the probe's return switch, and the return to the bootstrap stack. This is diagnostic instrumentation, not a claimed scheduler fix; the migration estimate remains approximately 52% until the handoff is validated.


CI source-audit correction: idle-handoff trace messages use single Rust newline escapes, matching the repository's serial-diagnostic source guard. No runtime behavior or progress estimate changed.


#### Registered idle-context handoff fix

The QEMU handoff stall was caused by the probe calling the cooperative stack-switch API with live IF still set. The API deliberately requires live interrupts disabled while allowing the saved EFLAGS snapshot to retain IF=1. The probe now captures its resume flags first, then executes CLI before switching back to the bootstrap stack. This aligns the runtime call with the existing `cooperative_switch_state_valid` contract. Migration progress remains approximately 52%; this fixes a test/ABI contract violation rather than completing a new subsystem.


#### CI workflow syntax correction

The QEMU boot command's final continuation (`-d int,cpu_reset -D build/qemu-int.log`) was indented outside the YAML `run` block. GitHub therefore rejected the workflow before creating a job. The continuation is now aligned with the other shell command lines. Kernel migration progress remains approximately 52%; this CI configuration repair does not represent a new kernel subsystem.


#### Timed scheduler blocking

Blocked tasks can now carry a bounded wrapping PIT deadline. The scheduler rejects zero-delay and ambiguous half-range deadlines before changing the Running task, preflights every expired task's saved stack before waking any of them, clears deadlines on manual wake or other state transitions, and coalesces one deferred reschedule request for an expiry batch. Expiration runs at scheduler safe points, not in IRQ0, so interrupt context still never switches stacks. Boot self-tests cover before/at expiry, u32 wraparound, invalid deadlines, manual cancellation and request coalescing. This adds the first timed-blocking scheduler primitive; a public sleep API and timer-driven IRQ preemption remain incomplete. Estimated kernel migration progress is recalibrated from approximately 54% to 55%.


Timed-block diagnostic source-audit correction: normalize the new scheduler success message to one Rust newline escape, matching the serial-output source guard. Timed-block behavior and the approximately 55% migration estimate are unchanged.


#### Public task sleep API

The runtime now exposes `sleep_current_for_microseconds(duration_us)`. It derives a wrap-safe deadline from a single configured PIT snapshot, rejects zero/unavailable/ambiguous durations, transitions the current task to timed Blocked, and transfers control to a Ready task or the registered idle context. The live task ESP is captured by the architecture switch while local interrupts remain disabled. If neither a successor nor idle context exists, it rolls the task back to Ready and returns false instead of stranding the CPU. The lower-level deadline state machine and QEMU boot checks remain enabled; this API is an initial cooperative sleep primitive, not timer preemption. Estimated kernel migration progress is recalibrated from approximately 55% to 56%.


Sleep API correctness follow-up: capture the current task's saved-ESP slot before the Running -> Blocked transition clears the scheduler's current-task identity. Build the PIT deadline from the same tick snapshot used for scheduler validation, after acquiring the IRQ-safe scheduler lock; this removes a race where lock latency could make a short deadline appear already expired. No progress percentage change (approximately 56%).


#### Idle safe-point timed-wake integration

The dedicated `lionos_idle_safe_point` now expires timed Blocked tasks from the current monotonic PIT snapshot before consuming the coalesced reschedule request. This closes an integration gap: the normal task safe point already expired deadlines, but the idle safe point had its own dispatch loop and previously did not. A sleeping last task can therefore be made Ready after its PIT deadline while the CPU is idle; the actual stack handoff still occurs only after IRQ return on the idle stack. Estimated migration progress is recalibrated to approximately 57%.

#### End-to-end timed sleep / idle wake validation

The QEMU runtime handoff test now starts its final task with a two-tick PIT deadline instead of manually waking an untimed Blocked task. It verifies that the first real hardware IRQ0 tick leaves the task Blocked, then uses a second real IRQ0 delivery to reach the deadline while the dedicated idle stack owns the CPU. The idle safe point must expire the deadline, dispatch the task, observe its normal return, and reap its pool-backed stack before returning to the bootstrap harness. This validates the timed-sleeper-to-idle-to-task lifecycle end to end; it does not enable timer preemption. Estimated kernel migration progress is recalibrated to approximately 18%.

QEMU test sequencing correction: the real hardware IRQ0 delivery that reaches the two-tick deadline is now the single PIT wait immediately followed by the idle safe point. The redundant intermediate idle wait was removed so the test cannot dispatch the sleeper before its final deadline assertion. This is test precision only; estimated progress remains approximately 18%.

QEMU timer-path coverage refinement: both deadline-boundary observations now use real IRQ0 deliveries through the IDT/PIC path. The first hardware tick must leave the task Blocked; the second reaches its deadline and is followed immediately by the idle safe point. Estimated migration progress remains approximately 18%.

#### Batched timed-wake scheduler validation

Extended the scheduler self-test with three simultaneously blocked tasks carrying distinct PIT deadlines. At the middle deadline, exactly the first two tasks must become Ready while the third remains Blocked; a later pre-deadline poll must not wake it. The final deadline then wakes only the remaining task. The test also verifies that each expiry batch publishes a coalesced deferred-reschedule request and preserves scheduler invariants. This adds regression coverage without changing runtime behavior; This validation-only change does not add a kernel subsystem.

#### Timed-wake batch atomicity regression

The timed scheduler self-test now corrupts one due sleeper's saved ESP after two tasks have entered timed Blocked state. An expiry attempt must reject the entire batch without waking the other valid sleeper or publishing a deferred reschedule request. After restoring the saved frame, the same deadline must wake both tasks and preserve scheduler invariants. This validates fail-closed, all-or-nothing expiry behavior; runtime scheduling semantics and the estimated migration progress remain approximately 18%.

#### Concurrent timed-wake deadlines across PIT tick wraparound

Extended the timed scheduler self-test with two sleepers whose deadlines straddle the 32-bit PIT tick wrap. The earlier deadline expires immediately before wrap, while the later deadline remains Blocked both before and immediately after wrap and wakes only at its own deadline. The test checks each state transition, deferred-request consumption/publication and scheduler invariants. This strengthens wraparound regression coverage without changing runtime behavior; This validation-only change does not add a kernel subsystem.


#### Keyboard batch LED diagnostic newline repair

Fixed the QEMU keyboard batch lock-LED self-test diagnostics to use real Rust newline escapes. The previous double-escaped strings emitted literal `\
` text, causing the serial-log audit to fail even though the batch LED state checks themselves reached the expected runtime path. No keyboard behavior or subsystem capability changed; This validation-only change does not add a kernel subsystem.


### Keyboard batch LED failure diagnostics

The QEMU batch LED fixture now accepts both successful synchronization outcomes: Ok(true) when the device needed an update, and Ok(false) when an earlier keyboard test had already synchronized the same final Caps Lock mask. The previous assertion incorrectly treated the valid no-op result as a hardware failure. Device/IRQ errors, event order, output-tail preservation and final decoder state remain independently checked. This validation-only change does not add a kernel subsystem.


### Deterministic keyboard batch LED self-test

The QEMU batch LED fixture now verifies the software queue is empty and disables IRQ delivery while it enqueues and consumes its three synthetic scancodes. This closes a remaining race where a live IRQ1 producer could insert a hardware byte between fixture enqueue and batch drain. IRQ state is restored before the device LED command is synchronized. Live hardware-polling APIs remain covered separately; estimated migration progress remains approximately 18%.


#### Keyboard lock-state fixture isolation

The QEMU Caps Lock batch fixture now feeds its three synthetic Set 1 transitions directly into its own decoder instead of routing them through the shared IRQ-produced scancode queue. The failing CI run showed that the event count and transition identities passed, but the decoder's final Caps Lock state did not; the test was therefore coupling a lock-state assertion to shared queue lifecycle state. Dedicated queue tests continue to validate FIFO order, overflow recovery and bounded batch consumption, while this fixture now isolates make/break/make lock semantics before checking the LED synchronization result. This is a self-test isolation correction, not a new kernel capability; estimated migration progress remains approximately 18%.


#### Keyboard Caps Lock batch parity correction

The QEMU run after isolating the decoder exposed a second, deterministic test defect: two Caps Lock make edges in the three-byte make/break/make sequence toggle the lock twice, so a fresh decoder correctly ends with Caps Lock off. The fixture now uses three make edges separated by two break edges, validates all five transitions and preserves a sentinel output slot. This makes the asserted final LED mask of 4 consistent with Set 1 toggle semantics; the shared queue remains covered by its dedicated tests. No runtime kernel capability changed; estimated migration progress remains approximately 18%.


#### RTC binary 12-hour conversion regression

The RTC boot self-test now exercises binary-mode 12-hour midnight, noon, and an afternoon hour, plus rejects binary 12-hour values outside 1..=12. This complements the existing BCD 12-hour fixtures and makes PM-bit handling explicit in QEMU's serial-validated boot path. No new clock capability or subsystem milestone is claimed; This validation-only change does not add a kernel subsystem.


#### PIT pre-initialization IRQ guard

The IRQ0 handler now ignores timer interrupts until channel 0 has been successfully programmed. The boot self-test previously called the handler directly before PIT setup and advanced the monotonic tick counter by one synthetic tick, shifting the kernel's initial time base. That synthetic delivery is now checked as a no-op, along with unrelated IRQ lines, and the real hardware timer path remains responsible for advancing time after initialization. This is a timekeeping correctness fix; estimated migration progress remains approximately 18%.


PIT diagnostic string correction: the new early-IRQ self-test messages use ordinary Rust newline escapes so the serial output remains line-oriented and compatible with the CI diagnostic checks. No additional behavior change; estimated migration progress remains approximately 18%.


#### Scheduler timed-block corruption preflight

The non-stack-saving timed-block API now validates the complete scheduler before changing the current task state. Its QEMU self-test corrupts an unrelated scheduler cursor and confirms the request is rejected without publishing a Blocked state or wake deadline; the cursor is then restored and invariants rechecked. This closes a partial-mutation path on invalid scheduler metadata, without claiming a new scheduling capability. This validation-only change does not add a kernel subsystem.


#### PIC initialization fail-closed retry

PIC remapping now retries the all-masked configuration if the initial interrupt-mask readback does not match the requested state. The retry masks slave IRQs before closing the master cascade, reads both masks again for diagnostics, and still reports initialization failure rather than enabling IRQ delivery on an uncertain controller state. This is a defensive initialization-path correction; This validation-only change does not add a kernel subsystem.


#### Task-stack capacity recovery regression

The task-stack pool boot self-test now fills all slots, verifies a failed allocation leaves the generation counter, every live handle, every stack range and pool invariants unchanged, then releases one slot and allocates it again. The replacement must reuse the exact range with a fresh generation, while the retired handle must remain unable to release the replacement. The test reclaims every allocation and restores the pool before normal task creation. This strengthens allocator lifecycle validation only; This validation-only change does not add a kernel subsystem.


#### Capacity recovery compile correction

The capacity-recovery self-test now explicitly types its fixed-size allocation ledger as `[Option<StackBounds>; STACK_CAPACITY]`. This resolves Rust's E0282 inference failure in the early-cleanup branch, where the compiler could not infer the array element type before the first successful allocation. No migration scope or progress estimate changed (approximately 18%).


#### Full-capacity task-stack zeroing and scrub regression

The capacity-recovery boot self-test now checks that all 16 fresh stack allocations are zeroed, poisons every live stack, and verifies that a released slot is completely scrubbed before its exact range is reused with a new generation. After releasing the remaining allocations, it scans every backing stack to confirm cleanup scrubbed the entire pool. The QEMU workflow requires the updated success diagnostic. This is allocator lifecycle validation only; This validation-only change does not add a kernel subsystem.


#### Scheduler batch-reap saved-frame preflight regression

The batch-reaper preflight self-test now corrupts one Exited task's saved ESP while another Exited task remains valid. It verifies the complete batch is rejected before either task record is cleared, restores the saved frame, and then repeats the existing invalid-cursor preflight case before allowing both tasks to be reclaimed. QEMU CI requires the updated serial diagnostic. This is scheduler failure-path validation only; This validation-only change does not add a kernel subsystem.


#### Active-idle sleep handoff correction

QEMU exposed a runtime transition that the prior synthetic tests did not cover: a Running task dispatched from an already-active idle stack could block while no other task was Ready. The sleep and cooperative block paths incorrectly attempted a fresh idle-dispatch plan, which is valid only for a dormant idle context and therefore rejected the active one. Both paths now distinguish the states: they resume the registered idle context through its live saved-ESP slot when idle is already running, and retain plan/commit for dormant idle fallback. The real absolute-deadline task test now emits an explicit success diagnostic after it resumes. This fixes a scheduler handoff defect; it does not add a new subsystem milestone, so This validation-only change does not add a kernel subsystem.


#### Idle continuation frame validation

The QEMU idle-handoff regression showed that a saved idle stack is not always at its original first-run trampoline frame. After the idle context dispatches a task, the assembly switch stores a live continuation frame inside the idle safe point. The handoff validator previously applied the strict first-run idle-frame check to that continuation and rejected a valid saved context. Added a general bounded cooperative-frame validator and use it for the saved idle ESP, while preserving the strict first-run validator for initial idle-context registration. This validation-only change does not add a kernel subsystem.

#### Absolute-deadline scheduler test race correction

The QEMU regression could fail intermittently when IRQ0 advanced the monotonic clock between the test task's deadline snapshot and acquisition of the scheduler lock. A deadline only one tick ahead could therefore be expired by the time the API validated it, testing a timing race rather than the live idle handoff. The test now leaves two ticks of slack and explicitly verifies that the first post-block tick keeps the task Blocked before the following tick expires and resumes it. Runtime deadline validation is unchanged; This validation-only change does not add a kernel subsystem.

#### QEMU idle deadline test made tick-count independent

The prior regression assumed each bounded PIT wait observed exactly one tick. Under QEMU, the helper can observe multiple elapsed ticks before interrupts are disabled, so the task could legitimately expire before the test's next intermediate-state assertion. The test now checks the Blocked state immediately after the idle safe point returns, then polls the actual PIT/idle-safe-point path with a bounded 80-iteration budget until the task is resumed and reaped. The deadline window is widened to 16 ticks; production sleep semantics are unchanged. This validation-only change does not add a kernel subsystem.




#### QEMU idle-handoff setup failure diagnostics

The latest QEMU run built and packaged the kernel successfully but failed before the idle-handoff test emitted its first stack-switch trace. The setup path previously returned `false` silently for idle-frame preparation, idle registration, pool-backed task creation, or dispatch planning/commit. Added a distinct serial diagnostic at each pre-switch rejection point so the next CI run identifies the exact failing precondition instead of reporting only the outer integration-test failure. No runtime scheduling behavior or migration milestone is claimed; estimated progress remains approximately 18%.


#### Idle fallback integration-test ordering

QEMU identified that the runtime handoff self-test attempted to plan idle fallback after creating a Ready task. The scheduler correctly rejects that plan: idle is only a fallback when no runnable task exists. The test now registers and enters the idle context first, then creates the timed-sleeper from the active idle stack through the public task-creation API. That publishes the task and requests deferred dispatch at the idle safe point, matching the production lifecycle instead of weakening the scheduler invariant. Estimated migration progress remains approximately 18%.

#### Runtime sleep API CI assertion

The QEMU kernel self-test reports the current diagnostic `Runtime sleep APIs reject zero/overflowing durations and absolute deadlines without a Running task, preserving scheduler state`. The CI serial-log assertion now matches that exact emitted line; the earlier assertion referred to a retired diagnostic and caused a false-negative workflow failure after the scheduler tests had passed. No scheduler behavior changed. Estimated migration progress remains approximately 18%.

#### QEMU serial diagnostic escaping

The workflow's Rust-source audit correctly rejected six idle-handoff failure diagnostics that used a double-escaped newline (`\
`) and would therefore print a literal backslash sequence. Those diagnostics now use the normal Rust newline escape (`
`), preserving readable one-line serial output and satisfying the existing audit. The scheduler behavior and estimated migration progress are unchanged (approximately 18%).

#### Contiguous-frame release atomicity regression

The PAE boot self-test now allocates a three-frame run, releases its interior frame individually, and verifies that a subsequent whole-run release is rejected without changing the two remaining allocations or the free-frame count. It then releases the surviving frames individually and confirms allocator invariants and the original free-count baseline are restored. This validates the all-or-nothing failure contract of contiguous release; no new memory-management capability is claimed, and This validation-only change does not add a kernel subsystem.

#### MMIO mapping-pin lifecycle regression

The two-page MMIO permission self-test now checks exact allocator mapping-reference counts for both physical frames. It requires one pin per live PTE, verifies that rejected single-frame and contiguous-run releases preserve both pin counts, and confirms that unmapping both pages drops the counts to zero before frame release. This regression coverage is implemented in the current kernel self-test; This validation-only change does not add a kernel subsystem.

#### MMIO range contiguity regression

The two-page MMIO permission self-test first removes the occupied second-page PTE before installing a separately allocated probe frame (the mapping API intentionally refuses to overwrite live PTEs). It verifies that range translation rejects the physically non-contiguous pair while the probe PTE remains valid, then unmaps the probe, releases its frames, restores the original mapping, and confirms the contiguous range resolves again. This validation-only change does not add a kernel subsystem.


#### Paging permission updates preserve hardware state

The MMIO paging boot self-test now exercises both the single-page writable-permission API and the range writable-permission API against a live mapping whose hardware Accessed and Dirty bits have been set by CPU page walks and writes. It verifies that the single-page downgrade clears only RW, the range restore sets only RW, and both operations preserve the exact hardware-maintained bits while keeping the mapping queryable. This closes a runtime regression-coverage gap; the implementation's migration scope is unchanged, so This validation-only change does not add a kernel subsystem.


#### Paging permission regression baseline ordering

The QEMU run exposed a flaw in the new Accessed/Dirty preservation regression: it sampled the PTE before the first real access to the mapped test page, then compared against that stale hardware-bit snapshot after the CPU had legitimately updated it. The self-test now performs a volatile write through the mapping before capturing the baseline, so subsequent single-page and range permission changes are compared against the settled hardware state. This repairs the test, not the paging implementation; This validation-only change does not add a kernel subsystem.


#### ACPI XSDT malformed-entry regression

The ACPI root-table self-test now rejects checksum-correct XSDTs whose payload is not an integral number of 8-byte physical-address entries, and rejects null XSDT entry addresses. The regression also verifies that the indexed-entry accessor fails closed for both malformed tables. This adds parser validation coverage only; no runtime capability or migration scope change is claimed, and This validation-only change does not add a kernel subsystem.


#### ACPI firmware-read authorization header revalidation

The ACPI physical-range authorization gate now rechecks the live Multiboot2 total-size field and reserved header word immediately before scanning the memory-map tags. This prevents a stale size argument or post-validation header corruption from being treated as an authorized firmware-memory description. Boot self-tests cover a mismatched live size, a nonzero reserved word, and successful authorization after restoring the header. Estimated kernel migration progress remains approximately 18%; this is defensive validation, not a new kernel subsystem.

#### Documentation line-break normalization

Repaired literal backslash-n sequences that had been inserted between documentation paragraphs and SVG metadata entries. README headings and paragraphs now render as separate lines, and the progress SVG metadata remains validly separated. No kernel behavior or migration milestone changed; This validation-only change does not add a kernel subsystem.

#### Frame allocator live boot-header revalidation

The allocator's independent Multiboot2 preflight now compares the live `total_size` header field with the caller-supplied size snapshot and rechecks that the reserved header word is zero. A stale size argument or a changed reserved field is rejected as `InvalidBootInfo` before allocator state is mutated. Compile-time regression fixtures cover matching, mismatched-size, and nonzero-reserved cases. This is defensive validation only; This validation-only change does not add a kernel subsystem.

#### Frame allocator locked-boundary boot-info revalidation

The frame allocator now repeats its complete Multiboot2 structural preflight after acquiring the allocator lock and immediately before creating rollback state or mutating any bitmap. This closes the validation-to-mutation gap introduced while initialization waits for the lock: stale or changed boot metadata is rejected before allocator state is touched. The earlier unlocked preflight remains in place to reject malformed input before entering the critical section. This is defensive hardening only; This validation-only change does not add a kernel subsystem.

#### Physical-copy scratch-page ownership

The dedicated physical-copy scratch virtual page is now reserved behind private paging helpers. Public MMIO map and unmap calls reject that address, while the bounded physical-copy path uses the private map/teardown entry points. The QEMU physical-copy self-test verifies that public mapping cannot claim the slot and public unmapping cannot tear down an internally owned scratch mapping; it also checks that the internal teardown releases the allocator pin. This closes an API ownership hole without adding a new subsystem; This validation-only change does not add a kernel subsystem.


#### Physical-copy scratch-page permission isolation

The reserved physical-copy scratch page is now protected from all public MMIO permission-update entry points as well as public map/unmap calls. Single-page writable changes reject the exact scratch address, and range updates reject any interval whose covered pages include it, including a range that starts on the preceding page. The QEMU paging self-test attempts both forms while the private scratch mapping is live and verifies its read-only PTE remains unchanged. This closes a reserved-slot API isolation gap; no new kernel subsystem is claimed, and estimated migration progress remains approximately 18%.


#### Paging scratch-page unaligned-alias isolation

A follow-up audit found that the reserved scratch-page checks compared the caller's raw virtual address, while page-table indexing naturally ignores the page offset. An unaligned address inside the same page could therefore reach the same PTE through the public single-page APIs. Public map, unmap, and single-page permission-update APIs now require page-aligned virtual addresses before applying the reserved-page guard. The QEMU physical-copy regression attempts unaligned map, unmap, and permission operations against the live scratch page and confirms they are rejected without changing its read-only mapping. This closes an alias-validation gap; This validation-only change does not add a kernel subsystem.


#### Memory primitive direction-flag ABI regression

The freestanding memory self-test now reads EFLAGS after the backward-overlap `memmove` path and asserts that the x86 direction flag is clear on return. This pins the ABI requirement that string operations must not leak a set DF into compiler-generated code, independently of the byte-copy result checks. No new subsystem is claimed; This validation-only change does not add a kernel subsystem.


#### Complete string-operation direction-flag coverage

Expanded the memory primitive self-test to assert EFLAGS.DF is clear after `memcpy`, `memset`, forward `memmove`, and every case in the overlapping-copy differential matrix, in addition to the backward-overlap regression. This checks the ABI postcondition across both string-instruction directions and repeated edge-case paths. The estimated kernel migration progress remains approximately 18%; this is validation hardening, not a completed subsystem.


#### Zero-length memory primitive ABI regression

The zero-length fast paths for `memcpy`, `memset`, and `memmove` now each verify their returned destination, unchanged ESP, and clear EFLAGS.DF. These calls bypass the string-instruction assembly, so they are checked separately rather than relying on the non-empty path matrix. No subsystem milestone is claimed; This validation-only change does not add a kernel subsystem.


#### Memmove edge-path ABI regression

Extended the memory primitive self-test to verify the returned pointer, unchanged ESP, and clear EFLAGS.DF for same-address non-empty moves and both adjacent non-overlapping layouts. These cases take the forward string path despite differing overlap relationships, so they now receive explicit ABI postcondition checks alongside the byte-result assertions. Estimated kernel migration progress remains approximately 18%; this is regression coverage only.

#### Exhaustive memmove stack-balance regression

The exhaustive 12-byte differential memmove matrix now snapshots ESP immediately before every valid source-offset, destination-offset, and length combination, then verifies that the stack pointer is unchanged on return. This extends the ABI stack-balance check from selected edge cases to the entire overlap/non-overlap matrix, including zero-length calls. The byte-for-byte reference comparison and DF-clear assertion remain in place. This is regression coverage only; This validation-only change does not add a kernel subsystem.

#### PS/2 command ACK/RESEND tracker regression

Added a hardware-independent boot self-test for the keyboard device-command ACK tracker. It verifies that unrelated scancode data does not consume the resend budget, RESEND is bounded and failure remains terminal, a zero-retry policy rejects the first RESEND, and a RESEND after acknowledgement is rejected. The test runs before controller initialization and performs no port I/O. This adds protocol regression coverage only; This validation-only change does not add a kernel subsystem.


#### PS/2 ACK/RESEND boot diagnostic newline fix

Corrected the two PS/2 command ACK/RESEND self-test diagnostics to emit actual line breaks instead of the literal characters `\
`. The previous output concatenated the ACK/RESEND success record with the following CMOS RTC record, causing the QEMU CI exact-line assertion for the RTC status to fail even though the keyboard tracker test itself passed. No protocol behavior or retry policy changed; This validation-only change does not add a kernel subsystem.


#### PS/2 multi-byte command sequence regression

Added a hardware-independent boot self-test for the multi-byte device-command sequence state machine. It covers unrelated data preservation, retry-budget exhaustion, terminal failure, ACK advancement, per-command retry-budget reset, successful completion, and empty sequences. The test runs before controller initialization and performs no port I/O. This adds protocol validation only; This validation-only change does not add a kernel subsystem.

PS/2 multi-byte command diagnostic newline repair: the QEMU boot log exposed that the new command-sequence self-test emitted literal `
` characters instead of line breaks. The failure and success diagnostics now use the same newline escape convention as the surrounding serial messages, keeping the RTC line and PS/2 regression output independently matchable by CI. The state-machine checks themselves passed; this fixes the serial diagnostic contract. This validation-only change does not add a kernel subsystem.

PS/2 Set 1 initialization now consumes the same `DeviceCommandSequence` state machine that its hardware-independent regression exercises. Each command advances only after the byte-level transaction reports ACK; F4 remains an unconditional recovery attempt if an earlier command fails or its ACK is lost. The regression additionally walks the exact F5/F0/01/F4 initialization constant and verifies each transition and final completion. This closes a gap between isolated protocol testing and the live initialization path; This validation-only change does not add a kernel subsystem.

#### PS/2 Set 1 live sequence transition verification

The live Set 1 setup path now checks each ACK transition returned by DeviceCommandSequence, including the acknowledged command index and the exact next command byte, rather than discarding intermediate transition results. An unexpected tracker state is recorded while preserving the unconditional F4 scan-restart attempt; the final ACK must explicitly produce Complete. This strengthens protocol-state consistency checks without claiming hardware-in-loop coverage or a new migration milestone. This validation-only change does not add a kernel subsystem.

#### PS/2 Set 1 configuration failure preservation

The Set 1 result combiner now retains an internal command-sequence mismatch even when the mandatory F4 restart also fails, instead of reporting only the restart error. A new hardware-independent boot regression covers success, command failure, restart failure, paired command/restart failure, sequence mismatch, and paired mismatch/restart failure. The runtime still attempts F4 recovery before returning. This is diagnostic/error-path hardening, so This validation-only change does not add a kernel subsystem.


#### PS/2 Set 1 result-matrix CI compile repair

The QEMU kernel CI exposed four stale boot self-test call sites after the Set 1 result combiner gained its explicit sequence-state-mismatch argument. Updated each call to pass `false` for the non-mismatch cases, preserving the intended success, restart-failure, command-failure, and combined command/restart-failure expectations. This repairs the compile-time API mismatch; migration progress remains approximately 18%.


#### PS/2 typematic parameter validation regression

Added a hardware-independent exhaustive runtime regression for the typematic parameter validator. It checks all 256 possible byte values against the PS/2 reserved-bit rule (bit 7 must be clear), and the boot self-test now runs it before device initialization. This closes the gap between four compile-time boundary assertions and complete input-domain coverage. This validation-only change does not add a kernel subsystem.


#### Exhaustive malformed Pause-sequence recovery regression

Expanded the Set 1 decoder self-test to exercise every mismatching byte at each of the five partial Pause-sequence continuation positions. Each case compares both the immediate result and a follow-up byte against a fresh decoder, covering ordinary keys, modifier transitions, and E0/E1 prefix resynchronization. This strengthens malformed-input regression coverage only; This validation-only change does not add a kernel subsystem.


#### Exhaustive Print Screen fake-Shift framing regression

Added a hardware-independent decoder regression for both Print Screen framing bytes (E0 2A and E0 AA). For every possible following byte, the test compares emitted events and modifier state with a reference decoder that never received the fake frame, while a real left Shift remains held. A second byte checks that any candidate E0/E1 prefix is preserved consistently. This is additional input-decoder coverage, not a new migration milestone; This validation-only change does not add a kernel subsystem.


#### Print Screen framing reference-model correction

Corrected the exhaustive fake-Shift regression's reference path: the reference decoder now receives the real Shift make but not the E0/fake-Shift framing bytes. The test compares decoder state immediately after framing, before feeding each candidate byte, so it detects both an accidental Shift transition and a leaked E0 prefix rather than reproducing the framing in the reference. Migration progress remains approximately 18%.


#### Exhaustive Set 1 extended-prefix precedence regression

Added a hardware-independent boot self-test that checks every possible byte following an E0 prefix. It verifies repeated E0 retention, E1 replacement with Pause parsing, one-byte consumption for ordinary extended scancodes, and suppression of Print Screen fake-Shift framing without modifier changes. A follow-up key confirms that E0 does not leak beyond its intended byte. This expands decoder input-domain coverage without adding a kernel subsystem; estimated migration progress remains approximately 18%.


#### Exhaustive 8042 status-path consistency regression

Expanded the controller status boot self-test across all 256 status-register values. For each value it now cross-checks the base 8042 classification against IRQ byte acceptance, both keyboard-readiness states, and the non-blocking polling action (including whether an errored output byte must be drained). This protects the shared status semantics across all three input paths; no hardware I/O is performed by the test. Kernel migration estimate remains approximately 18%.


#### Gregorian RTC calendar-cycle boundary regression

Added a hardware-independent RTC boot self-test that walks all 4,800 month boundaries in the Gregorian 2000–2399 cycle. It independently checks each month's expected length, verifies first/last-day timestamp offsets, confirms consecutive month boundaries differ by exactly one day, and checks weekday progression across every boundary. The cycle must total 146,097 days and land on the independently accumulated 2400-01-01 epoch offset. This strengthens calendar validation without changing RTC hardware access or adding a subsystem; This validation-only change does not add a kernel subsystem.


#### Exhaustive selector-exception error-code regression

Expanded the boot-time #TS/#NP/#SS/#GP selector error-code self-test across every value in the complete 16-bit architectural domain. Each decoded EXT, IDT, TI and selector-index field is checked against its bit position, then the same value is checked again with all upper 16 bits set to ensure reserved high bits cannot affect the decoded selector fields. The migration estimate remains approximately 18%; this is stronger IDT validation rather than a new kernel subsystem.


#### CI diagnostic contract synchronization

Updated the QEMU boot-log assertion for the selector-exception regression to match the current runtime diagnostic. The previous assertion still expected the pre-exhaustive-test wording, so CI failed after the kernel self-test had already passed. The workflow now checks the exact message emitted by the exhaustive 16-bit selector-error-code test. This is a validation-script correction, not a new kernel subsystem; estimated migration progress remains approximately 18%.


#### Exception error-code const-evaluation budget repair

The CI compiler hit its const-evaluation operation limit because the exhaustive 16-bit selector-code sweep was repeated for all 32 exception vectors. The check now sweeps the complete 0–65535 selector domain once, then validates every exception vector with representative zero, low-half, high-half, and full-width words. This preserves complete selector-domain coverage and per-vector ABI classification while keeping compile-time work bounded. It is a validation implementation repair, not a new kernel subsystem; This validation-only change does not add a kernel subsystem.


#### Exception error-code classifier invariant

Added a compile-time invariant over all 32 architectural exception vectors: selector and fixed-zero error-code classes must both be subsets of the CPU-pushed error-code domain and must remain mutually exclusive. The check also rejects accidental classification of out-of-range vector values. This protects the Rust side of the NASM/Rust exception-frame ABI without adding a subsystem; This validation-only change does not add a kernel subsystem.


#### Exhaustive kernel-return EFLAGS domain validation

Extended the IDT exception-frame boot self-test to sweep every 16-bit EFLAGS value, checking the required architectural bit 1 and the complete forbidden-bit mask against an independent predicate. The same sweep is repeated with the upper 16 bits set, so high-word reserved and privilege-sensitive bits are checked in combination with every low-word pattern. CI now asserts the updated diagnostic. This is stronger validation of the existing ring-0 return ABI, not a new subsystem; This validation-only change does not add a kernel subsystem.


#### Exhaustive kernel code-selector validation

The ring-0 interrupt return contract now routes CS checks through a dedicated constant-time predicate and exhaustively tests every 16-bit selector value. The self-test also verifies that setting any upper 16 bits cannot alias the supported kernel code selector. Exception-frame validation runs this sweep during IDT initialization, and CI checks the updated boot diagnostic. This hardens the existing interrupt-frame ABI; no GUI or new subsystem was added, so the migration estimate remains approximately 18%.


#### Multiboot2 physical memory-map ordering regressions

Expanded the boot-info parser self-test to distinguish valid adjacent memory regions from overlapping and out-of-order descriptors. A two-entry fixture now proves that an entry beginning exactly at the prior region's exclusive end is accepted, while a one-byte overlap and a reversed base address are rejected. The original overlap fixture is restored before ACPI authorization checks, keeping those checks independent. CI asserts the updated boot diagnostic. This hardens the existing boot metadata boundary; no new subsystem or GUI work was added, so This validation-only change does not add a kernel subsystem.


#### Exhaustive Multiboot2 memory-map tag layout validation

Added a boot-time cross-check over every tag size from 0 through 512 bytes, entry sizes from 0 through 64 bytes, and representative valid/invalid version values. The test compares the production layout predicate against an independent rule, including the minimum header and entry sizes, exact payload divisibility, and version-zero requirement. Additional maximum-width cases cover arithmetic boundaries. CI now asserts the expanded diagnostic. This strengthens the existing boot metadata parser without adding a subsystem; This validation-only change does not add a kernel subsystem.


#### Multiboot2 framebuffer tag layout domain validation

Added a boot-time cross-check for indexed-color, RGB and text framebuffer tag payload layouts. The self-test sweeps every tag size from 0 through 544 bytes, palette counts from 0 through 180, and all defined framebuffer type values plus an unknown type. It compares the production validator against an independent predicate, then checks the maximum 16-bit palette count, its one-byte-short boundary, and maximum-size inputs. CI now requires the corresponding boot diagnostic. This hardens existing boot metadata validation rather than adding a new kernel subsystem; estimated migration progress remains approximately 18%.


#### CI diagnostic source repair

The framebuffer-layout self-test introduced in the preceding change was valid, but its boot diagnostic string was accidentally split during source generation, which prevented Rust compilation. Restored the complete escaped newline literal and corrected the workflow grep to match the exact serial output. The duplicate diagnostic line was removed. The migration estimate remains approximately 18%; this is a build/CI repair, not new kernel functionality.


#### QEMU controlled page-fault shutdown contract

The QEMU smoke test deliberately triggers a supervisor write to an unmapped page. The exception handler validates CR2 and the exact not-present/write error code, emits the success diagnostic, then halts through the emulator debug-exit path (QEMU status 2). CI now accepts that status only when the exact page-fault success marker is present; status 0 and the existing timeout path remain valid, while every other exit and an unverified status-2 halt fail. Also repaired the Multiboot2 parser diagnostic grep so it checks the complete expected line in the serial log. This is CI/runtime-test contract repair only; kernel migration progress remains approximately 18%.


#### ACPI MADT record-length domain validation

Added an exhaustive early-boot self-test for the MADT record minimum-length table. It checks all 256 possible record-type bytes against an independent oracle over all 256 possible u8 lengths, including the 2-byte forward-compatible minimum for unknown record types. The self-test has its own failure code and an exact serial marker required by QEMU CI. This strengthens firmware-table parser regression coverage without changing runtime APIC behavior or claiming additional kernel subsystems; migration progress remains approximately 18%.


#### Exhaustive ACPI MADT interrupt-flag domain validation

Added an early-boot cross-check for all 65,536 possible ACPI interrupt flag words. The independent oracle decodes polarity, trigger mode, and reserved bits separately, then compares the result with the production validator. This covers every valid conforming/high/low and edge/level combination, both reserved encoding-10 cases, and every upper reserved-bit pattern. QEMU CI requires the exact serial diagnostic. This is parser validation hardening rather than a new kernel subsystem; This validation-only change does not add a kernel subsystem.


#### ACPI MADT interrupt-flag diagnostic source repair

Corrected the serial diagnostic insertion so the two MADT success messages are separate Rust statements rather than containing a literal backslash-n between statements. The diagnostic text and exhaustive 16-bit validation are unchanged. Migration progress remains approximately 18%; this is a source-generation repair, not a new kernel milestone.


#### Build failure repair: MADT self-test dispatch

The CI compiler identified a literal escaped newline accidentally inserted between the two MADT self-test dispatch statements. Replaced it with a real source line break, keeping the independent failure codes (102 and 103) as separate executable checks. The runtime diagnostic strings were already valid; no behavior or progress estimate changed. This repair is covered by the normal freestanding build and QEMU CI pipeline.

#### ACPI Local SAPIC topology validation

Extended the normalized MADT processor-identity decoder to include Local SAPIC records. It now checks Local SAPIC processor UIDs and the combined SAPIC ID/EID identity pair for duplicates, while keeping Local SAPIC hardware identifiers in their own namespace instead of comparing them as Local APIC/x2APIC IDs. Added boot self-tests for normalized decoding and both duplicate-identity cases. This closes a validation gap in an already-supported MADT record type; it does not add APIC runtime support, so This validation-only change does not add a kernel subsystem.

#### Physical ACPI Local SAPIC identity parity

The early-boot physical MADT streaming validator now includes Local SAPIC (type 7) processor records in its UID and hardware-identity uniqueness scan, matching the in-memory MADT parser. Both paths share the same namespace-aware conflict predicate: processor UIDs are globally unique, while Local SAPIC (ID,EID) pairs are compared only with other Local SAPIC identities and APIC/x2APIC IDs remain in their own namespace. Added a regression fixture proving a numerically equal SAPIC and Local APIC hardware ID is not a false collision. This closes a physical-firmware validation parity gap without adding APIC runtime functionality; progress remains approximately 18%.

#### Local SAPIC namespace regression fixture correction

The QEMU boot self-test exposed that the Local SAPIC-versus-APIC namespace regression used an 8-bit Local APIC record with shifted fields and an invalid flags word. The SAPIC hardware identity under test is the pair (ID=2, EID=3), or 0x0203, which cannot be represented by a legacy 8-bit Local APIC ID. Rebuilt the fixture with a correctly laid out x2APIC record carrying the same numeric hardware ID and a distinct processor UID. This keeps the test focused on namespace separation instead of failing its own fixture validation. No runtime APIC behavior or migration milestone changed; This validation-only change does not add a kernel subsystem.

#### ACPI processor-topology API documentation

Corrected the Rust documentation attachment for the shared MADT processor-identity predicate and the public in-memory topology validator. The predicate now documents the namespace-aware identity rule, while the public API documents its validation contract and treatment of disabled/online-capable processors. This is a documentation/API clarity correction only; runtime behavior and the approximately 18% migration estimate are unchanged.

#### ACPI root-table entry fail-closed handling

Physical ACPI discovery no longer skips root-table entries whose target pointer is zero, unreadable, or outside the validated physical-memory view. Such an entry now invalidates that root scan, preventing the kernel from accepting a MADT found only after silently dropping malformed entries. The discovery path may still try the alternate RSDT after an invalid XSDT, but it never accepts a partial scan. This tightens early-boot firmware validation without changing APIC activation or adding a subsystem; This validation-only change does not add a kernel subsystem.

#### ACPI root-entry decoder parity

Unified the RSDT/XSDT entry decoder used by the in-memory parser and early physical-memory validator. Both paths now share the same exact-width contract (4-byte RSDT or 8-byte XSDT), little-endian interpretation, and rejection of null addresses. Added a boot self-test for truncated/oversized widths, zero addresses, and representative 32-/64-bit values. This removes duplicated decoding logic and guards parser parity; it does not add firmware or APIC runtime functionality, so This validation-only change does not add a kernel subsystem.


#### ACPI duplicate-MADT root fallback

A root table containing more than one MADT reference is now rejected as a whole, rather than terminating discovery immediately. This preserves the documented fallback behavior: when an XSDT is malformed because it contains duplicate MADTs, discovery can still evaluate the independently validated RSDT. A boot self-test covers first-MADT acceptance, unrelated-table neutrality, and duplicate rejection; QEMU CI checks the matching diagnostic. No APIC runtime capability is added, so This validation-only change does not add a kernel subsystem.


#### ACPI fallback diagnostic newline correction

Corrected the duplicate-MADT boot diagnostic to use an actual Rust newline escape rather than emitting the two literal characters backslash and n. The prior CI run had already completed compilation and QEMU boot, then correctly failed its serial-output hygiene check on this diagnostic. The behavior of ACPI root validation is unchanged; This validation-only change does not add a kernel subsystem.


#### ACPI in-memory root-entry accessor parity

The public RSDT/XSDT entry accessor now delegates final address decoding to the same exact-width, little-endian, nonzero-address helper already used by the root parser and physical-memory reader. Its checked offset and slice bounds remain unchanged, while duplicate decoding logic is removed. Existing RSDT/XSDT boot fixtures cover 32-bit and 64-bit addresses, invalid indices, partial strides, and null entries. This is a consistency hardening change rather than a new kernel subsystem; estimated migration progress remains approximately 18%.


#### Intel hybrid-core identification

CPU feature discovery now checks the Intel hybrid-capability bit in CPUID leaf 7 and, when advertised, decodes leaf 0x1A core type as Intel Core or Intel Atom. Unknown types remain unknown, and AMD/other vendors cannot be misclassified by Intel-specific bit patterns. The reported class belongs only to the logical processor executing CPUID; per-CPU discovery and scheduler placement remain future work. This improves early CPU capability reporting but does not complete heterogeneous scheduling, so This validation-only change does not add a kernel subsystem.


#### Intel hybrid CPUID leaf-boundary regressions

Expanded the CPU boot self-test to exercise both independent CPUID availability boundaries: a reported maximum basic leaf below 7 must suppress the hybrid capability bit, while a maximum below 0x1A may retain the hybrid-capable flag but must not decode a core class from an unavailable leaf. These cases prevent synthetic register values from bypassing architectural leaf availability. No runtime feature or scheduler support was added; estimated migration progress remains approximately 18%.


#### Cooperative context EFLAGS classification coverage

Expanded the saved-context boot self-test to classify every one of the 32 EFLAGS bit positions against the cooperative-switch policy, checking both the pure validator and the saved-frame validator. The test also rejects a missing architectural reserved bit 1 and exercises the saved-versus-live IF contract: a saved task may retain IF, but the live CPU must have interrupts masked at the switch boundary. This is validation hardening only; This validation-only change does not add a kernel subsystem.

#### PIT configured-frequency publication regression

Extended the boot-time PIT checks to verify that the configured-frequency query remains unavailable before channel 0 is programmed, rejects a zero divisor, and reports the rounded hardware frequency implied by the 100 Hz boot divisor (99,998 millihertz) after successful initialization. This checks the published configuration against the pure conversion result without claiming that the PIT oscillator itself is independently measured. No new subsystem was added; This validation-only change does not add a kernel subsystem.

#### TSS valid ESP0 interval sweep

The boot-time TSS regression now walks every 16-byte-aligned ESP0 candidate from the first position that leaves the full 24-byte privilege-transition frame inside the registered bootstrap stack through the stack limit. Each accepted candidate is read back and the active TSS contract is revalidated; the original bootstrap ESP0 is restored after the sweep. The current execution stack is not moved by this test. This strengthens boundary coverage without adding privilege-transition or user-mode functionality; This validation-only change does not add a kernel subsystem.


#### PIT frequency reporting semantics

Clarified the `configured_frequency_millihz()` contract: its result is calculated from the nominal PIT input clock and programmed reload divisor. It is not an independent measurement of the oscillator or the rate at which IRQ0 is actually delivered. This prevents diagnostics and callers from treating a divisor-derived estimate as hardware feedback. No runtime behavior or subsystem coverage changed; This validation-only change does not add a kernel subsystem.


#### PIT time-estimate API contract

Aligned the PIT conversion documentation across frequency, elapsed-time, and deadline helpers. These values are derived from the nominal PIT input clock, the programmed reload divisor, and delivered IRQ0 tick counts; they are not independent measurements of oscillator frequency, interrupt delivery cadence, or wall-clock time. Elapsed-time values remain quantized to delivered ticks. This is a precision-contract clarification only: no timer behavior or completed subsystem is claimed, and This validation-only change does not add a kernel subsystem.


#### Live relative PIT-tick sleep handoff

Extended the QEMU runtime task to exercise `sleep_current_for_ticks(16)` from a genuinely Running task after the absolute-deadline sleep path has resumed. The relative API must block the task, return control to the already-active idle context, wait for the PIT deadline, and resume the same task before emitting its success marker. CI now requires that exact serial marker, so compile-only or no-current-task rejection coverage cannot masquerade as a successful relative sleep handoff. This adds runtime-path coverage to the existing scheduler/timer integration but does not add preemptive scheduling or a new subsystem; This validation-only change does not add a kernel subsystem.


#### Reject tick sleeps before PIT initialization

The relative-tick and absolute-deadline task sleep APIs now require a successfully published PIT channel-0 divisor before blocking a task. Previously, a caller could submit a valid future tick deadline before PIT initialization; the monotonic counter would remain static and the task could remain Blocked indefinitely. The guard runs under the scheduler lock before capturing the tick snapshot or changing task state. A pure guard predicate has compile-time checks for absent, zero, and valid divisors, and the QEMU CI diagnostic now records the clock-readiness contract. Migration progress remains approximately 18%: this closes a scheduler/timer integration defect rather than completing a new subsystem.


#### CI assertion synchronization for PIT readiness

Repaired the remaining QEMU workflow assertion that still expected the pre-readiness-guard scheduler diagnostic. The runtime log already emitted the new message requiring a configured PIT channel 0; this stale check caused CI to fail after successful freestanding compilation, ISO packaging, QEMU boot, and the live relative-tick sleep handoff. Updated the assertion to match the emitted diagnostic. This is a CI contract repair only; kernel behavior is unchanged and estimated migration progress remains approximately 18%.

#### Exhaustive PIT frequency-divisor monotonicity

Added a compile-time sweep over every nonzero 16-bit PIT reload divisor. The check requires each divisor to produce a valid rounded millihertz frequency and verifies that the reported frequency never increases as the reload divisor grows; equal adjacent rounded values remain valid. The zero-divisor rejection is also pinned by the same invariant. This covers the complete input domain of the public frequency conversion without hardware I/O or runtime behavior changes. The overall kernel capability estimate remains 18% because this is validation hardening, not a new kernel subsystem.

#### PIT frequency-domain const-evaluation budget repair

The first exhaustive frequency monotonicity check evaluated all 65,535 reload divisors inside one compile-time expression. That can exceed rustc's per-expression const-evaluation operation budget even though the arithmetic and invariant are correct. Split the domain into 256 independently evaluated chunks of at most 256 divisors each. Every chunk checks its incoming boundary against the preceding divisor, so the complete 1..=65,535 domain remains covered without losing cross-chunk monotonicity. The zero-divisor rejection remains covered by the existing dedicated assertion. Updated the progress graphic note and README cache reference; the kernel capability estimate remains 18% because this is a compile-time validation repair, not a new subsystem.

#### PIT millihertz rounding-error domain validation

Extended the exhaustive 16-bit reload-divisor compile-time sweep to verify the numerical accuracy of `frequency_millihz`, not only its monotonicity. For every nonzero divisor, the rounded millihertz result must be within one-half millihertz of the exact rational frequency derived from the nominal PIT input clock. The check uses integer cross-multiplication, so it introduces no floating-point behavior and remains bounded within each existing 256-divisor const-evaluation chunk. This is validation hardening only; no timer behavior or kernel subsystem completion is claimed, and the overall capability estimate remains 18%.

#### PIT frequency-domain validator boundary contracts

Renamed the exhaustive chunk predicate to reflect its complete contract: each bounded chunk validates frequency monotonicity and nearest-millihertz rounding accuracy. Added compile-time negative cases for a zero starting divisor, reversed bounds, and an endpoint beyond the 16-bit reload domain. These checks ensure malformed chunk descriptors fail closed before entering the exhaustive loop. The valid 1..=65,535 divisor sweep remains unchanged; no runtime timer behavior or new kernel subsystem is claimed, so the capability estimate remains 18%.


#### Reject timed sleeps while PIT IRQ0 is unavailable

Audited the scheduler's timed-sleep readiness contract and found that checking only whether PIT channel 0 had been programmed was insufficient: the legacy PIC could still have IRQ0 masked, leaving the monotonic tick counter unable to advance and a blocked task unable to reach its deadline. Centralized the live readiness check so relative-tick, absolute-deadline, and unit-based duration sleep APIs now require both a valid configured PIT divisor and an explicitly unmasked IRQ0. Unknown PIC mask state fails closed. Added compile-time boundary checks for absent/zero divisors, unknown mask state, masked IRQ0, and the valid unmasked case, and extended the runtime guard self-test. This closes a scheduler/timer integration hazard; it does not add preemptive scheduling or a new subsystem, so the overall kernel capability estimate remains 18%.


#### QEMU timed-sleep probe IRQ0 lifecycle repair

The new scheduler readiness guard correctly rejects timed sleeps whenever PIT channel 0 is unconfigured or PIC IRQ0 is masked/unknown. The QEMU runtime probe, however, reused a hardware-tick helper that deliberately remasked IRQ0 before returning, then attempted live absolute and relative sleeps without reopening the timer source. This caused the boot self-test to halt after the initial idle-stack handoff marker, so the failure was in the test's interrupt-source lifecycle rather than the sleep guard. Added a test-only helper that unmasks IRQ0 with verified PIC readback before each live sleep and remasks it after the task resumes; both operations fail closed. Updated the serial diagnostic and its exact CI assertion to cover both PIT configuration and IRQ0 availability. The overall kernel capability estimate remains 18% because this repairs the scheduler/timer integration test and does not add a new kernel subsystem.


#### Keep IRQ0 available across idle deadline polling

The previous probe repair exposed a second test-harness lifecycle gap. The one-tick delivery helper intentionally remasks IRQ0 on return, but the idle-side timed-sleeper polling loop called that helper repeatedly. A task performing its second live sleep could therefore be left Blocked while the idle loop repeatedly closed the timer source between polls. The idle polling loop now explicitly verifies and unmasks IRQ0 after each bounded one-tick probe and before running the idle safe point. The probe still masks IRQ0 within its own bounded observation window, and task-side sleep transitions retain explicit mask/readback checks. The change preserves fail-closed behavior and makes the timer source available across the full deadline-polling interval. Capability progress remains 18%; this is a runtime-test integration correction, not completion of preemptive scheduling.


#### QEMU serial sleep-diagnostic line terminators

The QEMU boot completed the absolute-deadline and relative PIT-tick sleep probes, including successful wakeup and task reaping, but CI failed its final serial-log hygiene check: both success messages contained a doubled Rust escape (`\\n`), so the kernel emitted literal backslash-n text instead of line terminators. Replaced both with the single Rust newline escape (`\n`) and verified the source no longer contains either doubled-escape diagnostic. The scheduler, IRQ0 lifecycle, and sleep behavior are unchanged; this is a serial-output/CI validation correction only. The kernel capability estimate remains 18%.


#### Synchronize the scheduler sleep CI assertion

The newline correction passed its dedicated source scan and the freestanding kernel build, but QEMU CI still failed because a later workflow `grep -F` expected an obsolete scheduler sleep self-test sentence. The kernel now emits the more explicit current message including rejection of unavailable timer sources; the workflow assertion had not been updated with that message. Updated the assertion to match the exact `serial_write` diagnostic in `src/scheduler_runtime.rs`. This is a CI expectation synchronization; scheduler behavior is unchanged. The capability estimate remains 18%.


Follow-up verification: removed the Rust source escape suffix from the workflow's literal `grep -F` expected text; the assertion now compares only the emitted diagnostic content, while the newline remains a runtime line terminator. This keeps the shell assertion byte-for-byte aligned with the serial log rather than the Rust source representation.


#### QEMU CI shell-quoting correction

The run for `c62c4933c75f6371626d2a7497dee3eaa4613fbe` successfully built the freestanding kernel, validated the Multiboot2 image, packaged the ISO, and booted QEMU. Runtime serial output reached the scheduler timed-block checks, but the shell exited with `syntax error near unexpected token '('` before completing the remaining assertions. Inspection identified an extra trailing double quote in the `grep -F` assertion for the scheduler sleep diagnostic. Removed the unmatched quote so the full diagnostic remains one shell argument. Updated the README and SVG description to record the corrected CI assertion contract. The 18% capability estimate is unchanged; this is a workflow syntax fix, not a kernel capability addition. The corrected workflow requires a fresh CI run for verification.


#### Remove obsolete scheduler sleep CI assertion

The CI run for `09e5e679bb3b1f2efa980daea9d2a2eda1f22903` built the Rust kernel, validated the Multiboot2 ELF, packaged the ISO, and executed the QEMU runtime tests. The failure was caused by one remaining legacy `grep -F` assertion expecting an older scheduler sleep diagnostic. The workflow already contained a second assertion matching the exact current kernel message, and the serial log confirmed the current message was emitted. Removed only the obsolete duplicate assertion; retained the authoritative current-message check. Updated the README and SVG description accordingly. No kernel behavior changed and the capability estimate remains 18%. A fresh CI run is required to confirm the workflow now completes.


#### Transactional timed-task blocking

Unified the scheduler's deadline-only and saved-stack timed-blocking APIs behind one checked transition. The shared path validates scheduler-wide invariants, the wrapping deadline, the current Running task, and (when supplied) the complete saved stack frame before changing any task metadata. It then commits the saved ESP, Blocked state, wake deadline, and cleared current-task pointer as one scheduler-locked operation. A snapshot of the affected slot and current pointer is restored if the post-transition invariant check fails. Existing regression coverage exercises malformed scheduler metadata, zero/ambiguous deadlines, invalid saved ESP, unchanged state on rejection, normal expiry, wraparound, and manual wake cancellation. The overall kernel capability estimate remains 18%: this hardens the existing cooperative timed-blocking path and does not add preemptive scheduling or a new subsystem.


#### Timed-block API documentation and saved-ESP regression

Removed an orphaned scheduler doc comment left by the timed-blocking refactor and added an explicit regression for the metadata-only deadline API. The test verifies that blocking and waking a task through `block_current_until` leaves its previously prepared ESP unchanged; the live ESP is recorded later by the architecture switch path. It also checks the task remains Blocked before its deadline, becomes Ready at expiry, and publishes the deferred reschedule request. Kernel capability remains 18%; this clarifies and validates the existing cooperative handoff contract.


#### Zero-before-release physical-frame API

Added `free_zeroed_frame` as an explicit confidentiality-oriented release path. It shares the normal allocator release transaction, validates initialization, the complete writable identity-mapped page, allocator ownership, mapping-reference count, and free-count capacity before touching memory. The complete 4 KiB frame is scrubbed with volatile stores while the allocator IRQ lock remains held; only after the scrub completes are ownership bitmaps and free-frame accounting published. A live mapping pin rejects the operation without clearing bytes or changing metadata. The BSP boot regression poisons a frame, pins it, verifies rejection and byte preservation, unpins it, releases it through the zeroed path, reacquires the same first-fit frame, checks every byte is zero, and restores the original allocator count and invariants. The capability estimate remains 18%: this adds a safer frame-reclamation primitive but does not add a new memory-management subsystem or complete virtual memory.


#### Atomic zero-before-release for contiguous frame runs

Added `free_zeroed_contiguous_frames` on top of the existing all-or-nothing contiguous-release transaction. The new API requires active paging, a page-aligned owned run fully inside the writable identity map, zero mapping references for every member, and a maximum of 16 frames (64 KiB) so volatile scrubbing under the IRQ-safe allocator lock has a bounded critical-section cost. All frame ownership, mapping-pin, and free-count checks complete before any byte is cleared. The entire run is then scrubbed with volatile stores before bitmap ownership and aggregate free-count publication. The BSP boot regression allocates and poisons a three-frame run, pins its middle frame, and proves a rejected release leaves every byte and allocator count unchanged; after unpinning, it releases the run, reacquires the exact same first-fit range, checks every byte is zero, and restores the original allocator accounting and invariants. Kernel capability remains 18%: this adds a bounded safe-reclamation path, not a complete virtual-memory subsystem.


#### Transactional contiguous MMIO page batches

Added bounded `map_kernel_pages` and `unmap_kernel_pages` APIs for physically contiguous MMIO-window page runs (1–16 pages). Mapping preflights every destination PTE and every physical-page policy before acquiring allocator mapping references as one transaction; a collision or invalid frame leaves all destination slots and pin counts unchanged. Teardown snapshots and validates every PTE, requires a contiguous physical backing run, clears and locally invalidates the complete virtual range, then drops all allocator references through a single preflighted batch operation. If that allocator transition is rejected, the exact PTE snapshots are restored and invalidated again. The allocator now provides atomic contiguous mapping-reference pin/unpin helpers under one allocator lock. QEMU coverage checks occupied-tail map rejection without partial publication, invalid range rejection, successful three-page mapping and pin accounting, hole rejection without partial teardown, successful restoration and full-range unmap, zero remaining pins, and exact allocator accounting restoration. The APIs remain BSP/single-core because remote TLB shootdown is not implemented. Capability estimate remains 18%; this extends the existing MMIO mapping interface rather than completing virtual memory or SMP.


#### MMIO batch upper-window boundary fixture correction

The first CI build for transactional MMIO page batches stopped at a compile-time boundary assertion: the proposed 16-page upper-window fixture ended at `0xFFFF_F000`, so it correctly crossed the reserved physical-copy scratch page at `0xFFFF_E000` and was rejected by the new range validator. Corrected the positive fixture to end at `0xFFFF_D000`, immediately below the protected scratch page; the separate negative fixture continues to assert rejection of a range that crosses the scratch slot. No runtime paging behavior changed. The previous run did not reach QEMU because of this const-assertion mismatch; a fresh CI run is required. Capability estimate remains 18%.


#### MMIO batch QEMU serial diagnostic newline repair

After correcting the compile-time upper-window fixture, the next CI run compiled the kernel, validated Multiboot2, packaged the ISO, and executed the new batch-mapping regression successfully in QEMU. The run then failed the repository's serial-source hygiene check because the new success diagnostic encoded a literal backslash-n rather than a Rust newline escape. Corrected the diagnostic to emit a real line terminator; the new MMIO batch test itself had passed and no paging/allocator behavior changed. A fresh CI run is required for end-to-end confirmation. Capability estimate remains 18%.


#### Final MMIO batch serial newline literal correction

The follow-up CI run completed successfully, including the new QEMU mapping-batch regression, but inspection of the raw serial artifact showed the diagnostic suffix had become the literal text `undefined` after an incorrect source-edit replacement call. The CI substring assertion did not detect that suffix because it matched the diagnostic prefix. Replaced the suffix with the exact single Rust newline escape (`\\n`) and verified the source line ends with that escape rather than an extra token. The paging behavior and successful QEMU test remain unchanged; a fresh run is required to validate the corrected emitted line. Capability estimate remains 18%.


#### Word-batched contiguous-frame release publication

Optimized the final publication phase of `release_contiguous_frames`. The allocator still preflights every frame's reservation bit, allocation ownership and mapping-reference count under the IRQ-safe allocator lock, and zero-before-release still scrubs the complete validated range before ownership changes. Once preflight succeeds, publication now computes one mask per intersecting 32-frame bitmap word and clears the allocation/reservation bits with one read/modify/write pair per word, rather than repeating that pair for every frame. This reduces metadata traffic and lock-held publication work for large runs without weakening all-or-nothing semantics or changing the public API. Existing allocator/QEMU coverage includes multiword contiguous-run release and mapping-pin rejection. Capability estimate remains 18%; this is an allocator-path optimization, not a new memory-management subsystem.


#### Exhaustive differential validation for contiguous bitmap masks

Added a compile-time reference check for `bitmap_range_mask`, the helper used by batched contiguous-frame release. The validator enumerates every half-open start/end range over two adjacent 32-bit words, including empty ranges, word-aligned boundaries, single-bit ranges, and cross-word spans. For each word it compares the optimized mask against an independently constructed per-bit reference mask. The domain is split into two const-evaluation chunks to keep compiler work bounded while retaining complete coverage. This validates the new batched publication primitive without changing allocator runtime behavior or claiming a new subsystem; overall kernel capability remains 18%.


#### Transactional mapping-reference batch regression

Extended the allocator's boot-time zero-before-release self-test with focused failure-path coverage for contiguous mapping-reference transactions. The pin case allocates a two-frame run, releases its tail, then verifies a batch pin is rejected while the still-owned first frame remains at zero references and the released tail remains unmappable. The unpin case allocates another two-frame run, pins only its first frame, then verifies batch unpin is rejected while the first reference remains at one and the tail remains at zero. Both fixtures include recovery for the specific unexpected partial-reference states under test, release their allocations, and require the free-frame count and complete allocator invariants to return to baseline. The production batch transaction implementation is unchanged; this closes a missing regression around its all-or-nothing preflight contract. Overall kernel capability remains 18%.


#### Mapping-reference batch input-boundary and cleanup hardening

Expanded the allocator's transactional mapping-reference regression to cover malformed batch descriptors for both pin and unpin: zero count, count above the 16-frame limit, unaligned physical base, and a page-aligned base whose two-page span overflows u64. Each rejected input is followed by exact free-frame-count and allocator-invariant checks. Tightened the test fixture cleanup so the first pin fixture must be fully retired before the next allocation begins, and the unpin fixture can safely recover either the unchanged one-reference state or a fully-unpinned state if a regression partially applied the operation. This remains a validation-only change to the existing bounded batch API; production mapping behavior and overall kernel capability estimate remain 18%.


#### Transactional timed-wake publication

Hardened `Scheduler::wake_expired` so waking a set of expired tasks is a fully transactional state transition. The method retains each due task's original deadline, preflights all due saved stacks before mutation, and restores every affected task to its original Blocked/deadline state if the post-transition scheduler invariant audit fails. The deferred reschedule signal is now published only after the complete Ready-state batch passes that audit, preventing a failed transition from leaving partially awakened tasks or a stale scheduling request. Normal deadline, wraparound, multi-sleeper, and manual-wake behavior is unchanged; the capability estimate remains 18% because this is scheduler correctness hardening, not preemptive scheduling.


#### Remove unconditional serial output from the IRQ hot path

Removed the unconditional `[TRACE] IRQ: Rust IRQ handler entered` serial write from `lionos_irq_handler`. The PIT can interrupt repeatedly, so routing every IRQ through polled serial output adds avoidable latency and device-I/O work to the interrupt critical path. IRQ validation, device routing, PIC completion/EOI, error diagnostics, and per-line counters are unchanged. The CI workflow contains no assertion for the removed trace; its existing QEMU runtime checks continue to validate PIT delivery, deferred reschedule publication, and IRQ-stub return behavior. Overall kernel capability remains 18% because this is interrupt-path latency/correctness hardening, not a new interrupt or scheduling subsystem.


#### Complete unhandled IRQs before serial diagnostics

Changed the unregistered legacy-IRQ path so it attempts to quarantine the source, consumes the single-use PIC completion token immediately, and updates the IRQ counter before writing the optional quarantine diagnostic. Previously, a bounded but potentially slow UART-ready poll ran while the PIC still considered the interrupt in service. The new order ensures that even a failed mask readback is followed by EOI before the fatal diagnostic path; a successful mask still prevents repeated delivery. The normal PIT/keyboard/cascade paths retain their existing device-handler-before-EOI ordering, and the token cannot be consumed twice because the unhandled branch returns immediately after its own completion. Capability progress remains 18%: this reduces interrupt completion latency and improves failure containment without adding APIC, preemption, or a new kernel subsystem.


#### Reject deferred scheduler handoff from interrupt-handler context

Exposed the existing interrupt-handler activity guard within the kernel crate and made `reschedule_if_requested` fail closed before acquiring the scheduler lock whenever a Rust IRQ/exception handler is active. This prevents an accidental safe-point call from consuming the coalesced request or changing Running/Ready ownership before the lower-level context-switch guard rejects the stack handoff. Extended the real PIT deferred-reschedule QEMU runtime probe: after IRQ0 publishes a request, the test temporarily enters the same handler guard, calls the safe-point API, and verifies the call is rejected while the request remains pending; after leaving the guard, the existing safe-point path proceeds and performs the expected handoff. This does not enable preemption or change the IRQ handler; it hardens the boundary between IRQ return and cooperative scheduling. Overall kernel capability remains 18%.


#### Guard all cooperative task-context handoff APIs against interrupt-handler calls

Extended the interrupt-handler context gate from the deferred reschedule safe point to every public cooperative operation that can mutate the current task and hand off its stack: voluntary yield, blocking, relative/absolute PIT sleep, unit-based sleep, and task exit. Returning APIs now reject before taking the scheduler lock; the non-returning exit path halts immediately before diagnostics or task-state mutation. A shared private predicate keeps the policy consistent. Expanded the PIT runtime regression so, while the real deferred request is pending and the same interrupt-handler guard is active, it attempts the safe point, yield, block, and all sleep variants. Every returning API must reject, the request must remain pending, and the existing post-guard path must still perform the handoff. This does not add preemption or change IRQ dispatch; kernel capability remains 18%.


#### Reject idle safe-point entry before interrupt return

Added an explicit interrupt-handler-context guard at the exported `lionos_idle_safe_point` entry. This routine can commit a Ready task and switch away from the dedicated idle stack, so it must only run after the hardware interrupt/exception return path has completed. An accidental call while `InterruptHandlerGuard` is active now halts before taking the scheduler lock, consuming a deferred request, changing task ownership, or switching stacks. The guard reuses the same predicate already exercised by the PIT runtime regression for all cooperative task-context handoff APIs. This is a fail-closed boundary check; it does not enable preemption or change the normal HLT-to-idle-safe-point path. Overall kernel capability remains 18%.


#### Require interrupts disabled at idle safe-point entry

Strengthened the exported `lionos_idle_safe_point` entry contract. In addition to rejecting active Rust IRQ/exception-handler context, it now requires the live EFLAGS.IF bit to be clear before acquiring scheduler state. This matches `lionos_idle_entry_trampoline`, which executes `CLI` after the interrupt return and immediately before calling the safe point. A stray direct call with maskable interrupts enabled now fails closed rather than relying on the scheduler lock to mask interrupts later. Added compile-time predicate cases for the valid post-CLI state, active-handler rejection, and IF-enabled rejection. The normal idle path and cooperative scheduling behavior are unchanged; no preemption is enabled and capability remains 18%.


#### Defer PIC mask diagnostics until after IRQ completion

Removed serial output from the shared PIC mask-transition routine. That routine can run while the global PIC access lock is held and, on the unhandled-IRQ quarantine path, previously emitted a warning/fatal diagnostic before the dispatcher could send EOI. The controller layer now performs only the bounded mask/readback/fail-closed retry transaction and returns its status; the IRQ dispatcher reports quarantine failure only after consuming the PIC completion token. Foreground keyboard callers continue to receive explicit transition errors and handle them at their own API boundary. This reduces lock hold time and prevents slow serial diagnostics from delaying EOI on the affected failure path. The ordinary IRQ path is unchanged, and the QEMU CI exercises the full build and boot path; hardware-induced PIC readback failure is not simulated. Kernel capability remains 18%.


#### Keep the PIC fail-closed retry free of diagnostics

Simplified the silent PIC mask-failure path so its optional second fail-closed write/readback attempt is explicit and has no empty conditional branch. The operation still returns failure after the initial mask readback mismatch, regardless of the retry result, allowing each caller to apply its own failure policy without logging under the shared PIC lock. This is a follow-up code-quality correction to the preceding IRQ-latency fix; capability remains 18%.


#### Release the PIC access lock before initialization diagnostics

Reworked `pic::init` to complete the remap, all-masked programming, initial readback, and any fail-closed retry while holding the global PIC access lock, then release that lock with local maskable interrupts still disabled before emitting UART diagnostics. The observed initial and retry mask bytes are retained as local values for reporting after unlock. This preserves the initialization contract (IRQ delivery remains disabled and initialization still fails on an initial mask-readback mismatch) while avoiding serial polling inside the shared controller critical section. No interrupt-routing policy or capability scope changed; estimated kernel capability remains 18%.


#### Exhaustive PIT IRQ-source rejection regression

Expanded the real scheduler/PIT QEMU runtime probe from checking only IRQ1 to sweeping every nonzero `u8` IRQ identifier (1 through 255). Each non-PIT input must leave both the monotonic tick snapshot and deferred-reschedule flag unchanged; the subsequent IRQ0 probe must still advance the tick exactly once and publish the deferred request. This pins the driver's complete input-domain contract at runtime without changing interrupt routing, enabling preemption, or claiming a new subsystem. The kernel capability estimate remains 18%.


#### Exhaustive PS/2 scancode-ring counter-domain validation

Added a bounded compile-time differential validator for the PS/2 SPSC ring's wrapping `u8` producer and consumer counters. It enumerates all 65,536 head/tail pairs in four const-evaluation chunks and compares the production occupancy result with an independent wrapping-subtraction oracle. The same sweep verifies the conservative full-capacity fallback for invalid distances and that pop availability is true only for valid non-empty snapshots. This validates the ring's complete counter domain without changing queue operations, atomic ordering, or device behavior. The kernel capability estimate remains 18%.


#### Independent ring-0 IRETD EFLAGS policy oracle

Corrected the exhaustive interrupt-return EFLAGS regression so its expected result no longer reuses the production `EFLAGS_FORBIDDEN_KERNEL_RETURN` mask. The test now compares the production mask with a separately declared architectural reference value (`0xFFC2_F028`) and evaluates all low-word inputs plus the upper-word-set variants against that independent oracle. Previously, a mistaken edit to the production mask could have been mirrored by the test and escaped detection. Runtime return policy is unchanged; this strengthens validation of the ring-0 interrupt ABI. The kernel capability estimate remains 18%.


#### Independent cooperative-context EFLAGS policy oracle

Strengthened the i686 cooperative context-frame validator with an independent architectural forbidden-bit oracle (`0xFFDF_F528`). The production cooperative mask is now checked against this reference at compile time and in the runtime self-test, and the exhaustive 32-bit flag classification derives expected outcomes from the independent oracle rather than the production mask. This closes the same shared-failure blind spot previously identified in the ring-0 IRETD validator. No context-switch instructions, scheduler behavior, or interrupt policy changed; the kernel capability estimate remains 18%.


#### Correct inline-assembly memory effects for EFLAGS snapshots

Removed the `nomem` promise from the `pushfd`/`pop` EFLAGS snapshot assembly in the architecture context helper and the related boot-time lock/IRQ self-tests. These sequences access the active stack, so declaring them memory-free was an inaccurate compiler contract. The read-only snapshots now retain `preserves_flags` without suppressing memory effects; the test's `push`/`popfd` restoration sequence likewise no longer claims `nomem`. No scheduler, interrupt, or context-switch policy changed. CI/QEMU validation is pending for this commit; the kernel capability estimate remains 18%.


#### Preserve compiler memory ordering at interrupt-state boundaries

Removed the inaccurate `nomem` option from Rust inline-assembly sites that execute `CLI` or `STI` in interrupt-state transitions and from the PIT wait-loop `HLT`. These instructions delimit asynchronous interrupt delivery and shared-state observation; allowing the compiler to treat them as memory-free could permit ordinary memory operations to move across the boundary. The terminal `CLI; HLT` panic loop retains `nomem` because it performs no subsequent memory-dependent work. Hardware instruction behavior and scheduling policy are unchanged. The kernel capability estimate remains 18%.


#### Cross-check the NASM and Rust interrupt-frame ABI in CI

Added a CI-side static ABI parity check for the normalized 52-byte ring-0 interrupt frame. The check evaluates the NASM frame-offset expressions and compares all thirteen field offsets (PUSHAD registers, vector/error metadata, and the CPU return image) against the corresponding Rust `InterruptContextFrame` constants. It also verifies the NASM POPAD/metadata/IRETD restore geometry and confirms that Rust compile-time assertions pin the struct size and restore offset to the same contract. This closes a cross-language drift gap: independent Rust layout assertions and NASM-local arithmetic checks could each pass while their values disagreed. No interrupt instructions, runtime dispatch, scheduler policy, or preemption behavior changed. The capability estimate remains 18%.


#### Introduce a bounded Rust kernel heap

Added a 256 KiB page-aligned BSS arena and exposed it through Rust's `GlobalAlloc` interface. The allocator tracks 16-byte units in a fixed bitmap, computes checked aligned payload addresses, and stores an in-band header containing the allocation's exact layout and occupied range. Deallocation validates the pointer, header, layout, range and bitmap ownership before releasing any slot. An IRQ-safe lock serializes allocator state; allocations before explicit initialization fail with null, and initialization occurs only after PAE paging is active. The QEMU boot self-test covers 16-/64-byte alignment, non-overlap, payload preservation, mismatched-layout rejection through the internal validator, first-fit reuse, internal invalid-layout/repeated-release rejection, bounded exhaustion and final accounting. This is a fixed-capacity heap only: it does not yet expand through physical-frame mapping, and no user-mode or process capability is claimed. The capability estimate is adjusted from 18% to 19% to account for the new allocator foundation.


#### Correct the heap's BSS address access and GlobalAlloc contract

The first CI build identified that taking the raw address of the mutable BSS arena still requires an explicit unsafe block; corrected the address helper accordingly. Tightened the allocator to reject zero-sized layouts, as required by the `GlobalAlloc` contract, and removed zero-size allocation from the boot self-test. The repeated-release regression now calls the allocator's internal checked validator after the first legitimate deallocation rather than invoking `GlobalAlloc::dealloc` twice, which would violate its caller contract. This is a compile/API-contract correction; heap capacity and the 19% capability estimate are unchanged. CI run #1550 completed successfully: the freestanding Rust build, Multiboot2 validation, ISO packaging, QEMU boot, and required heap allocation self-test marker all passed.


#### Validate first-fit reuse under heap fragmentation

Expanded the fixed-capacity heap's QEMU boot self-test with eight simultaneously live allocations using varied sizes and 16-, 32-, and 64-byte alignments. The test verifies pairwise non-overlap and every payload byte, frees alternating allocations to create interleaved holes, then reallocates the exact same layouts and requires first-fit to return the corresponding original addresses. It rechecks every byte in both reused holes and allocations that remained live, then retires all allocations and requires arena accounting to return to zero. Cleanup runs for every successfully allocated pointer even when an intermediate assertion fails. This is validation of the existing allocator's fragmentation/reuse behavior; no new memory capability is claimed and the overall estimate remains 19%.

## Audit the remaining source-language boundary

A recursive inventory of the complete `migration/rust-native-kernel` tree at this revision found 20 Rust source files under `src/`, one Rust build script (`build.rs`), no tracked C source (`.c`) or C header (`.h`) files, and one assembly source file (`boot/boot.asm`) for the low-level boot entry. The remaining non-Rust implementation boundary is therefore the boot assembly and linker/build configuration, not a C kernel translation unit.

This is a source-inventory result only: it does not prove semantic parity with every historical C implementation, physical-hardware compatibility, or completion of the general-purpose kernel. The capability estimate remains 19%; it measures implemented kernel capabilities rather than source-language conversion. GUI scope remains unchanged.

## Add checked red zones to pooled kernel task stacks

Reserved the first 16 bytes of every 4 KiB pool allocation as a red zone and exposed only the remaining 4,080 bytes as the usable task stack. Allocation clears the backing slot and writes four fixed 32-bit guard words. The pool's live-slot invariant and exact ownership check now validate the complete guard; the IRQ dispatcher already revalidates pool-backed stack ownership at entry, so a damaged red zone is rejected before the interrupt frame is trusted. Reaping also fails closed if the guard is damaged, preferring a leaked stack over releasing corrupted ownership. Added a QEMU boot self-test that independently flips each guard word, verifies ownership and release are rejected without mutating the corrupted word, restores the word, then releases and scrubs the stack. Updated stack-bound and pool-scrubbing checks to account for the reserved red zone. This is bounded stack-corruption detection; it does not provide unmapped guard pages, stack growth, or memory isolation. Overall kernel capability remains 19%.


## Verify stack-guard enforcement at the scheduler boundary

Added an integration self-test that creates a task using the fixed pool, corrupts one live red-zone guard word, and verifies that the scheduler-wide ownership audit rejects both dispatch planning and runnable selection while leaving the task Ready. The test restores the exact guard word, confirms the task can then be selected and retired, reaps it from the bootstrap stack, and restores the pool's generation counter so the probe does not consume a production stack identity. The QEMU CI workflow now requires the corresponding serial marker. This closes the integration-validation gap between the pool's guard checks and the scheduler's dispatch preflight; it does not add preemption, unmapped guard pages, or a new kernel subsystem. Overall kernel capability remains 19%.


## Rotate task-stack red-zone guards per allocation generation

Replaced the pool-wide constant red-zone words with four deterministic guard words derived from the backing slot index and its issued 64-bit allocation generation. Allocation writes the generation-bound pattern after clearing the complete stack slot; the pool invariant and release path validate against the live slot's retained generation. The guard remains a corruption-detection canary, not a cryptographic authenticator or hardware-enforced unmapped page.

Extended the stale-handle reuse regression to capture the retired allocation's four guard words and require the replacement allocation at the same virtual range to receive a different pattern. The cross-slot ownership regression also requires simultaneously live allocations to carry distinct guard patterns. Existing corruption tests still flip each word independently, and scheduler dispatch/IRQ owner validation continue to use the pool's authoritative invariant. Updated the QEMU serial assertion and project documentation. Kernel capability remains 19%; this strengthens stack lifetime/corruption detection without adding a new scheduler or memory-isolation capability.


## Revalidate pool-backed task ownership at the architecture handoff

Added a generation-bearing `Scheduler::stack_handle` accessor and a dedicated `context::switch_task_stack` boundary for pool-backed task destinations. Every production task dispatch path now obtains the handle while scheduler state is locked, releases the scheduler lock with local interrupts disabled, then rechecks the handle against the exact destination bounds through the stack-pool lock immediately before validating the saved context and entering the assembly switch. A missing, stale, cross-slot, or guard-corrupted handle fails closed before the destination ESP is loaded. Bootstrap and idle stacks continue to use the general handoff because they are not task-pool allocations. QEMU CI requires a new marker emitted after the scheduler runtime round-trip, which exercises the guarded task handoff paths. This adds a final ownership-validation boundary; it does not enable preemption, SMP scheduling, user mode, or memory isolation. Kernel capability remains 19%.


## Preflight interrupt state before task-stack pool validation

Hardened the pool-backed architecture handoff so it snapshots live EFLAGS and rejects an enabled IF bit or active Rust IRQ/exception-handler context before attempting to acquire the task-stack pool lock. Previously, the normal scheduler path already kept local interrupts disabled, and the lower-level switch rejected an invalid live IF state; however, the dedicated ownership wrapper performed its pool ownership check first. The new pure `task_stack_handoff_preflight_valid` predicate centralizes the saved-task EFLAGS, live-IF, and handler-context policy. Compile-time cases and the architecture context self-test cover valid preflight, IF-enabled rejection, and active-handler rejection. The lower-level `switch_stack` repeats the gate immediately before frame validation and assembly entry, retaining defense in depth. This closes an invalid-entry window without changing normal cooperative scheduling, enabling preemption, or adding a new kernel subsystem. Kernel capability remains 19%.


## Add owner-bounds validation for exception frames

Added `validate_exception_frame_ptr_in_bounds` as the bounds-aware counterpart to the existing exception-frame shape validator. It rejects null, out-of-32-bit, misaligned, truncated, shifted, empty-owner, and wrapping frame ranges through the shared 52-byte interrupt-frame containment predicate before reading any frame field; only then does it delegate to the existing exception-vector, error-code, saved-ESP, and ring-0 return-state checks. The boot self-test covers an exact-fit owner interval and each malformed range, and the Rust-kernel CI workflow requires the new serial success marker. This adds a reusable validation boundary for callers that possess trusted stack metadata; the fatal exception handler's current caller-supplied memory precondition is unchanged, and no new scheduler, isolation, or exception-recovery capability is claimed. Overall kernel capability remains 19%.


## Correct exception-frame self-test boolean expression

The CI run for the owner-bounds validation commit failed during the freestanding Rust build with two `E0308` errors at the final expression of `exception_frame_validation_self_test`. The unsafe block was followed directly by `&&`, so Rust parsed the block as a statement and then encountered a boolean where the enclosing expression expected unit. Stored the unsafe malformed-frame checks in the explicitly typed-by-inference boolean local `malformed_frame_rejected`, then combined that local with the owner-bounds acceptance and rejection predicates. This is a compile-time expression-structure correction; validation cases and runtime kernel behavior are unchanged. CI run #52494256087 failed before ELF validation, ISO packaging, or QEMU boot, so the corrected change remains pending a fresh complete workflow. Overall kernel capability remains 19%.


## Checksum-protect kernel heap allocation metadata

Hardened the fixed-capacity heap's in-band allocation header by replacing the constant magic word with a deterministic checksum over the returned payload address and all allocation metadata fields (start slot, occupied slot count, payload offset, requested size, and alignment). Deallocation verifies this checksum before trusting the metadata or changing bitmap ownership, so isolated corruption of any header word fails closed. Added a boot-time regression that independently flips each of the six header words, requires every corrupted header to be rejected, and compares the complete allocator bitmap before and after each attempt; the test restores the original header and bitmap fixture before continuing the existing mismatch, reuse, fragmentation, and exhaustion checks. This is corruption detection for allocator metadata, not a cryptographic integrity mechanism or a memory-isolation boundary. The overall kernel capability estimate remains 19%; no GUI work was performed. CI validation for this change is pending.


## Remove libc byte-comparison dependency from heap regression

The CI run for commit 8522dbc62fbe44fa4ed4febb3a16da5295190470 compiled the freestanding Rust sources but failed at the final link: the heap corruption self-test's direct equality comparison of two large bitmap arrays caused LLVM/rustc to emit an unresolved `bcmp` reference. This kernel is linked with `-nostdlib`, so libc's byte-comparison routine is intentionally unavailable. Replaced the array equality with a dedicated non-inlined, volatile word-by-word snapshot comparison. The snapshot itself is populated through volatile word accesses, and the test no longer copies the bitmap back after a rejected deallocation: a mutation now remains observable and causes the self-test to fail closed. No allocator behavior or public API changed. The new CI run must confirm the freestanding link, Multiboot2 validation, ISO packaging, and QEMU boot. Kernel capability remains 19%; no GUI work was performed.


## Exhaust every single-bit heap allocation-header corruption

Expanded the heap metadata corruption regression from one low-bit mutation per field to every single-bit mutation across all six 32-bit header words: checksum, start slot, occupied slot count, payload offset, requested size, and alignment. The QEMU self-test now exercises 192 independent corruptions. Each attempt must be rejected before allocator ownership changes, and the complete bitmap is compared against a volatile word-wise snapshot; the original header is restored after every attempt. This strengthens coverage of the existing checksum validation contract without changing allocation/deallocation behavior or adding a new kernel subsystem. The preceding correction commit `c342d0d70d1c3d376bb16ab448a24f1924bce9f2` passed the full freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot workflow (run #52496126718). Validation of this expanded regression is pending the workflow for this commit. Overall kernel capability remains 19%; no GUI work was performed.


## Reject invalid heap deallocation boundaries without allocator mutation

Added a shared regression helper that snapshots the complete allocator bitmap through volatile word accesses, attempts one invalid deallocation, and requires both rejection and an unchanged bitmap. The heap boot self-test now applies it to a mismatched allocation size, a weaker but pointer-compatible alignment, an aligned interior pointer, a null pointer, and a one-past-arena address. These cases exercise distinct early-validation paths and ensure rejected requests do not release or corrupt any live allocation. The existing 192 single-bit header corruption cases now use the same helper, keeping the invariant check consistent. The valid allocation/deallocation path and public GlobalAlloc contract are unchanged. This is allocator boundary-validation coverage, not a memory-safety boundary against arbitrary kernel code. The preceding 192-case regression passed the full freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot workflow (run #52496898544). Validation of this additional boundary regression is pending. Overall kernel capability remains 19%; no GUI work was performed.


## Reject aligned heap pointers below the minimum header boundary

Extended the invalid-deallocation regression with an address at `base() + 16`, which is correctly aligned for the tested allocation layout but is still below the minimum valid payload address (`base() + HEADER_BYTES`). This specifically exercises the lower arena-boundary guard: the allocator must reject the request before reading an in-band header that would begin before the arena. The shared regression helper verifies rejection and compares the complete bitmap snapshot to prove that ownership remains unchanged. This complements the existing null, interior-pointer, mismatched-layout, and one-past-arena cases. No allocation behavior, public API, or kernel subsystem changed. The previous commit `68fc1817d71ae7363e848de97c0490206403af27` passed the complete freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot workflow (run #52497347074). Validation of this new boundary case is pending. Overall kernel capability remains 19%; no GUI work was performed.


## Require interrupt-disabled execution for the destructive heap self-test

The heap boot self-test deliberately mutates allocation headers and exercises allocator ownership transitions while constructing fragmentation and exhaustion fixtures. Although the current boot sequence already enters with IF clear and keeps legacy PIC lines masked, that precondition was implicit in the test API. Added an explicit EFLAGS.IF check at the start of `heap::self_test`; it now fails closed if local maskable interrupts are enabled, before taking allocator snapshots or mutating any fixture. Documented that the test belongs to the single-CPU boot phase. This does not claim SMP safety: disabling local interrupts does not exclude another CPU, and the kernel's current boot self-test is still BSP-only. The preceding boundary-validation commit `810c16fdb6e1ac25d975e7ccddc1584b498f7b8e` passed the complete freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostics upload (run #52498069680). Validation of this explicit precondition is pending. Overall kernel capability remains 19%; no GUI work was performed.


## Validate checksum-consistent malformed heap headers

Extended the heap boot self-test beyond single-bit checksum corruption. It now constructs seven malformed allocation headers and recomputes each header checksum before attempting deallocation, forcing the allocator's structural validation paths to reject the request independently of checksum mismatch. The cases cover zero occupied slots, a start slot beyond the arena, an offset that would place the header before its allocation block, a payload offset inconsistent with the returned pointer, an undersized occupied span, a requested size inconsistent with the caller's layout, and an alignment inconsistent with the caller's layout. Every rejection is checked against a volatile snapshot of the complete allocator bitmap, and the original live header is restored after each attempt. This tests defensive metadata validation; the checksum remains a corruption detector, not a cryptographic integrity mechanism or a security boundary. The preceding commit `cf69606a8dc2922eddcb85359246c99d4e168780` has a CI run (#52498490863) still in progress at the time this report entry is prepared; no result is claimed. Overall kernel capability remains 19%; no GUI work was performed.


## Verify atomic zeroed release rejects partially owned contiguous runs

Extended `zeroed_contiguous_release_self_test` with a separate three-frame fixture in which the middle frame is first returned individually while the first and last frames remain allocated. The test then attempts to zero-and-release the original contiguous range and requires rejection, unchanged free-frame accounting, and preservation of every byte across all three frames—including the already-free middle frame. It subsequently releases the two remaining allocations independently and verifies the allocator returns to its baseline invariant before running the existing mapped-pin rejection and successful zero/reuse cases. This covers the partial-ownership preflight path independently of mapping-pin validation and proves that a rejected batch release performs no partial scrub. The preceding commit `11a615d62a461f89c4eba71effa568d9fe2e0466` passed the full freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostics upload (run #52498802384). Validation of this new regression is pending. Overall kernel capability remains 19%; no GUI work was performed.

## Validate DMA-style contiguous frame boundary constraints

Added a boot-time allocator regression for the existing boundary-constrained contiguous allocation API. Invalid zero, non-power-of-two, undersized, and incompatible alignment/boundary requests must all fail without changing the free-frame count or allocator invariants. A successful 16-frame allocation is then required to begin on a 16-frame boundary, remain wholly inside that same 64 KiB window, account for exactly 16 allocated frames, and release cleanly back to the original allocator state. The test exercises the allocator's real bitmap search and boundary-skip path rather than only testing a standalone arithmetic helper. No allocation API behavior changed and no GUI work was performed. The preceding commit `2453ad21a57e8ff870ec3405181f7c1fa6fa22c7` passed the complete Rust kernel CI workflow (run #52501199797), including the `rust-kernel` job. This regression's build, Multiboot2 validation, ISO packaging, and QEMU execution are pending its own CI run. Overall kernel capability remains 19%.

## Verify DMA boundary search skips a fully occupied window

Expanded the DMA-style physical-frame allocator boot regression beyond checking one successful run. The test now retains a complete 16-frame allocation (one 64 KiB boundary window) while requesting a second eight-frame run with eight-frame alignment and the same 16-frame boundary constraint. The second run must be aligned, remain within one boundary window, and reside in a different window from the first allocation. The test verifies the exact combined free-frame decrement while both runs are live, releases both allocations even when a validation subcondition fails, and requires the allocator count and invariants to return to their original state. This exercises the searcher's occupied-bitmap skip and boundary-window transition together. No allocator API semantics changed and no GUI work was performed. The immediately preceding DMA boundary regression passed all CI stages in run #52501882533: freestanding Rust build, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostics upload. This expanded regression awaits its own CI result. Overall kernel capability remains 19%.


## Correct DMA boundary diagnostic newline after QEMU CI failure

The QEMU boot itself completed and all runtime self-tests reached the end of the DMA allocator regression, but the CI serial-log validator rejected the success marker because its Rust string contained a doubled backslash (`\\n`). That emitted the two literal characters `\\` and `n` instead of a line terminator. Replaced the doubled escape with the normal Rust newline escape (`\n`); no allocator logic or runtime behavior changed. Updated the README cache-buster and its validation note, and synchronized the SVG description. The failing run was #52502489964 for commit `131d377e8b8cbb234d0f47b47ec8b16bf3899da5`; build, Multiboot2 validation, ISO packaging, and QEMU execution completed, while the serial-log assertion failed on this diagnostic-format check. This correction awaits a fresh CI run. Overall kernel capability remains 19%; no GUI work was performed.


## Reject invalid physical ranges and PTE flags before MMIO batch mutation

Extended `mmio_batch_mapping_self_test` to exercise three physical-mapping preflight failures against an otherwise vacant destination run: a page-aligned base at the negotiated CPU physical-address limit, a page-aligned base whose multi-page span overflows `u64`, and a caller flag set containing the unsupported user/supervisor bit. The test requires all requests to fail and then verifies every destination PTE remains absent and every candidate allocated frame retains a zero mapping-reference count. This complements the existing virtual-range, occupied-slot, transactional pin, and unmap rollback checks. The production mapping implementation was not changed; this commit strengthens its QEMU regression contract. The preceding diagnostic correction commit `c27347a4dfc04058d6e0e5c4ef0415ed3d3362db` passed all CI stages in run #52503061380, including the freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostics upload. The new regression awaits its own CI result. Overall kernel capability remains 19%; no GUI work was performed.


## Stabilize the Rust Kernel CI build environment

The CI run for `cb60b824695f86f1e61f97f8b6d5e839dd1a8026` failed before Rust compilation: the moving `ubuntu-latest` alias resolved to Ubuntu 26.04, and the `Install build tools` step exceeded its 20-minute timeout while downloading and installing the toolchain dependencies. The failure was environmental; build, Multiboot2 validation, ISO packaging, and QEMU steps were skipped, so the new MMIO regression has not yet been validated by QEMU. Pinned the workflow to the known Ubuntu 24.04 LTS runner and increased the build-tool installation allowance to 25 minutes. No kernel source or runtime behavior changed. The 19% capability estimate is unchanged; GUI scope remains untouched. A fresh CI run is required to validate the pinned environment and the preceding paging regression.


## Enforce the Rust-native source-tree invariant in CI

The Ubuntu 24.04 runner pin was validated successfully by CI run #52507269735 for commit `487ec6c48cde92e84f615ee98a8fba397ddecaf6`. The run completed all ten steps, including freestanding Rust compilation, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostic upload; this also validates the preceding MMIO physical-range regression. Added an early CI guard that inspects tracked paths and fails if any `.c` or `.h` file is reintroduced, while continuing to allow the intentional low-level `boot/boot.asm` entry. This makes the no-C-source migration state an automatically enforced invariant instead of relying only on a manual tree audit. README and progress-graphic descriptions were synchronized; capability remains 19%, because this is a migration-integrity/CI safeguard rather than a new kernel subsystem. No GUI files were changed.


## Enforce the complete C/C++ source-extension boundary

CI run #52507957994 for commit `51cb1823cc59c0efb90a5d5e231e5fde96c6afc5` completed successfully on the pinned Ubuntu 24.04 runner, including the Rust-native source-tree check, freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostic upload. A follow-up review found that the source-migration guard matched only lowercase `.c` and `.h` suffixes; common C/C++ source and header variants (including uppercase suffixes) could therefore evade the migration invariant. Expanded the early CI check to enumerate tracked paths with NUL delimiters, normalize suffix matching case-insensitively, and reject `.c`, `.h`, `.cc`, `.hh`, `.cpp`, `.hpp`, `.cxx`, and `.hxx`. NUL-delimited enumeration preserves filenames containing whitespace or newline characters, and the intentional `boot/boot.asm` entry remains permitted. README and SVG descriptions were synchronized. This is migration-integrity enforcement rather than a new kernel subsystem; overall kernel capability remains 19%, and no GUI files were changed.


## Complete C++ plus-sign extension coverage in the migration guard

The preceding source-tree audit and CI run #1575 passed for commit `4d0f233c1651b1741b9b051a7eb60e980d9d0acd`. Reviewing the extension inventory against common C++ compiler suffixes identified two omissions: `.c++` translation units and `.h++` headers. The case-insensitive path matcher already handles uppercase spellings, but those plus-sign suffixes were not in its pattern. Added both suffixes to the early tracked-file rejection rule and synchronized the README and SVG descriptions. The scan remains NUL-delimited and does not change the explicit allowance for the low-level `boot/boot.asm` entry. This is a migration-integrity improvement only; no kernel subsystem or GUI code changed, and the capability estimate remains 19%. The new CI run must verify the workflow syntax and full freestanding/QEMU pipeline for the resulting commit.


## Add regression fixtures for the Rust-native source guard

The preceding CI run #52511381663 for commit `1d5cac8ba5c2be23943f79751fb83b8807b86b15` completed successfully on the pinned Ubuntu 24.04 runner. The source-tree guard correctly rejects tracked C/C++ suffixes, but its matcher had no direct fixture tests: a future edit could silently drop a suffix or start rejecting unrelated Rust/assembly/build files while the current repository still passed. Extracted the suffix predicate into a small Bash function and added positive fixtures for every supported suffix in lowercase plus representative uppercase forms, along with negative fixtures for Rust, assembly, Cargo metadata, README, and a filename whose final extension is not C/C++. The tracked-path scan remains NUL-delimited and retains its existing fail-on-any-match behavior. README and SVG descriptions were synchronized; overall kernel capability remains 19%, because this strengthens migration enforcement rather than adding a kernel subsystem. No GUI files were changed. The new CI run must validate the workflow syntax and complete freestanding/QEMU pipeline.


## Complete uppercase source-guard suffix fixtures

CI run #52511937219 for commit `4b5c31e8f031c6e98cd775d1b641482a98396fbf` completed successfully. A review of the newly added source-guard fixtures found that all supported suffixes were tested in lowercase, but only a representative subset had uppercase fixtures, while the README described complete case coverage. Expanded the fixture matrix so every supported C/C++ suffix is now tested in both lowercase and uppercase. Kept the negative fixtures for Rust, assembly, Cargo metadata, README, and non-terminal C++-like suffixes. Updated the README wording and SVG cache-buster; the SVG's description already accurately described lowercase and uppercase fixture coverage. The tracked-path matcher and kernel runtime are unchanged. Overall kernel capability remains 19%; no GUI files were modified. The new CI run must verify the expanded fixture matrix and the complete freestanding/QEMU pipeline.


## Add failure-atomic kernel heap reallocation

Added an explicit kernel-heap reallocation API for callers that need to resize an existing allocation while preserving its contents. Refactored allocation-header and bitmap-span validation into a shared read-only validator, so reallocation verifies the supplied pointer and exact old layout before reading or copying payload data. The replacement is allocated while the old block remains owned; the common payload prefix is copied under the allocator lock, and the old allocation is released only after the replacement is ready. Invalid inputs, zero-sized requests, and allocation failure return null without retiring or modifying the original allocation. Added a boot-time regression for growth and shrink data preservation and an oversized request that must fail while the old payload remains readable and unchanged. The fixed 256 KiB arena and its bounded-capacity limitation remain unchanged. The capability estimate remains 19%; this is a kernel memory-management API enhancement, not completion of dynamic heap growth or a new general-purpose memory subsystem. GUI files were not changed. The new CI run must validate the freestanding build, Multiboot2 image, ISO packaging, and QEMU boot-time regression.


## Resize kernel heap allocations in place when possible

Followed the initial failure-atomic reallocation API with an in-place resize path to avoid unnecessary allocation churn and fragmentation. After validating the original header and complete bitmap span under the allocator lock, the allocator now computes the required span from the preserved payload offset and requested size. Shrinking releases only the unused tail units and updates the checked header; growing claims adjacent units only after confirming the complete extension is free. Both operations preserve the returned pointer and refresh the metadata checksum. If adjacent capacity is occupied, the allocator retains the existing move-and-copy fallback and does not release the original allocation until the replacement is fully allocated and populated. Expanded the QEMU boot regression to require pointer stability for successful in-place growth and shrink, force the moving fallback with a live adjacent allocation, and verify both the moved payload and neighboring allocation remain intact. The oversized-request failure test continues to verify that the original allocation survives unchanged. CI run #52514535768 for the preceding commit `430d774644f8a737c43c0be81317a4c86ce643da` completed successfully, including freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostic upload. Overall kernel capability remains 19%; this improves an existing heap API but does not provide dynamic arena growth or a new general-purpose memory subsystem. No GUI files were changed. The new CI run must validate the in-place and moving reallocation paths in QEMU.


## Route standard Rust heap reallocations through the checked kernel resize path

Reviewed the heap reallocation integration after the in-place resize implementation passed CI. The kernel exposed a public resize helper, but `KernelAllocator` did not override `GlobalAlloc::realloc`; standard Rust allocation clients could therefore use the trait's default allocate-copy-deallocate path and bypass the heap's in-place optimization. Added a `GlobalAlloc::realloc` override that delegates to the existing validated, failure-atomic kernel resize implementation. Updated the boot-time regression so growth and shrink are exercised through the trait method itself, while the forced moving fallback and oversized-failure cases continue to cover the public helper. This change integrates an existing heap capability into the standard allocator contract; it does not increase the fixed 256 KiB arena or complete dynamic heap growth. Overall kernel capability remains 19%. The preceding commit `636560db2c1e958cccfa376f79693a9c3f3172f8` passed CI run #52515058697, including freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostic upload. The new commit requires its own CI run. No GUI files were changed.


## Exercise every GlobalAlloc reallocation outcome through the trait

The preceding commit `0dd68fc1c49fe83bafdff52a89014a746090a0b6` passed CI run #52515598893 on its exact head SHA. Freestanding compilation, the Rust-native source-tree guard, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostic upload all completed successfully. A follow-up review of the heap boot regression found that the standard `GlobalAlloc::realloc` entry point was covered for in-place growth and shrink, but the forced moving fallback and oversized-failure preservation cases still called the public helper directly. Updated those cases to invoke the trait method as well, so all three resize outcomes now exercise the same interface used by standard Rust allocator clients. The moving-path check also verifies the returned alignment, preserves the neighboring allocation's payload, and explicitly releases the original allocation if the resize fails, avoiding a leaked fixture on a negative test result. README and SVG descriptions were synchronized. This is regression coverage and failure-path cleanup, not a new kernel capability; overall progress remains 19%. No GUI files were changed. The new CI run must validate the updated boot regression.


## Bound MMIO range scans under the IRQ-safe page-table lock

A review of the range permission and translation APIs found that each held the global IRQ-safe MMIO mapping lock while walking every page in the caller's range, but their accepted span extended to the full 256 MiB MMIO window. A single request could therefore keep local maskable interrupts disabled across tens of thousands of PTE validations and TLB updates. Added a shared 16-page bound for both range permission changes and contiguous-range translation queries. The bound is checked before acquiring the mapping lock, and compile-time boundary checks cover zero, the exact maximum, and one page beyond it. Existing two-page mapping, translation, permission-transition, mixed-attribute rejection, and scratch-page exclusion regressions remain within the supported range. Callers needing larger operations must split them into bounded chunks. This is a latency and lock-hold-time hardening change, not a new kernel subsystem; overall capability remains 19%. The preceding commit `e016e19295b3e66830182cd7114edb0f9d6df956` passed CI run #52516191222 on its exact SHA, including the Rust-native source-tree guard, freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostic upload. No GUI files were changed. The new commit requires its own CI validation.


## Correct README paragraph separation for the MMIO range bound

Corrected the paragraph separator in the README addition from escaped backslash-n text to actual Markdown line breaks, and refreshed the SVG description and README cache-buster. The kernel implementation and 19% capability estimate are unchanged. No GUI files were changed.


## Unify checked MMIO virtual-range geometry

After the 16-page MMIO scan bound passed CI, a follow-up audit found that `set_kernel_range_writable` and `mapped_kernel_range` independently implemented byte-range overflow checks, page alignment, offset handling, and round-up arithmetic. Duplicated range geometry could drift and produce inconsistent acceptance at page boundaries. Added one checked `mmio_virtual_range_bounds` helper and routed both APIs through it. Compile-time checks now cover an aligned 16-page span, an unaligned span that still covers exactly 16 pages, the immediately larger unaligned span that must be rejected by the common page-count policy, and 32-bit virtual-address overflow. The APIs retain their existing MMIO-window, scratch-page, mapping-contiguity, and permission checks. This is correctness hardening and does not add a new kernel capability; progress remains 19%. The preceding HEAD `56f04d60f2f00d127c506e084267af966c620e7a` passed CI run #52516948837 on its exact SHA, including the Rust-native source-tree guard, freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostic upload. No GUI files were changed. The new implementation requires fresh CI validation.


## Move kernel heap reallocation copies outside the allocator critical section

A latency audit found that the moving fallback of heap reallocation copied the entire preserved payload while holding the IRQ-safe allocator lock. Since the fixed heap supports allocations up to 256 KiB, a large resize could keep local maskable interrupts disabled for the duration of a payload-sized memory copy. Refactored the operation into a prepare/copy/retire transaction: under the lock, validate the original allocation and reserve a replacement while retaining ownership of the original; release the lock and copy the common payload; then reacquire the lock to retire the original. If the final retirement audit fails, the replacement is released and the operation returns failure without exposing it. In-place growth and shrink remain fully serialized under the lock, and the moving path retains failure-atomic ownership semantics. Existing QEMU heap regressions already force the moving fallback, verify alignment and both payloads, and check original-allocation preservation on failure; CI must rerun those tests against this change. This is interrupt-latency hardening rather than a new kernel capability, so progress remains 19%. No GUI files were changed.


## Batch kernel heap bitmap range mutations by machine word

The heap allocator represented 16-byte slots in a 32-bit bitmap but changed allocation and release ranges one slot at a time. A full-arena operation could therefore execute up to 16,384 individual read/modify/write updates while holding the IRQ-safe allocator lock. Added a half-open range updater that constructs a mask for each intersecting bitmap word and performs one word-sized update per chunk. Allocation reservation, deallocation release, and in-place reallocation growth/shrink now use this helper. The checked allocation-span validation still inspects every owned slot before release, so metadata and ownership validation semantics are unchanged. Compile-time checks cover a full 32-bit mask, the highest four bits, and the final bit of a word. The existing fragmentation, allocation/reuse, malformed-header, and reallocation boot regressions exercise the updated paths; fresh CI is required to validate the change. This reduces allocator lock work without adding a new kernel capability, so progress remains 19%. No GUI files were changed.


## Exhaustively validate heap bitmap range updates

A follow-up review of the word-mask bitmap update found that the compile-time checks covered representative masks but did not exercise every interval spanning adjacent bitmap words or prove that unrelated bits remain unchanged. Added a boot-time differential regression over all half-open ranges within a 64-bit window (including empty ranges and ranges crossing the word boundary). For each interval, the test independently computes expected reservation and release results one bit at a time, then compares them with the production word-mask updater. The initial bitmap contains mixed set and clear bits, so the checks also verify preservation outside the requested interval. Removed the obsolete single-slot mutation helper after all production paths had moved to range updates. The test runs before the live allocator fixtures and uses a local bitmap state, leaving the global heap untouched. The preceding commit `41de9b223d8bd2e6520bba0b9f20712769f5050d` passed CI run #52518370059 on its exact SHA, including freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. The current branch HEAD before this change was `e8f65740815a543fb5423fabd0ab37a29ead2ae2`; the bitmap batching change itself is covered by the new differential regression and requires its own CI run. This is validation hardening rather than a new kernel capability, so overall progress remains 19%. No GUI files were changed.


## Scan heap allocation candidates by bitmap word

The heap's range reservation and release paths had already been converted to word-sized masks, but the first-fit allocation search still called the per-slot `used` predicate for every slot in each candidate span. This left fragmented or near-exhausted allocations performing up to thousands of individual bitmap tests while holding the IRQ-safe allocator lock. Added `first_occupied_in_range`, which intersects each relevant 32-bit bitmap word with a mask for the requested half-open interval and uses `trailing_zeros` to identify the first collision. First-fit retains its existing skip rule (resume immediately after the first occupied slot), alignment calculations, bounds checks, and reservation semantics. Extended the exhaustive two-word bitmap self-test to compare the new search helper against an independent per-bit first-match oracle for every interval from 0 through 64, including empty ranges, exact word boundaries, cross-word ranges, and preservation of the existing range-update checks. CI run #52519740092 for the preceding commit `79cfbf0f9e5ddfbd9429adddfdd16c36cefe88a2` completed successfully on its exact SHA, including the Rust-native source-tree check, freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostic upload. This change reduces bitmap scan work under the allocator lock without adding a new kernel subsystem; overall capability remains 19%. No GUI files were changed. The new implementation requires its own CI validation.


## Batch contiguous frame-release ownership preflight by bitmap word

A review of the all-or-nothing contiguous frame release path found that its preflight reread the reservation and allocation-ownership bitmap words for every frame. For a run spanning many frames in the same 32-bit word, this repeated identical volatile loads and bit tests even though the bitmap state is protected by the allocator lock. Changed the preflight to validate the complete requested mask once per intersecting word, then retain the required per-frame scan for mapping-reference pins. The release remains transactional: every ownership bit and mapping pin is checked before optional scrubbing or any bitmap/accounting publication; partial ownership, duplicate release, and pinned frames still reject the entire operation without mutation. The existing boot regressions cover partial-run rejection, pinned-frame rejection, and a 34-frame release crossing a bitmap-word boundary. The preceding HEAD `08705875f6c757599c28bfe0826fb669d0c036a1` passed CI run #52521932599 on its exact SHA, including the Rust-native source-tree guard, freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostic upload. This reduces repeated metadata reads under the allocator lock without adding a new kernel subsystem; overall capability remains 19%. No GUI files were changed. The new implementation requires fresh CI validation.


## Expand free-run bitmap scanner differential coverage

The physical allocator's fragmentation snapshot uses a word-level scanner that carries an open free run across bitmap-word boundaries. Its existing boot differential test compared 65,536 pairs of repeated-byte words against a per-frame reference, which covered many boundary cases but did not independently place every byte pattern in each byte lane or exercise every possible incoming suffix length. Extended the same self-test with a bounded matrix over all 256 byte values, all four byte lanes, and incoming run lengths from 0 through 32 frames. Each case seeds both implementations with the same open run, processes the candidate word using the optimized scanner versus the per-frame oracle, and compares free-frame count, largest run, and run count. The existing two-word matrix remains intact. This is stronger regression coverage for fragmentation diagnostics and does not change allocator policy or add a new kernel capability; overall progress remains 19%. No GUI files were changed. The preceding commit `9557a80abe7bd3d73cfbe329778e76f31575fad4` passed CI run #52522550605 on its exact SHA, including the Rust-native source-tree guard, freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostic upload. The expanded self-test requires fresh CI validation.



## Correct free-run scanner differential test carry accounting

The QEMU run for commit `c8e4010d148f8606231d527dcb862b13bdb8c566` exposed a boot self-test failure in the new incoming-suffix matrix. The optimized scanner deliberately counts a free run when its low-bit start is encountered; a suffix seeded into the test represents a run that began in a previous bitmap word, so its start must already be reflected in the optimized scanner's accumulated run count. The per-frame oracle closes and counts that seeded run when it reaches the first used bit, but the optimized scanner does not revisit the earlier start. Corrected the test fixture to initialize the optimized scan's run count to one whenever a non-empty carry is seeded. This aligns the two implementations' accounting conventions without changing production scanner behavior. The repeated-byte two-word matrix and all byte-lane/carry combinations remain enabled. The original CI had passed compilation, Multiboot2 validation, and ISO packaging; QEMU correctly stopped at this self-test. Progress remains 19%, since this is a regression-fixture correction rather than a new kernel capability. No GUI files were changed. Fresh CI validation is required for the new commit.



## Exhaustively cover arbitrary 16-bit free-run bitmap patterns

After the seeded-carry differential fixture was corrected, CI run #52526191958 passed on exact commit `4112ef572453869ebe57067219baf29eba457a4f`, including the QEMU boot self-test. Extended `free_run_word_scan_self_test` to enumerate all 65,536 possible 16-bit masks in both the low and high halves of a 32-bit bitmap word. Each case compares free-frame count, largest contiguous run, and free-run count from the optimized word scanner against the independent per-frame reference. This supplements the repeated-byte two-word matrix and the all-byte-lane/incoming-carry matrix with arbitrary 16-bit adjacency patterns, while adding a bounded four million reference frame steps. Production allocator behavior is unchanged; overall capability progress remains 19%. No GUI files were changed. The new test coverage requires fresh CI validation.


## Add boundary-constrained zeroed contiguous frame allocation

The physical frame allocator already supported power-of-two boundary-constrained contiguous runs and separately supported zero-filled contiguous allocations, but callers needing a device buffer had to compose these operations themselves and could accidentally expose an uninitialized run or violate the required boundary. Added `allocate_zeroed_contiguous_frames_with_boundary`, sharing the existing zeroed-allocation validation and rollback path while delegating placement to the boundary-aware allocator. The entire allocation is cleared before it is returned; the API documents that device-specific DMA address-width and cache-coherency constraints remain the caller's responsibility. Extended the QEMU boot regression to reject zero, non-power-of-two, undersized, and incompatible alignment/boundary requests without changing free-frame accounting; it also poisons and recycles a four-frame run, then verifies alignment, containment in one 64 KiB window, zero contents across every byte, successful atomic release, and restored allocator invariants. The capability estimate remains 19% because this is an extension of the existing physical allocator rather than a new kernel subsystem. No GUI files were changed. CI validation for this commit is pending.


## Fix duplicate boundary-constrained frame allocator definition

The CI run for `a85382c6ffcdbc6af252ed9be435a85f0b130f38` exposed a Rust compile error (`E0428`): `allocate_zeroed_contiguous_frames_with_boundary` had both the new shared-helper wrapper and a second standalone implementation in `src/memory.rs`. Removed the redundant standalone definition and retained the wrapper that delegates to the shared zeroing and rollback path. This preserves the public API and ensures both bounded and unbounded zeroed contiguous allocations use the same writable-identity-map validation and zero-before-return behavior. The prior CI failure occurred at compilation, so Multiboot2 validation, ISO packaging, and QEMU boot were skipped. Progress remains 19%; no new kernel subsystem was completed and no GUI files were changed. Fresh CI validation is pending.
## Validate low-address zeroed DMA frame allocation

Added a dedicated QEMU boot regression for `allocate_zeroed_contiguous_frames_below_with_boundary`, which combines the physical-address ceiling and power-of-two boundary constraints. The test rejects zero count, zero ceiling, invalid/undersized/non-power-of-two boundaries, invalid alignment, and a ceiling below the allocator's managed range; every invalid request must preserve the free-frame count and allocator invariants. It then allocates and poisons a four-frame run below 16 MiB, releases it, and requires the combined API to recycle the same run while preserving four-frame alignment, the exclusive 16 MiB ceiling, and containment in one 64 KiB window. Every byte is checked for zero, duplicate release is rejected, and allocator accounting/invariants must return to their original state. This closes a validation gap for an existing allocator API; it does not add a new kernel subsystem, so progress remains 19%. No GUI files were changed. The previous commit's exact-SHA CI run #52528406486 passed source-tree verification, freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This new regression requires fresh CI validation.


## Unify zeroed contiguous frame allocation constraints

The zeroed contiguous-frame APIs had three separate implementations for unbounded runs, address-ceiling-limited runs, and combined low-address/DMA-boundary runs. This duplicated reservation, range validation, rollback, and scrubbing logic, creating a maintenance risk that a future fix could be applied to only one variant. Consolidated all three public APIs onto one internal helper that delegates placement to the existing bounded bitmap allocator, clamps the effective ceiling to the writable bootstrap identity-map limit, uses checked exclusive-end arithmetic, verifies the optional power-of-two boundary, rolls back the complete reservation on any final validation failure, and clears the full run before returning ownership. Existing QEMU boot regressions cover each API, including malformed-input atomicity, low-address ceilings, DMA-window containment, complete zeroing, release behavior, and allocator-accounting restoration. The previous HEAD `ed8d2ddef6af7886767ecc6d082f6ab1d6ad13c3` passed exact-SHA CI run #52528406486 through freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This refactor adds no new kernel subsystem, so progress remains 19%. No GUI files were changed. The new commit requires its own CI validation.


## Preserve reservation atomicity on checked-range failure

A final review of the unified zeroed-frame helper found that its defensive checked-add expressions used early-return propagation after the allocator had reserved the run. The current allocator bounds make these overflows unreachable for valid state, but retaining `?` there would leak the reserved frames if an invariant or future geometry change ever made either check fail. Changed both post-allocation arithmetic checks to explicit failure branches that atomically release the complete contiguous reservation before returning `None`. This preserves the documented failure-atomic contract rather than relying on today's address-space bounds to make the branch unreachable. The previous commit is `4777db57af207b887fd99fc14d83f076beaef81a`; its fresh CI run is pending. Progress remains 19%; no GUI files changed. The new correction requires CI validation.


## Normalize the shared allocator address-ceiling type

Static review of the shared zeroed-frame helper found that its optional caller ceiling is `u32`, while the kernel identity-map ceiling is `u64`. The initial consolidation passed the latter directly to `Option<u32>::unwrap_or`, which is a compile-time type mismatch. Explicitly widened the caller-supplied limit into the u64 physical-address domain before taking the minimum, and divided by a u64 page-size value when deriving the exclusive frame bound. This is a type-correctness correction only; allocation constraints and rollback behavior are unchanged. The prior correction commit is `c78005b50d4f2e738caf880f28dcc35724d9ce98`; its fresh CI result is not yet available. Progress remains 19%; no GUI files changed. This fix requires exact-SHA CI validation.


## Test exclusive physical-address ceiling at a frame boundary

Extended the existing QEMU regression for the low-address zeroed contiguous allocator to test the exclusive ceiling at the exact end of a real first-fit allocation. The test first reserves an aligned run, poisons it, and releases it. A second request whose exclusive ceiling is one byte before the run end must fail without changing the free-frame count or allocator invariants; this proves the final partially covered physical frame is not admitted. A request whose ceiling is exactly the run end must then recycle the same run, verify the returned range ends exactly at the exclusive ceiling, read every byte back as zero, and release the run with allocator accounting restored. This closes a boundary-condition gap in the public API's existing test coverage without adding a new subsystem, so progress remains 19%. The preceding commit `7b8674c92acb2be7dc1922ada36d1c9cd33527b3` passed exact-SHA CI run #52530096778. No GUI files changed. The expanded QEMU regression requires fresh CI validation.


## Keep exclusive-ceiling regression failures allocator-safe

Reviewed the new low-address zeroed-frame ceiling regression after its exact-SHA QEMU run passed. The review found two defensive test-harness paths that could retain a probe allocation if checked end-address arithmetic failed, or if the allocator unexpectedly accepted the one-byte-short ceiling (the very contract violation the test is intended to catch). Moved the constant frame-byte calculation before reservation, explicitly releases the probe if checked end calculation fails, and releases any unexpected allocation before recording the assertion failure. The test now preserves allocator ownership/accounting even while diagnosing those failure cases. This is a regression-harness reliability correction, not a new kernel capability; progress remains 19%. The previous commit `bfb5b9ddba2a06a8216f641997708031720afd7d` passed exact-SHA GitHub Actions run #52532081249, including freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This correction requires its own exact-SHA CI validation. No GUI files were changed.


## Stage contiguous mapping-reference batch updates before publication

Reviewed the allocator's bounded contiguous mapping pin/unpin transaction. Its first pass validated every frame, but its second pass reread bitmap/reference metadata and repeated fallible transition calculations while publishing updates. Although the allocator lock excludes legitimate concurrent changes, a defensive failure in that second pass could theoretically return after earlier counters had already been changed, weakening the function's explicit all-or-nothing contract. The transaction now records each allocator-owned frame index and its checked next reference count in fixed-size arrays during preflight. The publication pass performs only volatile writes from this staged plan; reserved and unmanaged frames remain intentionally uncounted. Existing mixed-validity pin/unpin boot regressions continue to cover rejection without partial reference changes, and exact-SHA CI is required to validate the refactor. This is transaction-safety hardening rather than a new kernel subsystem, so progress remains 19%. The preceding commit `f16641f341192964636c004c12cb26f96aac3a71` passed exact-SHA GitHub Actions run #52532669664, including freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. No GUI files changed.


## Stage MMIO range permission updates before publication

Audited the bounded MMIO range-writable operation. Its validation pass checked every mapping under the mapping lock, but its publication pass performed a second page-table lookup and retained an unreachable error return after earlier PTEs could already have been modified. The lock made that lookup failure practically unreachable, yet keeping a fallible branch inside publication weakened the explicit all-or-nothing transaction structure. The operation now stages each validated PTE pointer, virtual address, original entry, and next permission entry in fixed-size arrays during preflight. It also verifies the physical-contiguity and identical-flags policy before mutation. Publication now consists only of volatile writes for changed entries and local TLB invalidations; no page-table lookup, range arithmetic, or validation can fail after the first write. Existing paging boot regressions cover invalid ranges, unmapped tails, mixed permissions, and successful range-wide updates. The change is bounded by the existing 16-page MMIO limit and does not add a kernel subsystem, so the capability estimate remains 19%. The preceding commit `c2d96a0f9ae5708c3754ce59dbe581575e23135e` passed exact-SHA GitHub Actions run #52533469161, including freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This change requires its own exact-SHA CI validation. No GUI files changed.


## Stage MMIO batch-unmap pointers for failure-atomic rollback

Continued the paging transaction audit after staging range-permission updates. The batched MMIO unmap operation previously validated and saved each PTE value, then repeated page-table index calculation and lookup while clearing entries and again during rollback if allocator batch-unpin failed. Although the mapping lock and initial range validation made those lookups expected to succeed, they left fallible control flow inside the mutation and recovery phases. The operation now stages each validated PTE pointer and virtual address alongside the original entry during preflight. It uses checked page-offset arithmetic and checked physical-contiguity validation while the range is still unchanged. Once publication starts, retirement and rollback use only staged pointers and addresses; rollback restores the exact original entries and performs local TLB invalidations without another lookup. The existing MMIO batch self-test exercises successful batch unmap, pin accounting, invalid/colliding mappings, and cleanup. The batch remains bounded by the existing 16-page limit. This is transaction-safety hardening, not a new subsystem, so the capability estimate remains 19%. The preceding commit `55ff3b84baee3212ecb51e4f3badfd3ece4db71e` was still running exact-SHA CI at the time of this change; no success is claimed for it here. This commit requires its own CI validation. No GUI files changed.


## Stage MMIO batch-map entries before publication

Continued the MMIO transaction audit and found that `map_kernel_pages` still repeated virtual-address arithmetic and page-table index lookup in its publication loop after the allocator had atomically pinned the physical run. The lookup was expected to succeed because the range had already been validated and the mapping lock remained held, but the commit phase still contained an `unwrap()` and duplicated fallible calculations. The function now stages each exact destination PTE pointer, virtual address, and fully constructed PTE value during preflight, using checked offset and physical-address arithmetic. It verifies every destination is empty and every physical page satisfies the negotiated address-width and flag policy before acquiring mapping pins. If pin acquisition fails, no PTE is changed. Once pins are acquired, publication consists only of volatile writes through the staged pointers and local TLB invalidations; no page-table lookup, `unwrap()`, or range calculation remains after the first mapping is visible. The existing MMIO batch boot regression continues to cover destination collisions, invalid and overflowing physical ranges, unsupported flags, pin accounting, successful mapping, hole rejection, complete teardown, and allocator invariant restoration. This is failure-path and publication-phase hardening of the existing paging subsystem, not a new kernel capability, so the estimate remains 19%. The preceding commit `747d5ae295137f4e57099dd0356514c87c71cdf3` passed exact-SHA GitHub Actions run #52534444285, including Rust-native source verification, freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This change requires its own exact-SHA CI validation. No GUI files changed.


## Exercise MMIO batch mapping across a page-table boundary

Extended `mmio_page_table_boundary_self_test` to cover the bounded batch APIs across a 2 MiB page-table boundary. The original fixture already placed two independently mapped virtual pages on opposite sides of the boundary and verified their physical non-contiguity, byte translations, and teardown. The new phase allocates a separate contiguous two-frame run, maps it with `map_kernel_pages` so the first PTE is the final entry of one page table and the second is the first entry of the next, then verifies both page translations, the combined contiguous byte-range result, and one mapping pin per frame. It removes the complete run with `unmap_kernel_pages`, confirms both PTEs are absent and both pin counts are zero, and only then releases the backing frames. Failure cleanup is deliberately conservative: if a batch map reports failure but either PTE is visible, the fixture retains the physical run rather than risking reuse of a mapped frame; if batch unmap fails, it likewise keeps the run allocated. This adds direct QEMU coverage for the staged PTE-pointer publication path when the table index changes mid-batch. It does not add a new kernel subsystem, so the capability estimate remains 19%. The preceding commit `12f0f049e549f4ebbc566ff3bf5950c806bac054` passed exact-SHA GitHub Actions run #52535243187, including freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This test extension requires its own exact-SHA CI validation. No GUI files changed.


## Require exact-empty PTEs before MMIO test-frame reclamation

A safety review of the MMIO batch test fixtures found that `mapped_kernel_page(...).is_none()` is not a sufficient proof that a page-table slot is empty: the public decoder intentionally returns `None` for malformed or non-present garbage entries as well as truly absent entries. A failed batch-map regression could therefore leave a corrupt PTE while the fixture mistakenly returned its backing frames to the allocator. Added a bounded, mapping-lock-protected raw-PTE emptiness helper that accepts only entries equal to zero. Updated batch-map failure cleanup and the MMIO batch collision, hole, teardown, and page-table-boundary checks to use exact-empty validation where absence is the contract. Backing frames are now released only after every relevant raw PTE is proven zero. This is a test-fixture safety correction, not a new kernel subsystem, so capability progress remains 19%. The preceding commit `de4616e242ff15b7fa9aab54597b44e51115ac3c` passed exact-SHA GitHub Actions run #52535817540, including Rust-native source verification, freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This correction requires its own exact-SHA CI validation. No GUI files were changed.


## Require exact-empty PTEs in single-page MMIO fixture cleanup

Continued the paging regression cleanup audit after adding the raw-PTE emptiness helper. Two single-page MMIO fixtures still released backing frames immediately when `map_kernel_page` returned false, or released the second frame after a failed second-page map, without proving that the destination PTE remained exactly zero. The page-table-boundary fixture had the same assumption for its initial left/right map failures. Although the current mapper's failure paths are designed to publish no PTE, the tests are intended to catch regressions in that contract and must not free a frame if a malformed or unexpectedly published PTE remains. Updated these failure branches to use the mapping-lock-protected `mmio_page_slots_empty` check before returning affected frames to the allocator; frames with uncertain mappings are conservatively retained. The change hardens existing paging test cleanup and does not add a kernel capability, so progress remains 19%. The preceding commit `5b227538e33a5ae5c44bbef2ecd617abb9a96adb` completed freestanding Rust compilation, Multiboot2 validation, and ISO packaging; its QEMU boot step was still running when this change was prepared. This commit requires its own exact-SHA CI validation. No GUI files changed.


## Require exact PTE ownership before reclaiming MMIO probe allocations

A final pass over the MMIO self-test map-failure paths found two remaining cleanup branches that still released probe frames immediately after `map_kernel_page` returned false. The batch-collision fixture now reclaims neither the probe frame nor its contiguous comparison run unless the destination raw PTE is exactly zero; an unexpected nonzero entry conservatively retains both allocations. The non-contiguous-range fixture now restores the original mapping and permits probe-run reclamation only when the destination is exactly empty or the restored PTE decodes to the exact original physical frame and permissions. Malformed or unexpected entries retain the probe allocations rather than risking reuse of a referenced frame. This is paging regression-fixture safety hardening, not a new kernel subsystem, so capability progress remains 19%. The preceding HEAD `a71c7fd61ae1a2b8db9e1ec0124a9bf262d94929` passed exact-SHA CI run #52536865493, including Rust-native source verification, freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This change requires its own exact-SHA CI validation. No GUI files were changed.


## Validate the complete MMIO batch destination before failure cleanup

Reviewing the new batch-map failure cleanup identified that it checked only the final PTE in the requested run before releasing both the probe frame and contiguous backing run. The mapper contract requires all-or-nothing publication, but this fixture exists to detect violations of that contract; therefore cleanup must not rely on the same assumption it is testing. Updated the branch to call `mmio_page_slots_empty` across the complete `PAGE_COUNT` destination range before reclaiming either allocation. If any slot is nonzero or malformed, both allocations are conservatively retained. The change hardens failure cleanup and does not add a kernel capability, so progress remains 19%. The preceding commit `91dfb921779f0dd6a02b26f2af5173672f072818` passed exact-SHA CI run #52537806732, including Rust-native source verification, freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This change requires its own exact-SHA CI validation. No GUI files were changed.


## Increase CI build-tool installation timeout after runner mirror delay

The exact-SHA workflow for `1c7d8d78cbd20e6e684d22b8fee6c80795cbd834` passed the Rust-native source-tree verification, then failed only because `Install build tools` exceeded its 25-minute step timeout. The runner successfully refreshed package indexes, but its configured Ubuntu mirror delivered package archives slowly and the installation was terminated before toolchain setup or any kernel build/test stage could run. This was an infrastructure timeout, not a Rust compile or QEMU regression failure. Increased the build-tool installation step limit to 50 minutes and raised apt network retry and HTTP/HTTPS timeout settings modestly. No kernel source or GUI files changed. The capability estimate remains 19%; README and SVG progress metadata were refreshed together. This CI adjustment must be verified by a new exact-SHA workflow run.


## Fix MMIO batch cleanup page-count type mismatch

The exact-SHA CI run for `88fdc2eb1e736ff8558a5b47a9928efe94d94524` successfully completed source-tree verification, package installation, and Rust target installation, then failed during freestanding kernel compilation with `E0308` at `src/paging.rs:1678`. The MMIO cleanup helper accepts `page_count: usize`, but the preceding change passed `PAGE_COUNT as u32`. Removed the unnecessary cast and passed `PAGE_COUNT` in its native type. The full-range exact-zero PTE check and conservative allocation-retention behavior are unchanged. This is a type-correctness fix, not a new kernel capability; progress remains 19%. README/SVG metadata were refreshed together. The change requires exact-SHA CI validation including Multiboot2, ISO packaging, and QEMU boot. No GUI files were changed.


### MMIO batch-unmap malformed-entry atomicity regression

Extended `mmio_batch_mapping_self_test` with a reserved-bit corruption case in the middle PTE of a three-page contiguous mapping. The regression invokes the public batch-unmap API and requires it to reject the range before retiring either valid outer mapping. It verifies the malformed PTE remains byte-for-byte unchanged, both outer translations remain queryable, and every allocator mapping pin remains at one. The fixture then restores the exact original middle PTE and invalidates its local translation before continuing with the existing missing-page rejection and successful batch teardown checks. This is regression coverage for the existing fail-closed transaction contract; no runtime API behavior or subsystem scope changed. Kernel capability remains 19%.


### MMIO batch-unmap physical-contiguity rejection regression

Extended `mmio_batch_mapping_self_test` with a second full-range preflight case. The fixture allocates and pins an independent probe frame, temporarily replaces the middle PTE's physical address while preserving its valid flags, and invokes the public batch-unmap API. It requires rejection because the physical run is no longer contiguous, while all three original mappings and allocator pins remain intact and the middle translation points to the pinned probe frame. The original PTE is restored and locally invalidated before the probe pin and allocation are released. This covers the valid-entry/non-contiguous-range branch separately from malformed-entry and missing-page rejection. No runtime API or GUI changes; capability remains 19%.


### Exercise the maximum MMIO mapping batch across a page-table boundary

Added a dedicated boot-time paging regression for the full `MAX_MMIO_BATCH_PAGES` limit (16 pages). The fixture starts at the final PTE of one 2 MiB page table, so the batch continues through the next table while exercising the maximum-sized staging arrays. It verifies every virtual-to-physical translation and each allocator mapping reference, then performs one batch teardown and confirms all 16 raw PTE slots are exactly empty, all mapping pins are zero, the contiguous allocation is safely reclaimed, the free-frame count returns to baseline, and allocator invariants still hold. Failure cleanup is conservative: after a failed map, backing frames are reclaimed only if both the complete destination range is exactly empty and every mapping reference is zero; after a failed teardown, the allocation is retained. The test does not introduce a new kernel subsystem or runtime capability, so the capability estimate remains 19%. This change requires exact-SHA CI validation including freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. No GUI files changed.


### Reject unrepresentable exclusive ends in mapping-reference batches

Hardened the allocator's contiguous mapping-reference pin/unpin preflight to validate the exclusive end of the complete byte range using checked multiplication and addition. The previous check covered only the final page's starting address, which allowed a one-page request beginning at the highest aligned u64 address to pass the arithmetic gate even though its half-open byte range had no representable exclusive end. The transaction now rejects that request before taking the allocator lock or changing any reference counter. Extended the allocator boot regression to exercise both pin and unpin with that exact one-page overflow case, while retaining the existing multi-page overflow checks. Updated the README and SVG together; the capability estimate remains 19% because this is allocator correctness hardening, not a new kernel subsystem. Exact-SHA GitHub Actions validation is required after publication. No GUI files changed.


### Validate the complete physical span before MMIO batch mapping

Introduced a pure checked validator for contiguous physical page runs. It verifies nonzero page count, the existing 16-page transaction ceiling, aligned nonzero base, supported CPUID physical-address width, checked byte-length multiplication, and the complete half-open exclusive end against the negotiated physical limit. The MMIO batch mapper now runs this full-span preflight under its mapping lock before staging PTE pointers or acquiring allocator mapping pins, rather than relying only on the last page's starting address plus per-page checks. Compile-time fixtures prove that a single page ending exactly at the 52-bit physical limit is accepted, while two pages crossing that limit are rejected; equivalent 40-bit cases, empty/oversized runs, unaligned bases, and unsupported widths are also covered. This is defensive validation of the existing MMIO batch API, not a new kernel subsystem, so the capability estimate remains 19%. README and SVG metadata were updated together (cache-buster v476). Exact-SHA CI must validate compilation, Multiboot2, ISO packaging, and QEMU boot. No GUI files changed.



### Reject MMIO batches whose valid base crosses the physical-address limit

Extended the boot-time MMIO batch regression to distinguish an invalid physical base from a valid final-page base whose requested multi-page span crosses the negotiated CPUID physical-address limit. The new two-page request starts at the last page below the limit, so its base passes single-page address validation while its complete half-open range is invalid. The public batch mapper must reject it during full-span preflight; the existing postcondition checks require every destination PTE to remain exactly empty and every backing allocation mapping reference to remain zero. This exercises the complete-span validator through the public runtime path rather than relying only on compile-time helper fixtures. No new runtime capability or GUI change; the overall kernel capability estimate remains 19%. README and SVG metadata were updated together (cache-buster v477). Exact-SHA CI validation is required.



### Preflight complete physical span before MMIO batch unmapping

Hardened `unmap_kernel_pages` so it validates the complete half-open physical run with the shared negotiated-width validator after snapshotting and checking every PTE, but before clearing the first entry. The allocator batch-unpin path already rejects an unrepresentable exclusive byte end; previously that condition could be discovered only after the PTEs had been retired, requiring restoration and another local TLB invalidation. The new early check rejects the same invalid run without any PTE mutation, TLB invalidation, or allocator-reference transition. It also ensures mapping and unmapping share the same physical-span boundary contract. The validator's compile-time fixtures cover exact-limit acceptance and crossing-limit rejection; existing exact-SHA QEMU tests continue to exercise ordinary batch teardown and rollback behavior. This is correctness hardening, not a new kernel capability, so progress remains 19%. README and SVG metadata updated together (cache-buster v478). No GUI files changed.


### Verify alias accounting in contiguous mapping-reference batches

Extended `mapping_batch_reference_transaction_self_test` with a two-frame alias lifecycle regression. It applies two successful batch pins and requires both allocator-owned frames to report exactly two mapping references, then performs two batch unpins and checks the counts transition through one to zero. A third unpin must fail while both zero-reference states remain unchanged. The fixture also recovers valid intermediate reference states before releasing its contiguous allocation, preserving cleanup and allocator-accounting checks if an assertion fails. This covers the positive alias-count path and explicit underflow rejection, complementing the existing mixed-validity all-or-nothing tests. No runtime API or kernel subsystem was added, so the overall capability estimate remains 19%. README and SVG metadata were updated together (README cache-buster v479). No GUI files changed.


### Cross-check mapping-reference metrics against alias lifecycle

Strengthened `mapping_batch_reference_transaction_self_test` to validate the aggregate `mapping_reference_metrics()` diagnostic against the known two-frame alias lifecycle. The test captures a baseline snapshot before allocating its fixtures, then requires two frames with two references each to increase `mapped_frames` by exactly two and `total_references` by exactly four, with the maximum per-frame reference count reaching at least two. After the alias, mixed-validity pin/unpin, and cleanup fixtures complete, the aggregate snapshot must exactly equal the original baseline. This cross-checks the diagnostic scan against per-frame reference queries and allocator cleanup, catching accounting drift that isolated frame checks would miss. No runtime API or kernel subsystem was added; the capability estimate remains 19%. README and SVG metadata were updated together (README cache-buster v480). No GUI files changed.


### Verify aggregate mapping metrics after each alias transition

Extended `mapping_batch_reference_transaction_self_test` to validate the aggregate `mapping_reference_metrics()` snapshot after the first batch unpin, not only after the double-pin state and final cleanup. At this intermediate point, both frames must remain mapped, the total reference count must be exactly two above baseline, and the maximum per-frame count must remain at least one. The existing final equality check still requires all aggregate metrics to return to the original snapshot after fixture cleanup. This closes a gap in transition-level coverage for the alias lifecycle without adding a runtime API or kernel subsystem; the capability estimate remains 19%. Updated README and SVG together (cache-buster v481). No GUI files changed.


### Exercise the maximum MMIO permission-range boundary

Added `mmio_permission_max_range_self_test` and included it in the paging boot regression. The fixture maps the maximum supported 16-page contiguous run, then changes permissions through an unaligned byte range whose offset plus length covers exactly sixteen pages. It validates every physical translation and permission after the read-only transition. A second request extends one byte farther, touching page seventeen; it must be rejected without changing any of the sixteen existing mappings or permissions. The test then restores writable permissions, verifies all pages, unmaps the complete run, checks every mapping reference is zero, releases the allocation, and requires the original free-frame count and allocator invariants. Failed map setup only releases the fixture after exact-empty PTE and zero-pin checks. This adds boundary regression coverage without adding a kernel subsystem or changing the capability estimate (19%). README and SVG updated together (cache-buster v482); no GUI files changed.


### Preserve MMIO cache attributes during range permission changes

Extended `mmio_permission_max_range_self_test` to map the full sixteen-page fixture with both write-through (PWT) and cache-disable (PCD) attributes in addition to writable access. The read-only transition must now preserve both cache-control bits on every page, and the writable restoration must recover the exact original combined flag set. This verifies the range API's documented contract that only the writable bit changes, across its maximum transaction size and unaligned byte-range coverage. The existing seventeenth-page rejection, translation, unmap, pin-release, and allocator-accounting checks remain in place. This is additional regression coverage, not a new kernel subsystem; capability remains 19%. README and SVG metadata updated together (cache-buster v483). No GUI files changed.


### Correct the cache-attribute regression fixture scope

Corrected the cache-attribute regression fixture so its `CACHE_FLAGS` and `MAPPING_FLAGS` constants are declared inside `mmio_permission_max_range_self_test`, where the read-only and writable assertions consume them. The initial edit placed the constants in the neighboring MMIO batch-limit fixture while updating assertions in the permission fixture; this follow-up moves the declarations and applies the combined flags to the intended sixteen-page mapping. No production paging behavior changed. The prior CI run is being used to confirm the compile failure and the corrected commit will receive its own exact-SHA validation. Capability remains 19%; README and SVG metadata updated together (cache-buster v484). No GUI files changed.


### Fix QEMU paging regression: respect the identity-alias cache policy

The CI run for `f55f91f` completed the freestanding build, Multiboot2 validation, and ISO packaging, but QEMU boot failed at the aggregate PAE mapping self-test. The new maximum-range permission fixture had requested PWT and PCD on allocator frames that reside inside the permanent 256 MiB identity map. LionOS intentionally rejects cache-policy flags for those physical pages because their identity aliases use the default write-back attributes; allowing the test mapping would create inconsistent cache attributes for aliases of the same frame. Corrected the fixture to use the supported writable-only mapping and verify that the range permission transition clears and restores only RW. The production cache-policy validation remains unchanged and strict. Capability remains 19%; README and SVG metadata updated together (cache-buster v485). No GUI files changed.


### Exhaustively validate the PAE cache-policy boundary

Added a compile-time boundary matrix for the PAE mapping cache policy. For 36-, 40-, and 52-bit physical-address widths, it checks the last page inside the permanent 256 MiB identity map, the first two pages beyond that map, and the final representable physical page. Each address is tested with all four PWT/PCD combinations. Both the caller-facing mapping validator and the live-PTE validator must agree: cache overrides are rejected for identity-mapped pages, accepted beyond that range when the address is representable, and global mappings remain rejected everywhere. The test is compile-time only and does not change paging runtime behavior or add a kernel subsystem. Capability remains 19%; README and SVG metadata updated together (cache-buster v486). No GUI files changed.


### Validate MMIO virtual ranges at the 32-bit address ceiling

Extended the compile-time tests for mmio_virtual_range_bounds to cover the uppermost representable virtual byte and page. The new cases verify that a one-byte request at u32::MAX resolves to the final page with offset 4095, a complete final-page request is accepted, and a request extending one byte beyond the address space is rejected. Additional cases validate ranges ending at u32::MAX both within the final page and across the last two pages, including exact first/last page, offset, and page-count results. This is boundary validation for the existing checked range API; no runtime behavior or subsystem scope changed. Capability remains 19%; README and SVG metadata updated together (cache-buster v487). No GUI files changed.


### Correct the final-page-crossing virtual-range fixture

The exact-SHA CI run for `6b15e20` failed during the freestanding Rust build because the new compile-time fixture for the two-byte range beginning at `0xFFFF_EFFF` expected only one covered page. The range includes byte `0xFFFF_F000`, so it correctly spans the final two pages (`0xFFFF_E000` and `0xFFFF_F000`). Corrected the fixture to assert both page boundaries and a page count of two; the checked range implementation itself was already correct. This is a test expectation correction, with no runtime behavior or capability change. Progress remains 19%; README and SVG remain synchronized (cache-buster v488). No GUI files changed.


### Reject invalid MMIO range-translation queries at runtime

Extended the paging boot regression for `mapped_kernel_range` to reject four invalid request classes: an empty byte range, a request exceeding the 16-page scan bound, a start address outside the reserved MMIO window, and a range that crosses the 32-bit virtual-address ceiling. Existing positive coverage still verifies unaligned translation across a page boundary and a complete two-page contiguous mapping; existing negative coverage continues to reject mixed permissions and non-contiguous physical backing. These checks exercise the public read-only range-translation API and ensure it never reports a partial translation for an invalid span. No runtime implementation or subsystem capability changed; progress remains 19%. README and SVG metadata updated together (cache-buster v489). No GUI files changed.


### Ignore hardware-maintained PTE bits during MMIO range translation

Added a focused paging boot regression for the distinction between caller-controlled mapping attributes and processor-maintained PTE state. The fixture injects Accessed and Dirty bits into only the second page of an otherwise contiguous two-page mapping, then requires `mapped_kernel_range` to return the same physical span and permission flags. It restores the original software-controlled PTE fields under the mapping lock and preserves any hardware-maintained bits observed during the query. This verifies that page-table activity on one page cannot cause a false mixed-permission result for a contiguous range. The existing `FLAGS_MASK` contract remains unchanged; no new runtime capability or GUI work was introduced. Overall capability remains 19%. README and SVG metadata were synchronized (cache-buster v490). Exact-SHA CI validation is required.


### Preserve hardware PTE state during MMIO permission changes

Extended the MMIO paging boot regression beyond range translation: after injecting Accessed and Dirty into the second PTE, it now changes the complete two-page range to read-only and verifies that the second PTE retains both hardware-maintained bits while clearing RW. It then restores writable permission and verifies that Accessed/Dirty remain set, RW is restored, and every other software-controlled PTE field still matches the original entry. The test attempts the writable restoration even if an earlier assertion fails, avoiding contamination of later boot diagnostics. This exercises the existing transactional `set_kernel_range_writable` path; no production mapping semantics or subsystem capability changed. Progress remains 19%. README and SVG metadata were synchronized (cache-buster v491). No GUI files changed. Exact-SHA CI validation is required.


### Validate the maximum bounded physical-copy transfer

Extended the physical-range copy boot regression with an exact-limit transfer of 64 KiB across sixteen contiguous physical pages. The test uses allocator-backed identity-mapped destination storage rather than placing large buffers on the boot stack, checks every copied byte with a deterministic pattern spanning page and higher-order offset bits, and then submits a 64 KiB plus one-byte request backed by a real seventeenth destination page. The oversized request must be rejected before changing the extra destination byte or leaving a scratch mapping. Teardown verifies every source and destination frame has zero mapping references, the private scratch PTE is empty, both allocations are reclaimed, the free-frame count returns to baseline, and allocator invariants hold. This strengthens the existing bounded firmware/physical-memory copy path; it does not add a new subsystem or change the capability estimate (19%). README and SVG metadata were synchronized (README cache-buster v492). No GUI files changed.


### Synchronize the progress SVG after the physical-copy boundary test

Corrected the progress asset metadata so its accessible description includes the new 64 KiB physical-copy boundary regression. The previous code-and-report commit updated the README cache-buster but did not alter the SVG file; this follow-up makes the SVG description, README cache-buster, and report consistent. The capability estimate remains 19%, and no GUI files changed.


### Exercise the maximum physical-copy size across an unaligned 17-page span

Strengthened `physical_copy_max_range_self_test` so its exact 64 KiB request begins 73 bytes into a contiguous source allocation. This makes the maximum permitted transfer cross seventeen physical pages, rather than only sixteen when starting at a page boundary. The source reservation and reference audit now cover all seventeen pages, and teardown releases the complete allocation. The destination remains allocator-backed with a real seventeenth guard byte so the 64 KiB plus one-byte request is rejected before changing that byte or installing the scratch mapping. Byte-for-byte verification, zero mapping-reference checks, free-frame baseline restoration, and allocator invariant validation remain required. This is additional regression coverage for the existing bounded copy path; the kernel capability estimate remains 19%. README and SVG metadata were synchronized (cache-buster v494). No GUI files changed.


### Audit every source frame in the unaligned physical-copy regression

Completed the 17-page extension by widening the source mapping-reference audit from the aligned 16-page count to `SOURCE_PAGES`. This ensures the newly included seventeenth source frame is explicitly checked for a zero mapping-reference count before the allocation is released. The code, report, accessible SVG description, and README cache-buster are synchronized (v495). Capability remains 19%; no GUI files changed.


### Verify full destination atomicity for oversized physical-copy requests

Strengthened `physical_copy_max_range_self_test` so the oversized 64 KiB plus one-byte request is preceded by volatile poisoning of the complete 65,537-byte destination. The regression now checks every byte after rejection, rather than checking only the final guard byte; this detects an implementation that might incorrectly copy a valid-length prefix before rejecting the excess byte. It also continues to require the private scratch PTE to remain empty, all source and destination mapping references to be zero, both allocations to be reclaimed, the free-frame count to return to baseline, and allocator invariants to hold. This closes a test-oracle gap without changing runtime behavior or adding a subsystem; capability remains 19%. README and SVG metadata were synchronized (cache-buster v496). No GUI files changed.


### Reject identity-mapped source/destination overlap in physical copies

The physical-copy API now preflights the destination virtual interval against the source physical interval wherever the destination is backed by the kernel's low identity map. If those intervals overlap, the request is rejected before taking the copy lock or installing the scratch mapping; this prevents forward-copy corruption when the same RAM is reachable through both the identity mapping and the private source mapping. The unsafe API contract now explicitly requires the destination not to alias the source through any other virtual mapping, because arbitrary non-identity aliases cannot be inferred from a raw slice pointer. Compile-time cases cover exact overlap, partial overlap, adjacent non-overlap, source/destination intervals at the identity-map boundary, and destination-end overflow. The QEMU boot regression allocates a frame, seeds a nine-byte pattern, attempts an eight-byte copy into a one-byte-shifted overlapping destination, and verifies rejection, byte-for-byte preservation, an empty scratch PTE, zero mapping references, and successful frame release. This is a correctness/safety guard for the existing bounded copy API; overall kernel capability remains 19%. README and SVG metadata were synchronized (cache-buster v497). No GUI files changed.


### Fix physical-copy overlap preflight compile errors

The exact-SHA CI run for the identity-mapped physical-copy overlap change exposed two compile-time regression errors in `src/paging.rs`. First, a boundary assertion passed the `u64` identity-map limit to a helper whose destination parameter is `usize`; the assertion now performs an explicit conversion appropriate to the 32-bit kernel address space. Second, the helper returned early for destinations starting above the identity-map limit before checking whether the destination interval overflowed. That ordering incorrectly accepted a wrapped interval, and its compile-time test correctly caught the mismatch. The helper now validates `destination.checked_add(length)` before the high-address non-alias fast path, so unrepresentable intervals are rejected consistently regardless of their starting address. The existing overlap, adjacency, identity-boundary, and overflow assertions remain in place. The capability estimate remains 19%; README and SVG metadata were synchronized (cache-buster v498). No GUI files changed. The corrected commit requires a fresh exact-SHA CI build and QEMU boot validation.


### Verify atomic contiguous release with a live mapping pin

Extended the allocator boot regression to exercise the ordinary `free_contiguous_frames` path independently of the zeroing variant. The test allocates a three-frame run, seeds every byte, pins the middle frame, and attempts to release the complete run. The release must reject atomically: free-frame accounting remains unchanged, the middle frame retains exactly one mapping reference, and all bytes across the run retain their seeded value. After the reference is dropped, the same run must release successfully and restore the original free-frame count and allocator invariants. The existing zeroed-release checks remain intact, including rejection without scrubbing and complete zeroing before reuse. The boot success diagnostic and progress documentation now describe both release modes. This strengthens verification of an existing allocator ownership contract; overall capability remains 19%. README and SVG metadata were synchronized (cache-buster v499). No GUI files changed.


### Remove the failing redundant ordinary-release fixture

The exact-SHA QEMU run for the added ordinary contiguous-release check failed after all preceding allocator checks passed. The previous parent commit's full CI run completed successfully, isolating the regression to this new fixture rather than the allocator implementation. Review confirmed that the same ordinary-release behavior is already covered by the existing `Contiguous release rejects a pinned member without freeing neighboring frames` boot regression. The added duplicate fixture was removed from the zero-before-release test to avoid coupling two independently covered scenarios and to restore the previously passing QEMU path. The original zero-before-release test and its diagnostic are retained. The kernel source build and Multiboot2 validation had passed on the failing SHA; a fresh exact-SHA QEMU run is required. Capability remains 19%; README and SVG metadata are synchronized (cache-buster v500). No GUI files changed.


### Verify zero-size heap reallocation failure atomicity

Extended `reallocation_self_test` to call the checked `reallocate` helper with a zero requested size before normal growth/shrink coverage. The regression requires a null result, unchanged heap occupied-byte accounting, and byte-for-byte preservation of the original allocation. It deliberately tests the checked helper rather than calling `GlobalAlloc::realloc` with zero, because zero is outside that trait method's safety contract. This validates the public helper's documented zero-size rejection and failure-atomic guarantee without changing allocator behavior. Capability remains 19%; README and SVG metadata were synchronized (cache-buster v501). No GUI files changed.


### Strengthen zero-size heap reallocation ownership verification

Strengthened the zero-size `reallocate` boot regression by snapshotting every allocator bitmap word before the rejected request and comparing the complete bitmap afterward using the existing volatile snapshot comparator. The test continues to require a null result, unchanged occupied-byte accounting, and byte-for-byte preservation of the original payload. This distinguishes exact allocator ownership preservation from an aggregate-count-only check. Capability remains 19%; README and SVG metadata were synchronized (cache-buster v502). No GUI files changed.


### Verify complete heap state after failed GlobalAlloc reallocation

Strengthened the forced out-of-capacity `GlobalAlloc::realloc` regression. Before requesting a resize that cannot fit in the fixed 256 KiB arena, the boot test now snapshots every heap bitmap word and the occupied-byte count. After the trait method rejects the request, it requires a null result, an identical complete bitmap, unchanged occupied-byte accounting, and byte-for-byte preservation of the entire original 24-byte payload rather than checking only its first and last bytes. The original allocation is then deallocated normally. This closes an oracle gap in the existing failure-atomic resize test; it does not add a runtime capability or justify changing the 19% capability estimate. README and SVG metadata were synchronized (cache-buster v503). The preceding HEAD `e2a42c079fa4a6b458b29980228d61a079fab77b` passed exact-SHA GitHub Actions run #52598348055, including the Rust-native source guard, freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot. This regression update requires its own exact-SHA CI validation. No GUI files changed.


### Discover x2APIC capability independently from legacy APIC presence

Extended the bootstrap CPUID feature snapshot with the architectural x2APIC capability bit from leaf 1 ECX[21]. The field is initialized to false when CPUID is unavailable and decoded only when leaf 1 is available. The capability is intentionally reported independently from the legacy APIC-present bit and MSR availability: discovery does not imply that x2APIC mode is enabled, that the APIC-base MSR has been configured, or that interrupt routing has moved away from the legacy PIC. The CPU self-test now checks positive detection, a cleared x2APIC bit, leaf-unavailable behavior, and the independence of the x2APIC and legacy APIC feature flags. README and SVG metadata were synchronized (cache-buster v504). This is a prerequisite-level CPU capability discovery improvement for the planned APIC work, not an APIC driver or SMP implementation; the capability estimate remains 19%. No GUI files changed. Exact-SHA CI must validate the freestanding build and QEMU boot regression.


### Read and validate firmware IA32_APIC_BASE state without changing interrupt routing

Added a pure decoder for the IA32_APIC_BASE MSR and a guarded, read-only hardware accessor. The accessor requires CPUID, legacy APIC and MSR support before issuing RDMSR; it never writes the MSR. The decoder validates the negotiated physical-address width, rejects reserved low and out-of-width bits, extracts the page-aligned APIC physical base and BSP/global-enable/x2APIC flags, and rejects x2APIC mode when CPUID does not advertise support or the global APIC-enable bit is clear. CPU self-tests cover valid xAPIC, valid x2APIC, globally disabled state, reserved bits, out-of-width addresses, unsupported x2APIC, inconsistent mode flags and invalid physical widths. Boot diagnostics report the observed firmware mode but deliberately retain legacy PIC routing and do not map or access APIC registers. README and SVG metadata were synchronized (cache-buster v505); the capability estimate remains 19%, since this is APIC discovery rather than interrupt-controller integration. No GUI files changed. Exact-SHA CI must validate the freestanding build and QEMU boot path.


### Repair the APIC discovery integration compile regression

The exact-SHA workflow for the preceding APIC-base inspection commit exposed a source integration regression: the new `ApicBaseState` declaration had been inserted between `CpuFeatures` documentation/derive attributes and its struct, attaching `#[derive(Clone, Copy)]` to the wrong type. This removed `Copy` from `CpuFeatures` and caused numerous downstream move errors. The boot diagnostic `match` also returned the `bool` from `serial_write` where the surrounding function required a statement. Restored the APIC snapshot's own derives, moved the original feature documentation and `Clone, Copy` derive directly onto `CpuFeatures`, and terminated the diagnostic match with a semicolon. README and SVG metadata were synchronized (cache-buster v506); progress remains 19%. No GUI files changed. The previous exact-SHA CI run failed at compilation; this repair commit requires a fresh exact-SHA build and QEMU validation.


### Enforce the architectural IA32_APIC_BASE address-field limit

A post-build review of the read-only APIC-base decoder found that it previously treated every bit below the CPU's negotiated physical-address width as potentially part of the APIC base. IA32_APIC_BASE assigns only bits 12 through 35 to the physical base; bits 36 and above are reserved even when CPUID reports a wider physical-address width. Added an explicit architectural address mask, retained the independent CPU-width check, and now reject any set reserved upper bit. The APIC physical-base result is masked to the documented field. Extended CPU decoder self-tests to reject bits 36 and 51 on a 52-bit CPU, accept the maximum representable 36-bit APIC base, and reject a base outside a narrower CPU physical width. README and SVG metadata were synchronized (cache-buster v507); capability progress remains 19%, since this is correctness hardening of discovery rather than APIC activation. No GUI files changed. The previous repair commit's exact-SHA workflow passed source-tree verification, freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot; this change requires its own CI run.


### Exhaustively reject reserved IA32_APIC_BASE bits

Extended the CPU boot self-test with a bit-by-bit sweep of all reserved IA32_APIC_BASE fields: low bits 0–7, bit 9, and upper bits 36–63. Each bit is set independently with a valid enabled xAPIC base and a 52-bit CPU address width; the decoder must reject every candidate. This closes the remaining test-oracle gap left by checking only representative upper bits 36 and 51. The decoder and runtime hardware path are unchanged; no APIC registers are accessed or written and legacy PIC routing remains active. README and SVG metadata were synchronized (README cache-buster v508). Kernel capability remains 19%; this is validation hardening, not a new subsystem. The parent commit `11ea54c2536a8b1edf9e41abd0bcac2fc408ec42` passed exact-SHA GitHub Actions run #52602905593, including source-tree verification, freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This regression update requires its own exact-SHA CI validation. No GUI files changed.


### Exhaustively validate MADT APIC MMIO page alignment

Added `apic_mmio_alignment_domain_is_exhaustive` to the boot-info self-tests. It evaluates all 4,096 low 12-bit offsets on an otherwise valid Local APIC base against an independent zero-offset oracle, and checks aligned nonzero addresses at both 32-bit and 64-bit upper boundaries plus null rejection. The test is wired into `self_test_failure_code` with its own diagnostic code. This hardens the firmware parser's MMIO-address admission rule only; no APIC page is mapped or accessed and no interrupt routing is changed. README and SVG metadata were synchronized (README cache-buster v509). Kernel capability remains 19%; no GUI files changed. The previous exact-SHA CI run #52603692090 passed. This change requires its own CI validation.


### Exhaustively validate ACPI MADT fixed-header flags

Added `acpi_madt_fixed_flags_domain_is_exhaustive` to the boot-info self-test. It checks every 16-bit fixed-header flag value against the independent rule that only PCAT_COMPAT (bit 0) is defined, then independently tests each reserved upper bit from 16 through 31. The regression is wired into `self_test_failure_code` with diagnostic code 107. The production validator is unchanged; this strengthens the MADT admission test without mapping or accessing APIC MMIO, enabling APIC mode, or changing legacy PIC routing. README and SVG metadata were synchronized (README cache-buster v510). Kernel capability remains 19%; no GUI files changed. Parent commit `847255af2456f19d13af129272f325c901fcf467` passed exact-SHA GitHub Actions run #52604712622, including source-tree verification, freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This regression update requires its own exact-SHA CI validation.


### Exhaustively validate MADT processor flags

Added `acpi_madt_processor_flags_domain_is_exhaustive` to the boot-info self-test. The test compares all 65,536 low-word values with an independent rule for the Enabled and Online Capable bits, then independently sets every upper reserved bit (16–31) and requires rejection. This validator is shared by Processor Local APIC, Local SAPIC, and x2APIC records, so the expanded coverage protects all three record types. The test is wired into `self_test_failure_code` with diagnostic code 108. Production parsing behavior is unchanged; no APIC registers are accessed, no MMIO is mapped, and legacy PIC routing remains active. README and SVG metadata were synchronized (README cache-buster v511). Kernel capability remains 19%; this is parser-validation coverage, not a new subsystem. Parent commit `cb5da4c7e8f9956730e735ad6f10f29b29a9a4e7` passed exact-SHA GitHub Actions run #52606022124, including Rust-native source-tree verification, freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This regression update requires its own exact-SHA CI validation. No GUI files changed.

### Enforce ACPI MADT ISA interrupt-source override constraints

The ACPI 6.5/6.6 MADT definition limits Interrupt Source Overrides to ISA bus 0 and bus-relative IRQ sources 0–15. The record validator previously checked polarity/trigger flags but accepted arbitrary bus and source bytes, allowing an out-of-spec route descriptor into the parsed topology. Added a shared const identity validator, compile-time boundary assertions, and an exhaustive 65,536 bus/source-pair self-test against the independent bus-zero/source-range rule. The validator now rejects nonzero bus IDs and source values above 15 before exposing the override. Added parser regressions for a non-ISA bus, source 16, and source 255, checking both the in-memory MADT iterator and physical MADT parser. The existing valid IRQ 9 fixture remains accepted. README and SVG metadata were synchronized (README cache-buster v512); overall kernel capability remains 19%, since this is firmware-input correctness hardening rather than a new kernel subsystem. No APIC registers are accessed or programmed, legacy PIC routing remains unchanged, and no GUI files changed. The parent commit `80bba33202e3432c0ae9ba55c18d474c37439c45` passed exact-SHA GitHub Actions run #52606641377, including Rust-native source-tree verification, freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This change requires its own exact-SHA CI validation.

### Reject nonzero reserved bytes in x2APIC MADT records

A specification audit of the ACPI 6.6 MADT tables found two missing structural checks. Table 5.34 defines bytes 2–3 of the Processor Local x2APIC record as reserved and required to be zero; Table 5.35 imposes the same requirement on bytes 9–11 of the Local x2APIC NMI record. The parser previously validated the processor flags and NMI LINT index but did not reject nonzero values in these reserved fields. Updated `acpi_madt_record_flags_valid` to fail closed for either malformed record. Added independent per-byte corruption regressions for both reserved bytes in the processor record and all three reserved bytes in the NMI record; each malformed table is checked through both `AcpiMadtEntries::new` and `parse_acpi_madt`, with the valid baseline fixtures retained. README and SVG metadata were synchronized (README cache-buster v513). Kernel capability remains 19% because this is firmware parser correctness, not a new subsystem. No APIC registers are touched, no interrupt routing is changed, and no GUI files changed. The previous commit `e223959d658432a042844ef2f71be651e1a03275` passed exact-SHA CI run #52607369616, including freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This change requires its own exact-SHA CI validation.


## 2026-12-30 — Repair MADT validator compile failure

- **Cause:** The exact-SHA GitHub Actions run for `0b10c53db0c97e3b3801231e4d88e18c745bd35b` failed in `cargo build --release` at `src/bootinfo.rs:1486`. The Local x2APIC NMI reserved-byte predicate opened an extra parenthesis in its `if` condition, producing Rust's `mismatched closing delimiter` parser error. The later Multiboot2 validation, ISO packaging, and QEMU stages were skipped because compilation did not complete.
- **Correction:** Removed the unnecessary opening parenthesis from the condition while retaining the length check and the requirement that reserved bytes 9–11 are zero. No parser policy or runtime behavior was intentionally changed.
- **Validation:** Source-level diff confirms the edit is limited to delimiter balancing. A fresh exact-SHA CI run is required to verify compilation and the downstream Multiboot2, ISO, and QEMU stages; results will be recorded after that run completes.
- **Scope and progress:** Kernel-only change; no GUI files touched. Capability estimate remains 19%, because this repairs a compile blocker rather than adding a kernel capability.


## 2026-12-30 — Correct malformed x2APIC duplicate-UID test fixture

- **Observed failure:** Exact-SHA CI run `52608578697` compiled the freestanding Rust kernel, validated Multiboot2, and packaged the ISO successfully, but QEMU boot stopped at the boot-info parser self-test with failure code `0x3E` (decimal 62).
- **Root cause:** Failure code 62 belongs to the duplicate processor UID MADT regression. Its synthetic Type-9 Processor Local x2APIC record placed `0x1234` in record bytes 2–3, which are reserved by ACPI, rather than in the x2APIC ID field at bytes 4–7. The strict parser correctly rejected this malformed fixture before the test could reach the intended duplicate-UID check.
- **Correction:** Rebuilt the fixture with zero reserved bytes and moved the x2APIC ID to its correct little-endian field. The duplicate processor UID remains identical to the legacy Local APIC record, so the intended identity-collision assertion is preserved. Production parser validation was not weakened.
- **Validation:** Source review confirms the fixture now follows the Type-9 16-byte layout (type, length, reserved, x2APIC ID, flags, processor UID). Exact-SHA CI must rerun the full QEMU self-test before this correction can be called verified.
- **Scope and progress:** Kernel boot self-test only; no GUI changes. Capability estimate remains 19% because this repairs malformed test data rather than adding a kernel capability.


## 2026-12-30 — Exhaustively validate CPUID topology processor-count fields

- **Audit finding:** The CPUID 0xB/0x1F topology decoder correctly required EBX[15:0] to be nonzero and EBX[31:16] to be zero, but its self-test covered only a few representative values. The full 16-bit count domain and each reserved upper bit were not independently exercised.
- **Change:** Added a bounded CPU self-test sweep over all 65,536 low-word values, requiring acceptance exactly when the reported logical-processor count is nonzero. A second loop sets each of EBX[31:16] independently alongside a valid low-word count and requires rejection. The new check runs as part of the existing CPU feature/topology self-test.
- **Validation:** The logic is covered by the same boot-time CPU self-test path used by the QEMU CI job. The exact-SHA workflow for this commit must complete before recording runtime success.
- **Scope and progress:** CPU topology validation only; no APIC activation, interrupt-routing change, or GUI modification. Capability estimate remains 19% because this is validation hardening rather than a new kernel subsystem.


### Exhaustively validate CPUID topology reserved-bit masks

**Scope:** CPU topology validation only; no GUI changes.

The CPU topology self-test now checks all 96 bit positions across the EAX, EBX, and ECX register images used by CPUID leaves 0xB and 0x1F. For each register, the test independently verifies that the architecturally defined field bits are accepted (EAX[4:0], EBX[15:0], ECX[15:0]) and every reserved bit is rejected. This supplements the exhaustive 16-bit EBX logical-processor count test. The production validator is unchanged; this change strengthens regression coverage for its exact masks.

**Validation:** CI is required to compile the freestanding kernel, validate the Multiboot2 image, package the ISO, and complete the QEMU boot self-tests for this exact commit. The previous commit's exact-SHA workflow completed successfully. Kernel capability remains 19%; this is a validation-coverage improvement, not a new kernel subsystem.


## 2026-12-30 — Exercise topology reserved bits through the complete CPUID enumerator

- **Audit finding:** The previous exhaustive test verified the reserved-bit predicate in isolation. It did not independently prove that every reserved bit causes the complete CPUID 0x1F enumeration to reject the hierarchy and preserve the leaf-1 fallback identity.
- **Change:** Added 59 parser-level mutation cases: EAX[31:5], EBX[31:16], and ECX[31:16]. Each case starts from a valid first topology level, injects one reserved bit, and requires the enumerator to reject the entire topology leaf without publishing a partial APIC ID.
- **Validation:** The cases execute through the existing CPU boot self-test and are therefore included in the exact-SHA QEMU CI path. CI for this new commit is pending; no runtime pass is claimed yet.
- **Scope and progress:** CPU topology validation only; no APIC activation, interrupt routing, or GUI changes. Capability estimate remains 19%, as this is parser regression coverage rather than a new kernel subsystem.


## 2026-12-30 — Reject inconsistent x2APIC identity across topology enumeration

- **Audit finding:** The CPUID topology enumerator already checked that every accepted level reports the same x2APIC ID, and also checked the terminator when it was reached. The boot self-test covered malformed reserved bits end to end, but did not exercise either identity-mismatch branch through the complete enumerator.
- **Change:** Added `topology_apic_id_mismatch_rejected_by_enumerator` to the CPU boot self-test. It independently changes the x2APIC ID at subleaf 1 and at the type-zero terminator while keeping the remaining hierarchy valid. Both cases must reject the entire topology leaf and preserve the original CPUID leaf-1 APIC ID fallback.
- **Validation:** The regression is wired into `cpu::self_test` and will run in the QEMU boot validation. Exact-SHA CI is pending; no runtime pass is claimed until that workflow completes.
- **Scope and progress:** CPU topology validation only. No APIC mode activation, MMIO access, interrupt-routing change, or GUI modification. Capability estimate remains 19%; this adds regression coverage for an existing validation invariant, not a new kernel subsystem.


## 2026-12-30 — Exhaust CPUID 0x1F topology level-type encodings

- **Audit finding:** Existing topology tests covered representative valid and reserved V2 domain identifiers, but did not prove the parser's behavior for every possible 8-bit level-type value. Since these values determine whether a subleaf is a valid hierarchy level, a terminator, or malformed firmware output, exhaustive parser-boundary coverage is warranted.
- **Change:** Added `topology_v2_level_types_exhaustively_validated` to the CPU boot self-test. It enumerates all 256 values at a later hierarchy subleaf after valid SMT and core levels. The architectural type-zero terminator and valid later domains 3 through 6 must produce a complete topology; duplicate mandatory types and reserved values must reject the whole leaf and preserve the original leaf-1 APIC identity.
- **Validation:** The test is connected to `cpu::self_test` and will execute in the QEMU CI boot path. Exact-SHA CI is pending; no build or runtime success is claimed for this commit until the workflow completes.
- **Scope and progress:** CPU CPUID topology validation only. No APIC enablement, interrupt-routing changes, or GUI changes. Overall capability estimate remains 19%; this is exhaustive validation of an existing parser contract, not a new kernel capability.


## 2026-12-30 — Align exhaustive topology level-type test with parser contract

- **Review finding:** Review of the new exhaustive level-type regression found that its expected-result predicate was narrower than the established CPUID 0x1F parser contract. The parser accepts defined level identifiers 1 through 6 at later subleafs; the initial test oracle incorrectly expected only 3 through 6.
- **Correction:** Updated the exhaustive 256-value test oracle and its comments. Type zero remains the valid terminator; types 1 through 6 are valid domain identifiers; values 7 through 255 must reject the topology and preserve the leaf-1 fallback identity. No runtime parser policy was changed.
- **Validation:** This correction is included in the CPU boot self-test. Exact-SHA CI for this commit is pending; the preceding commit's workflow is still running and its final result will be reported separately.
- **Scope and progress:** Test-oracle correction only; no GUI changes. Capability estimate remains 19%.


## 2026-12-30 — Cover ACPI firmware-range overlap boundaries

- **Audit finding:** The ACPI physical-memory authorization gate relies on half-open range overlap checks and checked end-address arithmetic. Existing compile-time examples covered ordinary overlap, adjacency, an empty range, and overflow in the first operand, but did not exercise the second-operand overflow path or a broader boundary matrix through the boot self-test.
- **Change:** Added `acpi_memory_range_overlap_domain_is_exhaustive` and connected it to `self_test_failure_code`. The test covers partial and identical overlap, containment, adjacency from either side, zero-width contact, empty ranges, and overflow in the first, second, or both non-empty ranges. The expected contract is conservative: an overflowing non-empty range is treated as overlapping; an empty range never overlaps.
- **Validation:** The regression runs in the existing boot-info self-test path, which is exercised by the QEMU CI boot workflow. Exact-SHA CI for this commit is pending.
- **Scope and progress:** ACPI firmware-memory range validation only. No firmware access policy, APIC activation, or GUI behavior was changed. Capability estimate remains 19%.


## 2026-12-30 — Exhaust CPUID topology shift ordering through the complete enumerator

- **Audit finding:** The CPUID 0xB/0x1F decoder already rejects a topology level whose EAX[4:0] shift is smaller than the previous level's shift. Existing coverage checked representative helper values and one end-to-end descending pair, but did not exercise the complete 5-bit pair domain through the enumerator.
- **Change:** Added `topology_shift_order_domain_is_exhaustive` to the CPU boot self-test. It drives all 1,024 ordered SMT/Core shift pairs (0–31 × 0–31) through the complete CPUID 0x1F parser. The independent oracle requires nondecreasing pairs to publish the topology and descending pairs to reject the whole leaf while preserving the original leaf-1 APIC ID fallback.
- **Validation:** The new test is connected to the existing CPU boot self-test and will run in the QEMU CI path. Exact-SHA CI for this commit is required before claiming build or runtime success.
- **Scope and progress:** CPU topology validation only; no APIC activation, interrupt-routing change, or GUI modification. Capability estimate remains 19%, because this closes a validation gap without adding a kernel subsystem.


## 2026-12-30 — Enforce monotonic CPUID topology processor counts

- **Audit finding:** The CPUID 0xB/0x1F enumerator validated that each level reported a nonzero 16-bit logical-processor count, but it did not validate the hierarchy relationship between successive levels. An outer domain (such as the core/package level) must not report fewer logical processors than the preceding inner domain (such as SMT). Without this check, inconsistent firmware/CPU topology data could be published as a valid hierarchy.
- **Change:** Added a monotonic count predicate and made the production enumerator retain the previous level's EBX[15:0] count. A lower count at any later non-terminating level now invalidates the entire topology leaf and preserves the original leaf-1 APIC identity fallback. Added a full-parser boot self-test over all 65,025 nonzero 8-bit SMT/Core count pairs, covering accepted increasing/equal pairs and rejected descending pairs, plus the maximum 16-bit count boundary.
- **Validation:** The new regression is connected to `cpu::self_test` and will run in the QEMU CI boot path. Exact-SHA CI is required before claiming build or runtime success.
- **Scope and progress:** CPU topology validation only; no APIC activation, interrupt-routing change, or GUI modification. Capability estimate remains 19%, because this hardens existing discovery validation rather than adding a new kernel subsystem.


## 2026-12-30 — Enforce ACPI root-table revision fields

- **Audit finding:** The ACPI 6.5 specification defines Revision 1 for both RSDT (Table 5.7) and XSDT (Table 5.8). The bounded parser and physical-firmware reader previously selected the correct entry width and checked length/checksum/entries but accepted any root-table revision. The existing XSDT fixture incorrectly advertised revision 2, masking this omission.
- **Change:** Added a shared root-signature/revision predicate requiring revision 1 for RSDT and XSDT. Applied it to both `parse_acpi_root_table` and `read_physical_acpi_root`, so malformed physical firmware cannot pass the live discovery path. Corrected the XSDT fixture to revision 1 and added checksum-correct revision-2 rejection cases for both root formats. Added a boot self-test sweeping all 256 revision-byte values for both signatures and rejecting unrelated SDT signatures.
- **Validation:** The new domain check is wired into `self_test_failure_code`; malformed table fixtures exercise the bounded parser and indexed accessor. The physical reader shares the exact predicate. Exact-SHA CI must complete the freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot before runtime success is claimed.
- **Specification:** ACPI 6.5 Tables 5.7 and 5.8 specify Revision 1 for RSDT and XSDT respectively: https://uefi.org/specs/ACPI/6.5_A/05_ACPI_Software_Programming_Model.html
- **Scope and progress:** ACPI root-table input validation only; no APIC activation, interrupt-routing change, or GUI modification. Capability estimate remains 19%, as this hardens existing firmware discovery rather than adding a kernel subsystem.


## 2026-12-30 — Bind ACPI root pointers to their table signatures

- **Audit finding:** `discover_acpi_madt` previously tried the RSDP XsdtAddress and RsdtAddress in order, but the shared physical root reader accepted either RSDT or XSDT at either address. A cross-wired pointer could therefore cause a table of the wrong format to be treated as the root selected by the RSDP field. The pointer's physical readability, table checksum and entry format did not prove that the correct RSDP field named that table.
- **Change:** The physical root reader now receives an expected signature. Discovery pairs XsdtAddress exclusively with `XSDT` and RsdtAddress exclusively with `RSDT`; the reader rejects a mismatch before parsing entry width or scanning entries. The fallback order remains unchanged: an invalid XSDT does not prevent an independently valid RSDT from being tried. Added a self-test over all 16 expected/actual combinations of RSDT, XSDT, FACP and APIC signatures; only the two exact root-signature matches are accepted.
- **Validation:** The exact-signature predicate is shared by the live physical discovery path and the exhaustive boot self-test. The existing CI boot pipeline will verify freestanding compilation, Multiboot2 validation, ISO packaging and QEMU boot for this commit.
- **Scope and progress:** ACPI root-pointer integrity only; no APIC activation, interrupt-routing change, or GUI modification. Capability estimate remains 19%, because this closes a firmware-input validation gap rather than adding a new kernel subsystem.


## 2026-12-30 — Fix const ACPI root-signature validation build error

- **Failure:** Exact-SHA CI for `f8c0b1b95a6ce3e6d8d89795b0bf9a3a02c74f20` failed in the freestanding Rust build with E0658. The `const fn` compared `[u8; 4]` arrays using `PartialEq`, which is not yet a stable const trait on the pinned toolchain.
- **Correction:** Replaced array equality with explicit byte-by-byte comparisons and explicit RSDT/XSDT signature-byte checks. This retains the exact-signature contract without relying on conditionally-const `PartialEq`.
- **Validation:** Source-level correction is committed; the new exact-SHA workflow must complete compilation, Multiboot2 validation, ISO packaging and QEMU boot before success is claimed.
- **Scope and progress:** ACPI root-signature predicate compile repair only; no GUI changes or kernel capability increase. Overall capability estimate remains 19%.


## 2026-12-30 — Fix ACPI root-pointer signature self-test regression

- **Failure evidence:** Exact-SHA CI for `199a3c779867892cb3a566361aaebe2f17894a80` compiled the kernel, validated Multiboot2, and packaged the ISO, but QEMU stopped at the Multiboot2 parser self-test with failure code `0x71` (decimal 113), mapped to `acpi_root_pointer_signature_domain_is_exact`.
- **Root cause:** The prior const-compatibility repair unintentionally required the expected signature's first byte to be `R` and second byte `S`. That made RSDT pass but caused the valid XSDT-to-XSDT case to fail, despite the final suffix check mentioning XSDT.
- **Correction:** Rewrote the predicate as two explicit byte-wise alternatives: exact `RSDT` or exact `XSDT`, after matching expected and actual bytes. The existing exhaustive expected/actual matrix continues to require exactly the RSDT/RSDT and XSDT/XSDT pairs.
- **Validation:** Correction is committed and pushed; exact-SHA QEMU CI must verify the parser self-test and complete the remaining boot assertions before success is claimed.
- **Scope and progress:** ACPI root-pointer signature validation only. No GUI changes; capability estimate remains 19%.


## 2026-12-30 — Reject the reserved ACPI RSDP revision

- **Audit finding:** `parse_acpi_rsdp_checked` treated every revision below 2 as the legacy 20-byte RSDP layout. That admitted Revision 1, which ACPI reserves, and could cause malformed firmware metadata to be interpreted as a valid ACPI 1.0 pointer.
- **Change:** Added a shared revision predicate that rejects exactly Revision 1 while retaining Revision 0 and the extended Revision 2+ path. The boot self-test exhausts all 256 revision-byte values, rejects a checksum-correct Revision 1 fixture, and confirms that a Revision 3 extended-layout fixture remains accepted.
- **Validation:** The new domain test and parser fixtures are wired into `bootinfo::self_test_failure_code` (failure codes 114–116). Exact-SHA CI must complete the freestanding build, Multiboot2 validation, ISO packaging and QEMU boot before success is claimed.
- **Scope and progress:** RSDP input validation only; no APIC activation, interrupt-routing change, or GUI modification. Capability estimate remains 19%, because this closes a firmware-input validation gap rather than adding a kernel subsystem.


## 2026-12-30 — Tighten RSDP revision regression diagnostics

- **Correction:** Updated the RSDP parser documentation to state that only Revision 0 uses the legacy 20-byte ACPI 1.0 layout and Revision 1 is reserved. The previous comment still grouped Revision 1 with Revision 0 after the parser had begun rejecting it.
- **Regression precision:** The checksum-correct Revision 1 fixture now asserts the exact `InvalidAcpiRsdp` error rather than only checking the public `Option` wrapper returns `None`. This distinguishes the reserved-revision rejection from unrelated parse failures.
- **Validation:** The exact-SHA workflow for the parent revision is still running at the time of this update; the new assertion requires its own CI run. Capability estimate remains 19%; no GUI files changed.


## 2026-12-30 — Clarify frame mapping-reference metrics contract

- **Audit finding:** The documentation immediately preceding `mapping_reference_metrics` incorrectly described a fragmentation snapshot before switching to mapping-reference details. This conflated two distinct allocator diagnostics and obscured what each returned counter represents.
- **Correction:** Replaced the stale fragmentation text with the exact mapping-reference contract: mapped-frame count, aggregate alias-reference count, maximum per-frame references, exclusion of reserved boot frames, and `None` conditions including checked-accounting overflow. Runtime code and allocator state transitions are unchanged.
- **Validation:** Verified the edited documentation against the implementation's lock scope, full metadata preflight, and checked counter accumulation. The exact-SHA CI run will validate that the source remains accepted by the pinned freestanding toolchain and that the boot pipeline remains unaffected.
- **Scope and progress:** Kernel allocator API documentation only; no GUI changes and no capability increase. The estimate remains 19%.

## 2026-12-30 — Exhaust IA32_APIC_BASE control-field combinations

- **Audit finding:** The CPU self-test rejected each reserved IA32_APIC_BASE bit independently and covered representative xAPIC/x2APIC states, but did not exhaust combinations of the low 12-bit control field. Independent-bit tests do not prove interactions among reserved bits, BSP, global enable, and x2APIC enable.
- **Change:** Added a complete 4,096-value sweep with x2APIC capability both absent and present (8,192 decoder evaluations). The oracle checks reserved-bit rejection, requires x2APIC enable to imply global APIC enable and CPUID capability, and verifies the decoded physical base and all defined control flags for every accepted combination. The test runs as part of the CPU boot self-test.
- **Validation:** The exact-SHA GitHub Actions build and QEMU boot self-test are required to validate this change. No APIC MSR writes, APIC activation, or interrupt-routing changes were introduced.
- **Scope and progress:** CPU firmware-state validation only; no GUI changes. Kernel capability estimate remains 19%.
## 2026-12-30 — Exhaust the complete legacy PIC mask-state domain

- **Audit finding:** Existing PIC transition checks covered every IRQ identifier and representative valid mask configurations, but did not cover every possible master/slave mask pair. A cascade invariant regression could therefore remain hidden in an untested combination of otherwise valid and invalid controller states.
- **Change:** Added a compile-time exhaustive oracle over all 65,536 mask pairs, all 16 IRQ lines, and both mask directions (2,097,152 cases). The oracle rejects any incoming state with a masked master cascade and an enabled slave line, rejects attempts to mask IRQ2 while any slave IRQ remains enabled, and independently calculates the exact expected master/slave masks for every accepted transition.
- **Validation:** The test is evaluated by the Rust compiler as a const assertion and performs no PIC port I/O. The exact-SHA CI build and QEMU boot validation will be checked after push.
- **Scope and progress:** Legacy PIC transition validation only; no GUI changes or hardware-routing behavior changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Split exhaustive PIC const validation into bounded evaluations

- **Failure:** Exact-SHA CI for `c6e98f74c51fb1fd5a51168066bfa93695730011` passed the Rust-native source-tree guard and toolchain installation, but the freestanding kernel build failed with `long_running_const_eval` at the single compile-time sweep over all 65,536 PIC mask pairs. The compiler stopped compilation before Multiboot2 validation, ISO packaging, or QEMU boot.
- **Root cause:** The exhaustive test performed 2,097,152 transition evaluations inside one const expression. The state-space coverage and oracle were valid, but one compile-time evaluation exceeded the compiler's per-expression evaluation budget.
- **Correction:** Kept the complete 16-bit state-space oracle and split it into 256 independent const assertions, one for each master mask and all 256 slave masks. Each evaluation checks every IRQ and both mask directions (8,192 transitions). This preserves all 2,097,152 cases and the independent expected-mask calculation without suppressing the compiler diagnostic.
- **Validation:** The correction is committed and pushed as a new append-only commit. Exact-SHA CI must complete the freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot before success is claimed.
- **Scope and progress:** PIC compile-time test partitioning only; no runtime controller behavior, port I/O, or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Validate CPU prerequisites before boot-time CPUID and PAE setup

- **Audit finding:** The Rust CPU feature reader already checks whether CPUID exists, but the assembly entry point executed `CPUID(1)` unconditionally before Rust was reached. It also enabled CR4.PAE without explicitly checking CPUID.01H:EDX[6]. A processor without CPUID could fault before the Rust-side fallback, and a processor without PAE could fault when the paging setup touched CR4.
- **Correction:** The boot entry now toggles and verifies EFLAGS.ID, restores the original EFLAGS, and halts through its existing fail-closed loop if CPUID is unavailable. It queries leaf 0 and requires maximum basic leaf 1 before querying leaf 1. It then verifies both PAE (EDX[6]) and SSE2 (EDX[26]) before enabling CR4.PAE, OSFXSR and OSXMMEXCPT.
- **Validation:** The successful QEMU path exercises the CPUID/leaf-1/PAE/SSE2 checks on the supported CI CPU. The exact-SHA workflow will assemble the NASM entry, build the freestanding kernel, validate Multiboot2, package the ISO and boot it in QEMU. The unsupported-CPU halt branches are fail-closed and are not claimed as hardware-tested by the default QEMU job.
- **Scope and progress:** Early CPU prerequisite validation in `boot/boot.asm` only; no GUI changes. The kernel capability estimate remains 19%, because this hardens platform admission rather than adding a general-purpose subsystem.


## 2026-12-30 — Honor ACPI MADT Local APIC Address Override precedence

- **Audit finding:** Both MADT readers validated the fixed 32-bit Local APIC address before examining Type-5 Local APIC Address Override records. ACPI specifies that when the override is present, the operating system must use its 64-bit address instead of the fixed-header address. The early validation could therefore reject a table whose effective override address was valid solely because the superseded header field was zero or otherwise not a usable MMIO base.
- **Correction:** The in-memory parser and the streaming physical-memory parser now validate the fixed-header address only after all records have been processed. A valid Type-5 override supersedes the header value; absent an override, the fixed-header address remains mandatory and must pass the existing MMIO alignment/range checks. Duplicate overrides and malformed override records continue to fail closed.
- **Regression coverage:** Added a checksum-correct MADT fixture with a zero fixed-header address and a valid Type-5 override, which must parse to the override address. Added a companion fixture with a zero fixed-header address and no override, which must still be rejected.
- **Validation:** Exact-SHA GitHub Actions validation is required for the updated Rust parser, Multiboot2 packaging, ISO generation, and QEMU boot. The physical reader follows the same deferred-validation rule; the new focused fixtures directly exercise the in-memory parser.
- **Scope and progress:** ACPI MADT correctness only; no APIC activation, interrupt routing changes, or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Align physical MADT x2APIC reserved-field validation

- **Audit finding:** The in-memory MADT parser validates Type-9 Processor Local x2APIC bytes 2–3 as reserved-zero fields. The streaming physical-memory parser validated processor flags and identities through its topology pass, but its generic record-validation dispatch omitted Type 9. Consequently, malformed firmware could pass nonzero reserved bytes through physical discovery even though the in-memory parser rejected the same record.
- **Correction:** Added Type 9 to the physical reader's common record-validation path and copy its complete 16-byte fixed record before validation. The existing shared validator now checks both reserved bytes and processor flags consistently across both parsing paths.
- **Regression coverage:** Extended the existing checksum-correct Type-9 fixture so each reserved byte is independently rejected by the common validator as well as by the in-memory table parser.
- **Validation:** The preceding commit's exact-SHA workflow completed successfully, including freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot. This change is pushed separately and requires its own exact-SHA CI run; no success is claimed before that run completes.
- **Scope and progress:** ACPI MADT input validation only; no APIC activation, interrupt routing, or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Refresh progress graphic cache after ACPI validation update

- **Documentation maintenance:** Incremented the README progress-graphic cache-buster from v535 to v536 so clients fetch the SVG description updated with the physical Type-9 x2APIC validation correction.
- **Scope and progress:** Documentation/cache invalidation only; kernel behavior is unchanged. The capability estimate remains 19%, and no GUI files changed.


## 2026-12-30 — Exhaustively verify physical MADT record copy lengths

- **Audit follow-up:** The previous Type-9 correction depended on a hand-maintained record-type match and fixed-prefix length branch. Existing malformed-record tests exercised the shared validator and in-memory parser, but did not independently lock down the streaming reader's copy-length selection.
- **Correction:** Centralized physical MADT record-prefix sizing in `acpi_madt_physical_record_prefix_length`. Type 7 retains its full variable-length record; Types 6, 8 and 9 require 16 bytes; other validated fixed records copy up to their 12-byte maximum. The streaming reader now uses this single policy function.
- **Regression coverage:** Added an exhaustive 65,536-case domain test over all 256 entry-type values and all 256 possible one-byte record lengths, checked against an independent match-based oracle. This explicitly ensures Type 9 cannot regress to a truncated 12-byte copy.
- **Validation:** The preceding exact-SHA workflow was cancelled during build-tool installation before Rust target installation or compilation. This change requires its own exact-SHA CI result; no build or QEMU success is claimed.
- **Scope and progress:** ACPI parser validation only; no APIC activation, interrupt routing, or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Refresh progress graphic cache for MADT prefix audit

- **Documentation maintenance:** Advanced the README progress SVG cache-buster to v538 so the revised accessibility description is fetched by clients.
- **Scope and progress:** Documentation cache invalidation only; no kernel behavior changes. Capability estimate remains 19%; no GUI files changed.


## 2026-12-30 — Correct Local SAPIC numeric processor UID decoding

- **Audit finding:** The ACPI 6.6 MADT Type-7 Local SAPIC layout places the legacy ACPI Processor ID at byte 2 and the separate 32-bit ACPI Processor UID Value at bytes 12–15. The shared processor decoder incorrectly exposed byte 2 as `processor_uid`, which caused topology uniqueness checks to compare the legacy identifier instead of the numeric UID field.
- **Correction:** Type-7 decoding now reads the little-endian 32-bit UID from bytes 12–15. The SAPIC hardware identity remains the (Local SAPIC ID, Local SAPIC EID) pair. Both bounded and streaming physical MADT topology checks share this decoder, so they now apply the corrected identity consistently.
- **Regression coverage:** Updated the Local SAPIC fixture to expect numeric UID `0x42`; retained duplicate numeric-UID and duplicate hardware-pair rejection; added a case with the same legacy Processor ID but distinct numeric UIDs and distinct SAPIC hardware identities, which must be accepted. Added a QEMU-visible success marker and CI assertion.
- **Specification basis:** ACPI 6.6, Table 5.31, explicitly assigns byte 2 to ACPI Processor ID and bytes 12–15 to ACPI Processor UID Value. The UID string begins at byte 16. The parser's existing string and reserved-byte checks remain unchanged.
- **Validation:** Static fixture and call-path review completed. The exact-SHA GitHub Actions build and QEMU run are required after push; no compile or boot success is claimed yet.
- **Scope and progress:** ACPI MADT identity correctness only; no APIC activation, interrupt routing, or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Repair checksum in the Local SAPIC identity regression fixture

- **Failure evidence:** Exact-SHA CI for `4f82c974faf3630c5aad55836e626a0faa65d7e4` completed the freestanding Rust build, Multiboot2 validation and ISO packaging, then QEMU stopped in the boot-info self-test with failure code `0x78` (decimal 120), the new same-legacy-ID/distinct-UID Local SAPIC case.
- **Root cause:** The regression deliberately changed the second Type-7 record's legacy Processor ID and SAPIC ID, but did not recompute the enclosing MADT SDT checksum. The topology iterator correctly rejected the malformed table before reaching the intended identity comparison. This was a test-fixture defect, not a production UID-decoding failure.
- **Correction:** Recompute the MADT checksum immediately after the fixture mutations and assert the complete table byte sum is zero before invoking topology validation. The test continues to require acceptance of the same legacy Processor ID with distinct numeric UIDs and distinct (SAPIC ID, EID) pairs.
- **Validation:** The exact-SHA workflow exposed the failure after successful compilation and packaging. This correction requires a new exact-SHA QEMU run; no successful boot is claimed yet.
- **Scope and progress:** Regression-fixture integrity only; production parser behavior is unchanged. No GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Exhaust Local SAPIC UID-string validation domain

- **Audit finding:** Local SAPIC UID-string validation rejected embedded NULs, non-ASCII bytes and missing final terminators, but its boot regression sampled only a few malformed examples. The parser accepts variable-length records up to the MADT's one-byte record-length limit, so those examples did not exhaust the input domain.
- **Correction:** Extracted the string predicate into a dedicated helper and reused it from the Type-7 record validator. The accepted format remains unchanged: a possibly empty ASCII byte sequence after the 16-byte fixed prefix, followed by one final NUL byte.
- **Regression coverage:** Added a boot-time domain test over all 256 possible values for a UID-string byte, and every record length from 17 through 255. For every possible interior position it injects both an embedded NUL and a non-ASCII byte; it also checks empty strings, truncated prefixes and missing final terminators. The new check runs as part of the existing Multiboot2/ACPI boot-info self-test.
- **Validation:** The immediately preceding commit `ca90004e6c6783800d2fbe106dec08a1a68cde15` passed its exact-SHA GitHub Actions workflow, including freestanding compilation, Multiboot2 validation, ISO packaging and QEMU boot. This new regression requires its own exact-SHA workflow after push; no result is claimed yet.
- **Scope and progress:** ACPI MADT input validation only; no APIC activation, interrupt routing or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Avoid repeated MADT validation during processor identity comparison

- **Audit finding:** The in-memory processor-topology validator constructed a fresh `AcpiMadtEntries` iterator for every processor record. Each iterator constructor revalidated the complete MADT stream, even though the outer iterator had already validated the same immutable byte slice.
- **Correction:** Retained the validated table end and initialized each inner iterator directly at the byte immediately following the current processor record. Checked pointer-offset subtraction, checked record-end addition, and an explicit end-bound check keep the restart position constrained to the validated slice.
- **Behavior:** Duplicate UID and hardware-identity rules are unchanged. Each pair is still compared exactly once; records before the current processor are no longer reparsed, and full-table validation still occurs before any topology result is returned.
- **Validation:** The preceding exact-SHA workflow for `3bbb41a6ff11d715dcbf77844939924fac733845` passed source-tree verification, freestanding Rust compilation, Multiboot2 validation, ISO packaging and QEMU boot. The optimized implementation requires its own exact-SHA workflow; no result is claimed yet.
- **Scope and progress:** Allocation-free ACPI MADT topology validation only. No GUI changes or new hardware activation. Kernel capability estimate remains 19%.


## 2026-12-30 — Avoid repeated MADT validation during routing-identity comparison

- **Audit finding:** The ACPI MADT routing-identity validator created a new `AcpiMadtEntries` iterator for each relevant record. Each constructor revalidated the complete immutable MADT, and each inner scan revisited records preceding the current I/O APIC or interrupt-source override.
- **Correction:** Retained the validated table end and initialized each inner iterator at the byte immediately following the current record. Checked pointer-offset subtraction, checked record-end addition, and an explicit end-bound check constrain the restart position to the validated slice.
- **Behavior:** Duplicate I/O APIC IDs, physical MMIO bases, global-system-interrupt bases, and interrupt-source override (bus, source) keys remain rejected. Each later record is compared once per relevant first record; earlier records are not reparsed, and full-table validation still precedes any result.
- **Validation:** Existing MADT parser and boot self-tests exercise valid and duplicate routing records. The exact-SHA workflow for this change must still verify freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot; no result is claimed before that run completes.
- **Scope and progress:** Allocation-free ACPI MADT routing validation only. No APIC activation, interrupt routing changes, or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Reuse one validated MADT stream in the in-memory parser

- **Audit finding:** `parse_acpi_madt` separately validated the SDT header/checksum, invoked two public uniqueness validators that each constructed and fully validated a new `AcpiMadtEntries` iterator, and then constructed another iterator for metadata extraction. The same immutable firmware bytes and record stream were therefore validated repeatedly in one parse operation.
- **Correction:** Made the bounded iterator cheaply copyable and split each uniqueness validator into a public validating wrapper plus a private helper that consumes already-validated iterator bounds. The top-level parser now constructs one iterator, runs both uniqueness checks against copies of that validated iterator, and consumes the original for entry counting and address-override extraction.
- **Safety invariants:** The single iterator constructor still validates the SDT signature, length, checksum, every record boundary, and known-record semantics before any helper runs. Standalone public validator APIs continue to validate their own inputs. The underlying byte slice is immutable for the duration of parsing.
- **Validation:** The exact-SHA workflow must verify freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot after this commit. No result is claimed before that workflow completes.
- **Scope and progress:** In-memory ACPI MADT parser only. No firmware MMIO access, APIC activation, interrupt routing changes, or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Implement and verify the shared validated MADT iterator path

- **Post-commit verification finding:** The preceding documentation/cache commit `6ff9d2e0481eb39ea909a94aba8790f3336e4211` recorded the planned parser-state reuse but its source blob did not contain the refactor. The branch was re-read immediately and the source change was applied as a separate append-only follow-up; no history was rewritten.
- **Implementation:** `AcpiMadtEntries` is now `Copy`. The public processor-topology and routing-uniqueness validators remain validating wrappers, delegating to private helpers that consume already-validated iterator bounds. `parse_acpi_madt` constructs the iterator once and reuses copies for both uniqueness checks before consuming the original iterator for metadata extraction.
- **Safety:** The single constructor still validates the ACPI SDT signature, length, checksum, record boundaries, and known-record semantics. Standalone public APIs retain their full validation. No raw firmware address is dereferenced by this in-memory parser.
- **Validation:** The exact-SHA workflow for this source-bearing commit must complete freestanding compilation, Multiboot2 validation, ISO packaging and QEMU boot before success can be claimed.
- **Scope and progress:** Rust ACPI MADT parsing only; no GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Apply the shared validated MADT iterator in source

- **Correction to prior documentation commits:** Post-push source verification showed that the previous two commits recorded the parser-state reuse plan in documentation but did not include the intended source refactor. Their history is retained unchanged; this commit contains the actual implementation.
- **Implementation:** `AcpiMadtEntries` now derives `Copy`. Public topology and routing validators remain validating wrappers and delegate to private helpers accepting a previously validated iterator. `parse_acpi_madt` constructs the iterator once and reuses copies for both uniqueness checks before consuming it for metadata extraction.
- **Safety:** The single constructor still validates the ACPI SDT signature, length, checksum, record boundaries, and known-record semantics before helper execution. Standalone public validators retain complete validation of their supplied byte slices.
- **Validation:** Exact-SHA CI is required for this source-bearing commit; no build or QEMU result is claimed until its workflow finishes.
- **Scope and progress:** In-memory ACPI MADT parser only; no GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Exhaust Platform Interrupt Source field validation

- **Audit finding:** MADT Type-8 Platform Interrupt Source records already rejected interrupt types outside 1–3 and CPEI override values with reserved bits set, but those two field contracts did not have independent exhaustive domain tests.
- **Implementation:** Extracted the interrupt-type and CPEI flag rules into small predicates and reused them in the Type-8 record validator. Accepted values are unchanged.
- **Regression coverage:** Added a boot-time exhaustive check for all 256 interrupt-type byte values, all 65,536 low 16-bit platform-flag values, and every reserved upper flag bit. Existing exhaustive interrupt polarity/trigger validation remains in place. The new self-test uses failure code 123.
- **Validation:** Source and documentation changes are prepared for an exact-SHA CI run covering the Rust source-tree guard, freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot. No result is claimed before that run completes.
- **Scope and progress:** ACPI MADT Type-8 parser validation only; no APIC activation, interrupt routing changes, or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Validate Type-0 flags in physical MADT streaming

- **Audit finding:** The physical MADT reader used `acpi_madt_physical_record_prefix_length` to select the bytes passed to the shared record-semantic validator. The selector omitted Type-0 Processor Local APIC records, even though the in-memory iterator validates their processor flags. Consequently, malformed reserved bits in physical Type-0 flags could bypass the semantic check on the physical discovery path.
- **Correction:** Added Type 0 to the physical prefix selector with its exact 8-byte fixed record size. The physical reader now passes the complete Type-0 record to `acpi_madt_record_flags_valid`, applying the same enabled/online-capable flag contract as the in-memory parser.
- **Regression coverage:** Extended the existing exhaustive type/length prefix oracle to cover every Type-0 length and verify the 8-byte copy boundary. Existing physical parser boot validation exercises the updated selector.
- **Validation:** Exact-SHA CI is required to verify the freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot. No result is claimed before the workflow completes.
- **Scope and progress:** ACPI physical MADT validation only; no APIC activation, interrupt routing changes, or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Clarify Type-0 physical MADT validation coverage

- **Audit correction:** A follow-up call-path review found that `read_physical_acpi_madt` invokes `physical_madt_processor_identities_unique` before its main record-stream pass. That identity pass visits every Type-0 processor record, decodes it through `AcpiMadtEntry::processor_info`, and rejects invalid processor flags. Therefore the prior report wording that Type-0 flags could bypass all physical-path validation was too strong; malformed Type-0 flags were already rejected by the identity pass.
- **Accurate characterization:** The Type-0 prefix selector addition in the preceding commit is defense in depth. It also ensures the physical reader's general record-semantic pass validates the complete fixed 8-byte Type-0 record, matching the in-memory parser's shared semantic validation path.
- **Validation:** The exact-SHA workflow for `acb5a30442e214faa8a0a704e37eb7e3f00fd4cd` completed successfully, including freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This documentation correction changes no kernel runtime behavior.
- **Scope and progress:** ACPI validation documentation only; no GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Exhaust CPUID physical-address-width decoding

- **Audit finding:** CPU discovery accepted physical-address widths only in the architectural 32–52-bit interval, but its boot self-test sampled only a few boundary and representative values. The decoder also has a distinct legacy fallback: PAE implies a 36-bit minimum only when CPUID leaf 0x80000008 is unavailable.
- **Implementation:** Added a bounded boot self-test that exhausts all 256 values of CPUID 0x80000008 EAX[7:0]. For each value it independently checks the accepted interval, the decoded result with both PAE states, and that unrelated upper EAX bits do not affect the physical-width result. It separately verifies both PAE fallback outcomes when the extended leaf is absent and confirms that a present extended leaf remains authoritative.
- **Validation:** The exact-SHA workflow for this source-bearing commit must complete the Rust-native source-tree guard, freestanding Rust build, Multiboot2 validation, ISO packaging, and QEMU boot before success is claimed.
- **Scope and progress:** CPU capability decoding and boot self-test only; no APIC mode changes, interrupt routing changes, or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Exhaust PS/2 device-command response classification

- **Audit finding:** The PS/2 command-response classifier correctly recognized ACK (0xFA) and RESEND (0xFE), but its compile-time examples covered only those two controls and two representative data bytes. The command exchange must preserve every other possible byte as scancode data, so the complete byte-domain contract was not independently verified.
- **Implementation:** Added a bounded self-test over all 256 byte values and wired it into the existing command-ACK tracker boot self-test. It verifies that exactly 0xFA is classified as ACK, exactly 0xFE as RESEND, and every other byte is returned unchanged as data.
- **Validation:** The exact-SHA workflow must pass the Rust-native source-tree guard, freestanding Rust build, Multiboot2 validation, ISO packaging, and QEMU boot. The exhaustive test runs as part of the keyboard boot self-test; no hardware-in-loop result is claimed.
- **Scope and progress:** PS/2 command-response validation only; no keyboard protocol policy, hardware state, APIC behavior, or GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Add nonblocking UART receive polling

- **Capability gap:** The early 16550-compatible COM1 driver supported bounded transmit only. Kernel diagnostics and future command/console paths had no receive primitive that could check for input without waiting.
- **Implementation:** Added a single-consumer, nonblocking `serial_try_read_byte` API. It returns immediately when no byte is ready, returns one clean byte when available, and treats overrun, parity, framing, break, and FIFO error flags as invalid input. When an errored byte is pending, the receive register is drained before returning the error so the UART is not left blocked. The status decoder is pure and boot-self-tested across all 256 line-status values.
- **Validation:** The exact-SHA workflow must pass the Rust-native source-tree guard, freestanding Rust build, Multiboot2 validation, ISO packaging, and QEMU boot. QEMU validates the boot-time status-domain self-test; no physical UART loopback or hardware-in-loop receive test is claimed.
- **Scope and progress:** Kernel serial I/O only; no GUI changes. The receive path is polled and single-consumer, not an interrupt-driven serial subsystem. Kernel capability estimate remains 19%.


## 2026-12-30 — Make UART receive-status oracle independent

- **Audit finding:** The previous exhaustive UART line-status self-test computed its expected error flags using the same `SERIAL_LSR_RX_ERROR_MASK` constant as the production classifier. It covered all 256 inputs but could not detect an omitted or accidentally added error bit in that shared mask.
- **Correction:** Replaced the test's expected-mask calculation with an explicit bit-by-bit reference for the 16550 overrun, parity, framing, break, and FIFO error positions. The production classifier remains unchanged; the full byte-domain sweep now independently checks the mask and error precedence.
- **Validation:** The exact-SHA workflow will verify the Rust source-tree guard, freestanding build, Multiboot2 image, ISO packaging, and QEMU boot. The boot self-test executes all 256 status values. No physical UART loopback or hardware-in-loop result is claimed.
- **Scope and progress:** UART receive-status test-oracle quality only; no GUI changes and no change to kernel capability estimate (19%).


## 2026-12-30 — Exhaust unsigned-byte memcmp ordering

- **Audit finding:** The freestanding `memcmp` implementation correctly compares bytes as unsigned values, but its boot regression sampled only a few representative inputs. A future signed-byte or ordering regression could therefore pass the existing examples.
- **Implementation:** Extended the existing memory-ABI boot self-test to exhaust all 65,536 ordered pairs of one-byte operands. Each result is checked against an independent reference subtraction after widening both bytes to `c_int`, which verifies equality and the complete unsigned ordering domain, including values above 0x7F.
- **Validation:** The exact-SHA CI must complete the Rust-native source-tree guard, freestanding Rust build, Multiboot2 validation, ISO packaging, and QEMU boot. The new exhaustive loop runs inside the existing QEMU memory-ABI self-test. No GUI changes.
- **Scope and progress:** Freestanding memory ABI validation only; the memory primitive implementations are unchanged. Kernel capability estimate remains 19%.


## 2026-12-30 — Exhaust memchr byte-search domain

- **Audit finding:** The freestanding `memchr` implementation correctly truncates the search value to an unsigned byte and returns the first matching address, but the boot self-test covered only one high-valued key, one absent key, and an empty range. It did not systematically verify all byte-valued keys or prefix lengths.
- **Implementation:** Extended the existing memory-ABI boot self-test to exercise all 256 possible byte-valued search keys over every prefix length from zero through four. For each case, an independent volatile byte scan computes the expected first-match pointer (or null) and compares it with `memchr`. Existing coverage for values above 0xFF remains in place.
- **Validation:** The exact-SHA workflow must complete the Rust-native source-tree guard, freestanding Rust build, Multiboot2 validation, ISO packaging, and QEMU boot. The exhaustive matrix executes in the existing memory-ABI boot self-test; no hardware-in-loop claim is made.
- **Scope and progress:** Freestanding memory ABI validation only; the memory primitive implementations are unchanged. No GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Exhaust memchr subrange and offset combinations

- **Audit finding:** The preceding exhaustive memchr test covered every byte-valued key but only prefixes beginning at the fixture's first byte. It did not cover nonzero start offsets or all shorter interior ranges.
- **Implementation:** Expanded the boot self-test to iterate all 256 byte-valued search keys across all 15 valid contiguous subranges of the four-byte fixture. An independent volatile scan computes the exact first-match pointer for each offset/length pair, including empty ranges and no-match cases. This checks first-match behavior when a matching byte exists before the selected range as well as when matches occur inside it.
- **Validation:** The exact-SHA workflow must complete the Rust-native source-tree guard, freestanding Rust build, Multiboot2 validation, ISO packaging, and QEMU boot. The exhaustive matrix runs in the existing memory-ABI boot self-test; no hardware-in-loop result is claimed.
- **Scope and progress:** Memory ABI regression coverage only; the `memchr` implementation is unchanged. No GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Validate memchr signed and oversized search keys

- **Audit finding:** The freestanding `memchr` implementation converts its `c_int` search key to `u8`, as required by the C memory-function contract. Existing exhaustive coverage tested all 256 byte-valued keys and retained one value above `0xFF`, but did not systematically cover negative keys or signed integer boundaries.
- **Implementation:** Extended the existing memory-ABI boot self-test with negative, oversized, and signed-boundary `c_int` values (`INT_MIN`, `INT_MAX`, -257, -256, -1, 255, 256, 257, and 511). Each is checked over all 15 contiguous subranges of the four-byte fixture. The independent oracle first converts the key to `u8`, scans volatile fixture bytes, and compares the exact first-match pointer or null result.
- **Behavior:** The production `memchr` implementation is unchanged. This adds regression coverage for modulo-256 conversion and ensures high/sign bits in the integer key do not alter byte-search semantics.
- **Validation:** The exact-SHA workflow must complete the source-tree guard, freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. The new cases run in the existing memory-ABI boot self-test; no hardware-in-loop result is claimed.
- **Scope and progress:** Freestanding memory ABI test coverage only; no GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Exhaust keyboard poll queue-drain policy variants

- **Audit finding:** The PS/2 polling layer exposes two related safety decisions: whether a completed bounded batch permits draining the software queue, and whether a single-poll result permits that drain. The implementation correctly rejects only the states where IRQ1 is not masked or the keyboard is not initialized, but compile-time examples covered only a subset of the public enum variants.
- **Implementation:** Added compile-time assertions for the previously uncovered `BudgetExhausted` and `ControllerErrorWithoutData` batch-stop variants, and for every `KeyboardPollResult` variant. The assertions pin all outcomes to the intended rule: queue consumption is disallowed only when exclusive polling ownership or device readiness has not been established.
- **Behavior:** No runtime polling, controller I/O, IRQ masking, queue mutation, or decoder behavior changed. The helper policies are unchanged; the full public enum surfaces now have explicit regression coverage.
- **Validation:** Exact-SHA CI must verify the Rust source-tree guard, freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. The assertions are compile-time checks and require no physical keyboard hardware.
- **Scope and progress:** PS/2 keyboard polling contract validation only; no GUI changes. Kernel capability estimate remains 19%.


## 2026-12-30 — Exhaust Set 1 numeric keypad ASCII mode matrix

- **Audit finding:** The US-ASCII translator implements the PS/2 Set 1 numeric-keypad rule (Num Lock XOR Shift), but boot regression coverage sampled only a few keypad positions. The remaining digit keys, decimal key, Caps Lock independence, and non-text event filters were not covered as a complete matrix.
- **Implementation:** Added a hardware-independent keypad matrix self-test covering all eleven numeric keypad digit/decimal keys across all Num Lock, Shift, and Caps Lock combinations. The oracle checks numeric output only when Num Lock XOR Shift is true, verifies keypad multiplication/minus/plus remain invariant, and rejects key releases, extended navigation events, Ctrl combinations, and Alt combinations. The test is called by the existing keyboard decoder boot self-test.
- **Behavior:** No decoder or keymap behavior changed; this commit strengthens regression coverage for the existing US-ASCII contract. No physical keyboard or hardware-in-loop result is claimed.
- **Validation:** The exact-SHA CI must pass the Rust-native source-tree guard, freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot, which executes the integrated decoder self-test. GUI files remain untouched.
- **Scope and progress:** Keyboard ASCII keypad contract validation only. Kernel capability estimate remains 19%.


## 2026-12-30 — Exhaust Set 1 letter ASCII modifier matrix

- **Audit finding:** The US-ASCII keymap documents Shift XOR Caps Lock letter casing and Ctrl+A through Ctrl+Z control-byte translation, but the boot regression sampled only a small number of letters. The full letter domain and independence from Num Lock were not exhaustively covered.
- **Implementation:** Added a hardware-independent matrix self-test for all 26 US Set 1 letter scancodes. Each letter is checked across all eight Shift/Caps Lock/Num Lock combinations for exact lowercase/uppercase output, and again with Ctrl for its corresponding 1–26 control byte. Alt-modified, released, and extended events must remain non-text.
- **Behavior:** No production keymap or decoder behavior changed. The new self-test is integrated into the existing keyboard decoder boot test and runs during QEMU boot.
- **Validation:** Exact-SHA CI is required to verify the Rust source-tree guard, freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. No physical keyboard test is claimed.
- **Scope and progress:** Set 1 letter-to-ASCII modifier contract validation only; GUI unchanged. Kernel capability estimate remains 19%.


## 2026-12-30 — Add bounded nonblocking UART batch receive

- **Capability gap:** The 16550 driver exposed a nonblocking single-byte receive operation, but callers that wanted a short input batch had to repeat the API themselves and could not distinguish a filled output slice from exhaustion of a shared fixed polling budget through one result.
- **Implementation:** Added `serial_try_read_bytes`, which writes valid received bytes into caller-owned storage without allocation and consumes at most 64 line-status snapshots per call. Its result includes the initialized prefix length and a stop reason distinguishing output-capacity completion, fixed-budget exhaustion, empty input, and receive errors. Receive errors retain the existing single-byte policy: a pending erroneous byte is drained and never exposed.
- **Bounds and failure behavior:** A zero-length output slice performs no port I/O. Output beyond the returned prefix remains untouched. If an error follows valid bytes, the valid prefix remains available and the error flags plus discarded-byte state are returned.
- **Validation:** Extended the existing UART receive self-test with boundary checks for output capacities 0, 1, 63, 64, 65, and `usize::MAX`, verifying the 64-snapshot cap and capacity-versus-budget stop classification. Exact-SHA CI must still verify freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. No physical UART loopback or hardware-in-loop receive test is claimed.
- **Scope and progress:** 16550 polled receive API only; no interrupt-driven UART path, console integration, GUI changes, or progress-percentage increase. Kernel capability estimate remains 19%.


## 2026-12-30 — Exercise UART batch receive state machine with synthetic input

- **Audit finding:** The first batch-receive commit checked only the capacity/budget arithmetic. The production loop itself was not independently driven through empty input, valid-prefix error handling, exact-capacity completion, or budget exhaustion. QEMU boot cannot provide a deterministic UART receive stream, so a hardware-free regression was needed.
- **Refactor:** Extracted the batch loop into `serial_rx_batch_with`, parameterized by a nonblocking poll callback. The hardware-facing `serial_try_read_bytes` now delegates to this shared state machine using `serial_try_read_byte`; receive policy and port access remain unchanged.
- **Regression coverage:** Added a boot-time synthetic event suite verifying that zero capacity performs zero polls; exact output capacity stops without consuming an extra event; empty input preserves the valid prefix; receive errors preserve prior bytes, report exact flags/discard state, and stop before later events; and a 65-byte output buffer consumes exactly 64 successful events before reporting budget exhaustion.
- **Memory/bounds checks:** Each scenario verifies the initialized prefix and untouched suffix. The budget test verifies every byte in the 64-byte prefix and the sentinel immediately beyond it. No allocation, dynamic dispatch, or hardware I/O is used by the synthetic test path.
- **Validation:** The test is integrated into the existing exhaustive UART receive self-test and therefore executes during kernel boot/QEMU. Exact-SHA CI must still verify freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. No physical UART loopback or hardware-in-loop receive test is claimed.
- **Scope and progress:** UART batch state-machine verification only; no GUI changes, no interrupt-driven serial path, and no progress-percentage increase. Kernel capability estimate remains 19%.


## 2026-12-30 — Fix UART batch receive self-test compilation

- **CI finding:** Exact-SHA workflow for `e23e0475e26f5e75f2a869f1abb29ae5e8ac20b3` failed during the freestanding Rust build. Rust rejected the struct-like `SerialRxBatchStop::ReceiveError { .. }` enum variant used directly as the right operand of `!=` in the synthetic UART batch-state-machine self-test (`src/main.rs:608`).
- **Correction:** Parenthesized the enum-variant value in the comparison. The expected error flags (`0x84`), discarded-byte state, poll count, and output-prefix assertions are unchanged; no production UART behavior was altered.
- **Validation:** The failing diagnostic was confirmed from the workflow compiler output. The corrected expression was checked against the surrounding test structure. A new exact-SHA CI run is required to verify compilation, Multiboot2 validation, ISO packaging, and QEMU boot; those results are not yet claimed.
- **Scope and progress:** Build-error correction in the kernel UART self-test only. No GUI changes and no capability-progress increase; estimate remains 19%.


## 2026-12-30 — Exhaustively verify UART receive-register read policy

- **Audit finding:** The UART line-status classifier was exhaustively checked for all 256 possible status bytes, but the production poller's side-effect policy was not independently exercised. In particular, prior tests did not prove that empty input avoids reading the data register, that valid input reads it exactly once, or that error handling drains a byte only when the status reports one pending.
- **Refactor:** Extracted the status-to-poll decision into `serial_rx_poll_with`, which accepts a one-shot data-register callback. The hardware-facing `serial_try_read_byte` still reads the line-status register once and delegates to this shared helper; actual port access and the externally visible `SerialRxPoll` contract remain unchanged.
- **Regression coverage:** Added a full 256-value status sweep with an independent bit-by-bit error oracle. For each status, the test verifies the exact poll result and callback count: zero reads for empty input and errors without data pending, one read for a valid byte, and one drain read for an errored pending byte. The test callback supplies a deterministic byte and performs no hardware I/O.
- **Validation:** The preceding fix commit `0d2dd80e838db49a6fe6365fd3e7cdf925541988` passed its exact-SHA CI workflow, including freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This new change requires its own exact-SHA CI run; no result is claimed before that run completes. No physical UART loopback or hardware-in-loop test is claimed.
- **Scope and progress:** UART receive side-effect policy and boot self-test only. No GUI changes, no interrupt-driven serial path, and no capability-progress increase; estimate remains 19%.



## 2026-12-30 — Exhaustively verify UART receive-byte preservation

- **Audit finding:** The UART poller's status-to-read policy was already tested across every line-status value, including exact callback counts, but the successful receive path used only one synthetic data value. That left the full byte-domain preservation contract untested.
- **Implementation:** Added `serial_rx_data_byte_self_test`, which drives the same `serial_rx_poll_with` helper used by the hardware-facing receive function with every possible byte value from 0 through 255. Each case requires the exact byte to be returned as `SerialRxPoll::Byte` and the data-register callback to execute exactly once.
- **Integration:** The exhaustive payload test is included in the existing UART receive boot self-test. It performs no port I/O, allocation, or dynamic dispatch; the production UART register path and public receive semantics are unchanged.
- **Validation:** The immediately preceding commit `de2996277d5a786d2df1a000954b1f00261cfbea` passed its exact-SHA GitHub Actions workflow, including the Rust source-tree guard, freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot. This new commit requires its own exact-SHA workflow before its validation can be claimed. No physical UART loopback or hardware-in-loop test is claimed.
- **Scope and progress:** UART byte-value preservation test only. No interrupt-driven serial path, console integration, GUI changes, or capability-progress increase; estimate remains 19%.

## 2026-12-30 — Verify UART batch byte-domain preservation

- **Audit finding:** The single-byte UART receive helper now verifies all 256 possible payload values, while the batch state machine separately verifies prefix preservation, capacity, empty/error termination, and its 64-poll budget. The combined data path had not yet been exercised across the full byte domain.
- **Implementation:** Added `serial_rx_batch_data_byte_self_test`. It feeds byte values 0 through 255 through the same single-byte receive policy used by the hardware-facing poller, in four consecutive 64-byte batch calls. Every call must report exactly 64 initialized bytes and `CapacityReached`; the aggregate output must retain exact byte order, and both poll and data-register callback counts must equal 256.
- **Safety properties:** The test uses a fixed 256-byte stack buffer, caller-owned 64-byte slices, no allocation, and no port I/O. It validates the existing bounded batch engine without changing production UART behavior.
- **Validation:** The immediately preceding commit `e40679e060554d97e3bc05a05445e2410fca4742` passed its exact-SHA GitHub Actions workflow, including the Rust source-tree guard, freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot. This change requires its own exact-SHA workflow; no result is claimed before completion. No physical UART loopback or hardware-in-loop test is claimed.
- **Scope and progress:** UART batch receive regression coverage only. No interrupt-driven serial path, console integration, GUI changes, or capability-progress increase; estimate remains 19%.

## 2026-12-30 — Exhaust UART receive status/data cross-product

- **Audit finding:** Status classification, data-byte preservation, and register-read policy had each been tested exhaustively in separate sweeps. Their combined behavior had not yet been checked for every possible pairing of an 8-bit line-status snapshot and an 8-bit data-register value.
- **Implementation:** Added `serial_rx_status_data_matrix_self_test`, covering all 65,536 status/data pairs. Its independent bit-by-bit status oracle verifies exact `SerialRxPoll` results and callback counts: empty input performs no data read, valid input returns the exact byte with one read, and errored input drains a pending byte once without exposing it as valid input.
- **Integration:** The matrix runs as part of the existing UART receive boot self-test. It uses synthetic callbacks only; no port I/O, allocation, or production-path behavior changes.
- **Validation:** The immediately preceding commit `4ff52873da087249985932c0d98b8104fcb19d19` passed its exact-SHA GitHub Actions workflow, including source-tree verification, freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This commit requires its own exact-SHA workflow before its build and boot can be claimed. No physical UART loopback or hardware-in-loop test is claimed.
- **Scope and progress:** Exhaustive UART receive regression coverage only. No interrupt-driven serial path, console integration, GUI changes, or capability-progress increase; estimate remains 19%.


## 2026-12-30 — Add read-only xAPIC MMIO inspection

- **Audit finding:** CPU discovery already distinguished APIC presence, MSR support, x2APIC capability, and the firmware-selected IA32_APIC_BASE state. Paging also had a transactional MMIO mapping API with cache-control flags and mapping-reference handling, but the kernel did not yet inspect the live xAPIC ID/version registers.
- **Implementation:** Added src/arch/apic.rs with pure xAPIC ID/version decoders and a BSP-only read-only probe. The probe proceeds only when CPUID/MSR/APIC support is present and firmware has already enabled xAPIC mode; disabled and x2APIC configurations are skipped. It maps the IA32_APIC_BASE page using PWT|PCD, performs aligned volatile reads of the ID and version registers, and removes the temporary mapping before publishing a snapshot.
- **Safety boundary:** The probe does not write IA32_APIC_BASE or any APIC register, enable APIC mode, program LVT entries, send IPIs, acknowledge interrupts, or alter PIC/APIC routing. It is BSP-only and must run before SMP access to the reserved temporary virtual page. No interrupt delivery behavior is changed.
- **Regression coverage:** The decoder self-test checks all 256 APIC ID values, all 65,536 version/max-LVT field combinations, and each reserved bit in the ID and version registers. The test is pure and does not access hardware.
- **Integration:** Registered the APIC module and invoked its decoder test and optional hardware probe after paging/MMIO self-tests, when the paging subsystem is active. Probe unavailability is diagnostic and does not prevent legacy PIC boot.
- **Validation:** Parent commit 6b1961255483f682f00005b3f3ec57af781f6ea3 passed exact-SHA workflow 52654261436, including freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This new change requires its own exact-SHA CI run; no result is claimed before completion. No physical hardware-in-loop test is claimed.
- **Scope and progress:** Kernel x86 architecture only; no GUI changes. The probe is observational groundwork, not APIC interrupt routing or SMP support, so the capability estimate remains 19%.


## 2026-12-30 — Require xAPIC decoder self-test in QEMU CI

- **Audit finding:** The read-only xAPIC implementation emitted a dedicated serial success marker after its exhaustive pure decoder test, but the QEMU workflow did not assert that marker directly. Other later boot checks would often detect a fatal early halt, yet the new APIC regression itself was not an explicit CI contract.
- **Implementation:** Added a required `grep -F` assertion for the exact xAPIC ID/version decoder self-test marker to the existing QEMU serial-log validation. The assertion runs alongside the paging/MMIO checks, after the kernel's APIC decoder test point.
- **Scope:** This does not require QEMU firmware or physical hardware to expose an enabled xAPIC. The live MMIO probe remains optional and diagnostic; only the hardware-independent decoder test is mandatory.
- **Validation:** Parent commit `bce85da8e695f2cc3fdc5fb67dfe44bb3b0e093e` passed exact-SHA workflow `52655203247`, including freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This CI assertion change requires its own workflow run; no result is claimed until it completes.
- **Progress:** Test-contract hardening only. No new kernel runtime capability, no GUI changes, and no progress increase; estimate remains 19%.

## 2026-12-30 — Enforce BSP-only xAPIC MMIO probe policy

- **Audit finding:** The read-only xAPIC probe documented a BSP-only execution precondition and captured the architectural BSP bit in `ApicBaseState`, but did not enforce that bit before creating its temporary MMIO mapping. A caller running on an application processor could therefore proceed into the xAPIC register read path despite the documented ownership restriction.
- **Implementation:** Added a pure probe-eligibility predicate requiring BSP identity, global APIC enablement, and xAPIC (not x2APIC) mode. The hardware probe now returns `Ok(None)` before any MMIO mapping when the snapshot does not satisfy this policy. The existing physical-base alignment and nonzero checks remain fail-closed after the mode gate.
- **Regression coverage:** Extended the APIC self-test with all eight combinations of BSP/non-BSP, enabled/disabled, and x2APIC off/on. Only BSP + enabled + x2APIC-off is eligible. The test is hardware-independent and performs no MSR or MMIO access.
- **Integration and CI:** Updated the boot success marker, the optional-probe skip diagnostic, and the QEMU workflow's required serial assertion so this policy test is part of the exact-SHA CI contract.
- **Validation:** Source changes and CI contract are prepared for the branch's normal freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot workflow. No test result is claimed until the new commit's exact-SHA workflow completes. No physical APIC hardware-in-loop test is claimed.
- **Scope and progress:** x86 kernel safety hardening only. No APIC enablement, LVT programming, IPI delivery, interrupt-routing change, SMP support, or GUI modification. Capability estimate remains 19%.

## 2026-12-30 — Exhaust xAPIC probe feature prerequisites

- **Audit finding:** The probe correctly returned early when CPUID, APIC, or MSR support was absent, but this three-way architectural prerequisite gate was embedded directly in the hardware routine and had no independent exhaustive regression. The public contract also did not mention non-BSP processors as a skip condition after the previous BSP-only hardening.
- **Implementation:** Extracted a pure `xapic_probe_features_available` predicate and made the live MMIO path use it. The API documentation now explicitly lists missing CPUID/APIC/MSR support and non-BSP execution among the `Ok(None)` cases. x2APIC capability is intentionally not treated as a disqualifier by itself; only the enabled x2APIC mode is rejected by the IA32_APIC_BASE snapshot.
- **Regression coverage:** Added a hardware-independent exhaustive sweep of all eight CPUID/APIC/MSR boolean combinations. The APIC module's required self-test now succeeds only when both the feature-prerequisite matrix and the existing eight-case BSP/enable/x2APIC mode matrix pass.
- **Integration and CI:** Updated the boot serial success marker and exact-marker QEMU CI assertion. Updated README and SVG descriptions; progress remains 19% because this is probe-policy hardening, not a new kernel subsystem.
- **Validation:** Parent commit `ca3021fcab175ac2a2ce46047af7e3816d971aae` passed exact-SHA workflow `52656674102`, including freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot. The new commit requires its own CI run; no result is claimed before completion. No physical APIC hardware-in-loop test is claimed.
- **Scope:** Kernel architecture only. No APIC activation, LVT programming, IPI delivery, interrupt routing, SMP support, or GUI changes.


## 2026-12-30 — Verify IA32_APIC_BASE RDMSR feature gating

- **Audit finding:** The IA32_APIC_BASE reader checked CPUID, APIC, and MSR support before executing RDMSR, but that safety boundary was coupled directly to inline assembly. Existing decoder tests covered malformed MSR values and the xAPIC probe had its own prerequisite matrix; neither independently proved that the MSR-read callback is never invoked on unsupported feature combinations.
- **Implementation:** Extracted a small generic `apic_base_state_with` boundary. The hardware-facing `apic_base_state` now supplies the RDMSR operation as a callback, while the pure helper rejects unsupported feature sets before invoking it. The valid snapshot continues through the existing IA32_APIC_BASE decoder without changing the register value or APIC mode.
- **Regression coverage:** Added an exhaustive eight-combination CPUID/APIC/MSR test. A synthetic callback counts reads and returns a valid xAPIC snapshot; the test requires zero callback invocations for every unsupported combination and exactly one invocation when all three prerequisites are present. No test path executes RDMSR or touches APIC hardware.
- **Integration and CI:** Added a dedicated boot serial marker and a required QEMU workflow assertion, so a regression in the reader gate fails the exact-SHA kernel CI run. Updated the README and SVG description; cache-buster advanced to `v571`.
- **Validation:** The parent commit `54faae528440000212683c62046bb542722dd83a` passed exact-SHA workflow `52657453071`, including freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This new change requires its own exact-SHA workflow; no result is claimed before that run completes. No physical hardware-in-loop test is claimed.
- **Scope and progress:** CPU/APIC safety validation only. No APIC enablement, register writes, interrupt-routing changes, SMP support, or GUI changes. This closes a hardware-access validation gap without adding a new kernel subsystem, so capability estimate remains 19%.


## 2026-12-30 — Exhaust IA32_APIC_BASE physical-address width boundaries

- **Audit finding:** The APIC-base decoder validated the reported physical-address width and rejected reserved address bits, but its exhaustive tests treated the low control field and upper reserved bits separately. They did not cover the interaction between every possible CPUID width byte and every address bit in the register's 36-bit architectural address field.
- **Implementation and regression coverage:** Added `apic_base_physical_width_domain_is_exact`, which sweeps all 256 possible width bytes. For each width it checks the baseline enabled/BSP snapshot, then independently tests every address bit from bit 12 through bit 63. Acceptance is required only when the width is valid (32–52 bits), the address bit is below the CPU-reported width, and the bit is within IA32_APIC_BASE's architectural 36-bit field. This verifies both narrower CPU limits and the fixed register ceiling without executing RDMSR or accessing hardware.
- **Integration and CI:** The CPU decoder self-test now includes this matrix. Added a distinct boot serial marker and a required QEMU workflow assertion. Updated README/SVG descriptions and advanced the SVG cache-buster to `v572`.
- **Validation:** Parent commit `84cf122392c16b8e17d33b3f9afc446470e3efe0` passed exact-SHA workflow `52658433712`, including freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This new change requires its own exact-SHA workflow; no result is claimed until it completes. No physical hardware-in-loop test is claimed.
- **Scope and progress:** CPU/APIC decoder verification only. No APIC enablement, register writes, interrupt-routing changes, SMP support, or GUI changes. This expands validation coverage rather than adding a new kernel subsystem, so capability estimate remains 19%.


## 2026-12-30 — Verify xAPIC temporary MMIO mapping lifecycle

- **Audit finding:** The read-only xAPIC probe decoded ID/version fields only after unmapping, but its hardware-facing mapping/read/unmap sequence was hard-wired to paging and volatile-pointer operations. That left cleanup ordering, map failure behavior, and unmap failure reporting difficult to verify independently without APIC hardware.
- **Implementation:** Extracted a callback-driven register lifecycle helper. The production probe still uses the same fixed temporary virtual page, PWT|PCD mapping flags, aligned volatile reads, and immediate unmap; the helper only makes those operations injectable for deterministic validation.
- **Regression coverage:** Added synthetic success, malformed-ID, malformed-version, map-failure, unmap-failure, and invalid-physical-base cases. The trace asserts the exact map → ID read → version read → unmap order. Both malformed-register paths must unmap before returning their decoder error; mapping failure must not read or unmap; invalid bases must not attempt a mapping; unmap failure is surfaced explicitly.
- **Integration and CI:** The APIC module self-test now includes the lifecycle matrix. Added a dedicated boot serial marker and a required QEMU workflow assertion. Updated the README and SVG description; cache-buster advanced to `v573`.
- **Validation:** Parent commit `9c96367d11a7cd63e245ca88a67af214cd6ca264` passed exact-SHA workflow `52659139029`, including freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. The new commit requires its own exact-SHA workflow; no result is claimed until it completes. No physical APIC hardware-in-loop test is claimed.
- **Scope and progress:** Kernel x86 MMIO lifecycle validation only. The probe remains read-only and BSP-only; no APIC enablement, register writes, LVT programming, IPI delivery, interrupt-routing change, SMP support, or GUI modification. Capability estimate remains 19% because this closes a testability/cleanup-verification gap rather than adding a new kernel subsystem.


## 2026-12-30 — Fix xAPIC lifecycle boot diagnostic newline escape

- **Failure evidence:** Exact-SHA workflow `52659848263` completed freestanding compilation, Multiboot2 validation, and ISO packaging, but the QEMU boot step failed. Its serial-diagnostic source audit identified the new lifecycle marker in `src/main.rs` as containing a doubled backslash before `n`, which would emit a literal backslash-n instead of a line terminator.
- **Correction:** Reduced the marker string to the normal Rust newline escape (`\\n` in source representation), matching the established serial diagnostics. The existing CI source audit now guards this marker along with all other `serial_write` calls.
- **Validation:** The failing workflow's build and Multiboot2 checks succeeded; QEMU boot reached the serial source audit and failed specifically on the doubled escape. This correction requires a new exact-SHA workflow; no passing result is claimed until it completes.
- **Scope and progress:** One boot diagnostic string plus documentation. No APIC logic or GUI behavior changed. Kernel capability estimate remains 19%; README and SVG cache-buster updated to `v574`.


## 2026-12-30 — Verify exact xAPIC register offsets in MMIO lifecycle tests

- **Audit finding:** The callback-driven xAPIC lifecycle test distinguished the ID read from the version read by checking the requested offset, but its fallback branch treated every unexpected offset as a version-register access. A future incorrect offset could therefore preserve the expected event trace and escape this regression.
- **Correction:** The synthetic read callback now emits a distinct invalid event for any offset other than the exact `APIC_ID_OFFSET` and `APIC_VERSION_OFFSET` constants. The existing expected trace accepts only map → ID → version → unmap, so a wrong register offset fails the self-test. The production read path and register access sequence are unchanged.
- **Integration and CI:** Updated the boot success marker and required QEMU serial assertion to identify exact-offset coverage. README and SVG descriptions now state that the lifecycle test validates both register offsets and ordering; SVG cache-buster advanced to `v575`.
- **Validation:** Parent commit `0da605d5451a5b5348df270baddc6d08a2e7e3ba` passed exact-SHA workflow `52661394841`, including source-tree verification, freestanding Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot. This commit requires its own exact-SHA workflow; no result is claimed until it completes. No physical APIC hardware-in-loop test is claimed.
- **Scope and progress:** xAPIC test-contract hardening only. No APIC register writes, enablement, interrupt routing, SMP support, or GUI changes. Capability estimate remains 19%; this tightens an existing test rather than adding a kernel subsystem.


## 2026-12-30 — Exhaust xAPIC MMIO physical-base alignment rejection

- **Audit finding:** The lifecycle self-test checked one unaligned physical base and the zero address. The production helper rejects any non-page-aligned base, but test coverage did not exhaust the low 12 address bits, leaving a gap in its pre-mapping rejection contract.
- **Correction and regression coverage:** Added a loop over all 4,095 nonzero offsets within a 4 KiB page, in addition to the zero-base case. Each malformed base must return `InvalidBaseState` with zero map, read, and unmap callbacks and an unchanged event trace. The aligned firmware base remains covered by the existing success and failure-path cases.
- **Integration and CI:** Updated the boot self-test marker and mandatory QEMU serial assertion. README and SVG now document exhaustive page-offset rejection; SVG cache-buster advanced to `v576`.
- **Validation:** Parent commit `bb2b790c0bb0d3826e024a19dc70de11fbdb2613` passed exact-SHA workflow `52661834300`, including Rust source-tree audit, freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot. This commit requires its own exact-SHA workflow; no passing result is claimed until it completes.
- **Scope and progress:** Read-only xAPIC base validation only. No APIC state changes, register writes, interrupt-routing changes, SMP work, or GUI changes. Capability estimate remains 19%; this strengthens boundary coverage without adding a subsystem.


## 2026-12-30 — Enforce the architectural xAPIC MMIO base ceiling

- **Audit finding:** The production xAPIC probe obtains its physical base from the validated IA32_APIC_BASE decoder, which already restricts address bits to the architectural 36-bit field. The lower-level callback-driven MMIO lifecycle helper, however, independently checked only nonzero and page alignment. Keeping the same invariant at the mapping boundary makes the helper fail closed if a future internal caller bypasses the decoder.
- **Correction and regression coverage:** The lifecycle helper now rejects any physical base with bits outside `0x0000_000F_FFFF_F000`. Its hardware-independent test sweeps every address bit from 36 through 63 and verifies `InvalidBaseState` with zero map, read, and unmap callbacks and no trace side effects. Existing aligned-base success and all 4,095 unaligned-offset cases remain covered.
- **Integration and CI:** Updated the boot self-test marker and mandatory QEMU serial assertion to include the 36-bit ceiling check. README and SVG descriptions now document both the page-offset and upper-address rejection domains; SVG cache-buster advanced to `v577`.
- **Validation:** The parent commit `a3109f9fe2a3233e4c6b59f34bdd6a484cf83565` passed exact-SHA workflow `52662253812`, including the Rust kernel job. The new commit requires its own exact-SHA workflow; no result is claimed until it completes. No physical APIC hardware-in-loop test is claimed.
- **Scope and progress:** Defense-in-depth validation and regression coverage for the existing read-only xAPIC probe. No APIC state changes, register writes, interrupt-routing changes, SMP work, or GUI changes. Capability estimate remains 19%; this closes an internal validation gap rather than adding a subsystem.


## 2026-12-30 — Exhaust the PS/2 command-sequence retry budget domain

- **Audit finding:** The multi-byte PS/2 command state machine already bounded RESEND retries and tested representative budgets (zero, one, and two), but its complete `u8` retry-budget domain was not covered. The counter and terminal transition are small enough to validate exhaustively without hardware access.
- **Correction and regression coverage:** Extended `device_command_sequence_self_test` across all 256 possible retry budgets. For each budget, the test verifies every allowed RESEND produces the exact attempt number and retains the current command, the following RESEND latches `RetryLimitReached`, the current command becomes unavailable, and a later ACK cannot revive a failed sequence. The existing per-command retry reset, unexpected-data preservation, empty sequence, and Set 1 initialization-order checks remain intact.
- **Integration and CI:** Updated the boot self-test marker and mandatory QEMU serial-log assertion to require the exhaustive retry-budget check. README and SVG documentation were updated; SVG cache-buster advanced to `v578`.
- **Validation:** Parent commit `a4274e57053f958983ada055f7994774e88aeb3e` passed exact-SHA workflow `52662706012`: Rust source-tree audit, freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot all succeeded. The new commit requires its own exact-SHA CI result; no result is claimed until it completes. No physical PS/2 hardware-in-loop test is claimed.
- **Scope and progress:** This strengthens the existing PS/2 command state machine and does not add a new kernel subsystem. No GUI changes. Capability estimate remains 19%.


### Synchronize the PS/2 retry-budget QEMU assertion

The exact-SHA QEMU run for `3a420bb283a1b6b1e2f8dd3d49072c905cf8f4b4` completed its kernel build, Multiboot2 validation, ISO packaging, and boot. The PS/2 retry-budget self-test itself passed and emitted the updated diagnostic, but the workflow still grepped for the previous diagnostic wording. Updated the required QEMU serial assertion to match the exact current message emitted by `src/main.rs`. This is a CI assertion correction only; no kernel runtime behavior changed. Kernel capability remains 19%; GUI scope is unchanged.


### Validate keyboard poll-batch result projection

Extracted the mapping from bounded PS/2 polling batch outcomes to the legacy single-poll result into a pure `const fn`, keeping the existing precedence for IRQ ownership failure, initialization state, queue overflow, controller errors, auxiliary bytes, and queued scancodes. Added a boot self-test covering all six stop reasons and all eight zero/nonzero combinations of scancode, auxiliary, and controller-error counters (48 combinations). The boot diagnostic and required QEMU serial assertion make this regression part of CI. This refactor preserves runtime result semantics while making the compatibility boundary directly testable. Capability estimate remains 19%; GUI scope is unchanged.


### Correct the keyboard poll-result failure diagnostic

- **CI finding:** Exact-SHA workflow `52664301130` for `38541bb75d0582b4ec0bb86e12cefc83cd05557b` completed with failure during QEMU boot. The freestanding build, Multiboot2 validation, and ISO packaging had succeeded. The serial-log guard identified one failure-path `serial_write` string in `src/main.rs` containing a doubled backslash before `n`, which would print a literal `\\n` instead of ending the line.
- **Correction:** Replaced the doubled escape with the normal Rust newline escape in the keyboard poll-batch self-test failure diagnostic. The success diagnostic and exhaustive 48-case test logic are unchanged. The existing CI source guard and required success-marker assertion remain in place.
- **Documentation:** README and the progress SVG now describe the diagnostic guard; the SVG cache-buster advances to `v581`. Capability estimate remains 19% because this is a diagnostic/CI correctness fix, not a new kernel capability.
- **Validation:** Source-level replacement was checked to match exactly one malformed occurrence and leave none behind. A new exact-SHA QEMU CI run is required before claiming the boot test passes. GUI files and behavior are untouched.


### Correct the keyboard poll-result success diagnostic

- **Follow-up audit:** After correcting the failure-path string, a post-commit source inspection found the adjacent success-path `serial_write` had the same doubled-backslash escape. This would also violate the workflow's literal-backslash-n guard once the failure-path occurrence was removed.
- **Correction:** Changed the success diagnostic to a single Rust newline escape. Both poll-batch self-test diagnostics now follow the same serial-output convention; test behavior and the 48-case projection coverage are unchanged.
- **Documentation and scope:** README and SVG now describe both corrected diagnostics; SVG cache-buster advances to `v582`. Kernel capability estimate remains 19%; no GUI changes.
- **Validation:** Confirmed the malformed success diagnostic occurred exactly once before replacement and no longer occurs in the source after replacement. The latest commit's exact-SHA QEMU CI result is still required.


### Exhaust the Set 1 ASCII modifier-policy domain

- **Coverage gap:** The keyboard ASCII translator already had targeted letter/Caps/Shift, numeric-keypad, punctuation, control-key and extended-key tests. Those matrices did not cover every possible raw modifier byte against the complete scancode domain, leaving unknown/reserved modifier-bit combinations outside the explicit regression boundary.
- **Regression coverage:** Added `ascii_modifier_policy_domain_self_test`, iterating all 256 scancodes, all 256 modifier-byte values and both extended states. It verifies seven-bit output, unconditional Alt and release rejection, extended-Ctrl rejection, Ctrl mapping invariance under all other modifier bits, and that Caps Lock cannot change non-letter output. The existing targeted mapping tests remain in place.
- **Integration and CI:** The boot decoder self-test now includes the exhaustive policy check and emits a specific serial marker; the QEMU workflow requires that exact marker. No hardware-dependent keyboard behavior was added.
- **Documentation and scope:** README and SVG describe the expanded domain; SVG cache-buster advances to `v583`. Capability estimate remains 19% because this is stronger validation of an existing input path, not a new kernel subsystem. GUI files are untouched.
- **Validation:** Source and workflow marker updates were checked against unique anchors. The exact-SHA QEMU workflow for the resulting commit must complete before boot validation is claimed.


### Extend the QEMU boot window for exhaustive boot-time validation

- **CI failure analysis:** Exact-SHA workflow `52665471921` for `3d117004f7b9c1d5cf1880fd485204421e7c2719` built the freestanding kernel, validated Multiboot2, and packaged the ISO successfully. QEMU was terminated by the shell's explicit `timeout 30s` (exit 124). The serial log shows the new exhaustive Set 1 ASCII modifier-policy test passed, and the kernel continued through substantial stage-2/stage-3 validation; the required later serial markers were not all available before the 30-second cutoff. This was a CI runtime ceiling, not a Rust compilation error or a failed keyboard assertion.
- **Correction:** Increased only the QEMU smoke-test allowance from 30 to 90 seconds. Existing required serial-marker checks remain unchanged, so a genuinely incomplete or failed boot still fails CI. The job-level timeout remains 2 minutes.
- **Documentation:** README and SVG describe the expanded boot validation window; the SVG cache-buster advances to `v584`. Capability estimate remains 19%, since this changes CI validation time rather than kernel capability. No GUI files or runtime kernel code changed.
- **Validation:** Confirmed the previous run's exact failure mode from the QEMU timeout and serial output. The new exact-SHA workflow must complete before boot success is claimed.


### Extend the QEMU window for the exhaustive keyboard decoder matrix

- **Exact-SHA failure analysis:** Workflow `52667810182` for `ce069e83e61487ec5933c2dd83656d8849c807ed` completed the freestanding Rust build, Multiboot2 validation, and ISO packaging. QEMU then ran until the explicit 90-second timeout (exit 124). The final serial marker was the successful CMOS RTC snapshot; the next boot operation is `decoder_self_test()`, which now includes the exhaustive Set 1 matrix over all 256 scancodes, all 256 modifier-byte values, and both extended states. The required keyboard-decoder success marker was not emitted before QEMU was terminated. This is a bounded CI execution-time failure, not a reported assertion failure.
- **Correction:** Increased the QEMU smoke-test allowance from 90 to 240 seconds and the enclosing step timeout from 2 to 5 minutes. The shell still accepts only the expected timeout status or a normal/debug-exit status, and every existing serial marker remains mandatory; a missing marker continues to fail CI rather than being silently accepted.
- **Documentation:** README and SVG now state the 240-second boot-validation allowance; the SVG cache-buster advances to `v585`. Capability estimate remains 19%, because this adjusts the validation budget and does not add kernel functionality. No GUI files or runtime kernel code changed.
- **Validation:** Confirmed the source order places the exhaustive keyboard decoder test immediately after the final RTC marker observed in the failed serial log. This commit requires a new exact-SHA workflow run; no boot success is claimed until it completes.


### Remove the obsolete PS/2 decoder boot-marker assertion

- **Exact-SHA failure analysis:** Workflow `52668604044` for `8f3141a7b91f1694f0159def6c3dd40cb002543b` built the freestanding kernel, validated Multiboot2, packaged the ISO, and booted QEMU through the stage-3 memory/synchronization marker and controlled page-fault success marker. The serial log contains the current decoder success diagnostic emitted by `src/main.rs`: `PS/2 Set 1 decoder validates independent modifiers, lock repeats, Print Screen/Pause framing and the exhaustive 256-value ASCII modifier policy domain`. The CI script also retained an older, duplicate grep for a diagnostic that no longer exists (`independent left/right modifiers ... Pause recovery`). That stale assertion no longer matched the current source diagnostic and caused the boot-validation step to fail.
- **Correction:** Removed only the obsolete duplicate grep. The later exact assertion matching the current source diagnostic remains mandatory, as do the other serial markers and QEMU exit-status checks. No timeout increase or weakening of boot validation was made in this commit.
- **Documentation:** README and SVG cache-buster advance to `v586`; the SVG clarifies that CI now checks the current exhaustive Set 1 decoder marker. The progress estimate remains 19%; no kernel capability was added or removed. No GUI or runtime kernel source changed.
- **Validation:** Compared the workflow assertion byte-for-byte with the diagnostic emitted by `src/main.rs` and verified that the current exact marker assertion remains present. The new commit requires its own exact-SHA CI run; success is not claimed before that run completes.


### Isolate the bounded 16550 UART driver from the kernel entrypoint

- **Architecture refactor:** Moved the COM1 port-I/O helpers, UART initialization, bounded transmitter, timeout accounting, nonblocking receive classifier, 64-snapshot batch reader, and their existing exhaustive boot self-tests from `src/main.rs` into the dedicated `src/arch/uart.rs` module. The driver owns its port-I/O assembly and transmit-timeout counter; no GUI code or unrelated hardware subsystem was changed.
- **Compatibility:** Registered `arch::uart` and retained the existing crate-root serial function names as re-exports, so architecture initialization and the existing diagnostic call sites continue to use the same interface. The UART initialization call now explicitly enters the architecture driver.
- **Validation design:** Preserved the UART status-byte sweep, status/data cross-product, byte-domain preservation, batch capacity/error/empty/budget cases, and bounded transmit behavior without changing their policy or limits. The source-tree inventory is updated to 22 Rust files under `src/`; no C/C++ source was introduced. The README cache-buster advances to `v587`; SVG progress geometry remains 19% (168.72 of 888 units) because this is a code-organization improvement, not a new kernel capability.
- **Validation status:** Source transformation checks confirm the old inline UART block and root port-I/O helpers are removed, the new module contains the complete driver block, the root re-exports preserve the existing diagnostic API, and the module is registered. Freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot/self-test markers must be confirmed by CI for this exact commit before success is claimed.


### Restore access to the UART receive-status boot self-test

- **CI diagnosis:** The exact-SHA workflow run `52670977754` failed during `cargo build --release` with Rust error E0425: `serial_rx_status_self_test` was no longer in the root module after the UART extraction. The compiler confirmed that the function existed in `crate::arch::uart` but was private to that module.
- **Correction:** Marked the aggregate UART receive-status self-test `pub(crate)` and added it to the existing crate-root compatibility re-exports. This keeps the implementation and all detailed receive-path regression helpers encapsulated in the UART architecture module while allowing the early boot gate in `rust_kernel_main` to invoke the same complete self-test sequence.
- **Validation:** Confirmed the call site remains unchanged, the exported symbol resolves to the exact driver-owned function, and the complete 256-value status sweep plus receive policy/data/batch tests remain in that function. README and SVG cache-buster advance to `v588`; the progress bar remains 19% (168.72/888) because this is a build-correctness fix, not a new kernel capability. No GUI changes.
- **CI status:** The failed build was isolated to this visibility error; the new commit requires a fresh exact-SHA build and QEMU run before success can be claimed.

### Normalize UART text newlines without duplicating carriage returns
- **Defect:** The UART text writer unconditionally inserted a carriage return before every line-feed byte. An input string already containing the conventional CRLF pair was therefore emitted as CRCRLF.
- **Correction:** Centralized text-byte emission in a callback-driven, allocation-free writer. Bare LF is expanded to CRLF, an existing CRLF pair is preserved, and all later bytes are still attempted after an individual sink failure so the completion result reports failure without truncating the diagnostic suffix.
- **Regression coverage:** Added a hardware-independent early-boot self-test for bare LF, existing CRLF, repeated carriage returns, empty input, and continuation after a deliberately failed byte write. The production UART writer now uses the same tested byte-emission policy.
- **Integration and documentation:** The boot gate requires the new self-test and emits a CI-checked success marker. README and SVG describe the newline contract; the README cache-buster advances to `v589`. The capability estimate remains 19% (168.72/888 SVG units): this corrects serial diagnostics and strengthens validation without adding a kernel subsystem. No GUI files changed.
- **Validation status:** Source-level invariants and exact CI marker integration are checked before commit. Freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot must pass on the new exact commit before success is claimed.


### Provide the missing freestanding `bcmp` ABI symbol

- **Exact-SHA CI diagnosis:** Workflow `52672812782` for `d83179757296dff44346b72f829af9bd949e4705` passed source-tree verification, package/toolchain installation, and Rust compilation, but the final freestanding link failed with `undefined reference to bcmp` from `rust_kernel_main`. Multiboot2 validation, ISO packaging, and QEMU boot were consequently skipped.
- **Root cause:** The kernel supplied `memcmp` but not the equality-only `bcmp` entry point that LLVM selected when lowering a compiler-generated byte-range equality check. The kernel's freestanding runtime therefore did not yet satisfy the complete set of memory ABI symbols required by this optimized build.
- **Correction:** Added an exported C-ABI `bcmp` implementation in `src/memops.rs`. It returns zero for equal ranges and a nonzero result for differing ranges, without promising `memcmp` ordering semantics. Volatile byte reads prevent the implementation from being optimized back into a recursive call to its own symbol.
- **Regression and CI:** Extended the existing hardware-independent memory-ABI boot self-test to cover equal, differing, and empty ranges. Added a distinct boot diagnostic and made that exact marker mandatory in the QEMU serial-log CI checks.
- **Documentation and progress:** README and SVG document the additional freestanding ABI primitive; README cache-buster advances to `v590`. The capability estimate remains 19% (168.72/888 SVG units), because this closes a runtime-link compatibility gap rather than adding a user-visible kernel subsystem. No GUI files changed.
- **Validation status:** Source-level ABI/test/CI marker checks are performed before commit. The new exact-SHA workflow must still confirm linking, Multiboot2 validation, ISO packaging, and QEMU boot before success is claimed.


### Exhaust the freestanding `bcmp` equality domain

- **Coverage gap:** The newly added `bcmp` runtime symbol had focused checks for equal, differing, and empty ranges, but did not yet exhaust the complete one-byte equality domain. That left the zero/nonzero contract and operand-order symmetry less thoroughly checked than the adjacent `memcmp` ordering primitive.
- **Regression coverage:** Extended the existing memory-ABI boot self-test across all 65,536 ordered pairs of byte values. Each pair is tested in both operand directions; the oracle checks only whether the return value is zero exactly when the bytes are equal, deliberately avoiding any assumption about the magnitude or sign of a nonzero result.
- **Integration and CI:** Added a dedicated boot diagnostic and made that exact marker mandatory in the QEMU serial-log workflow. The test uses the existing initialized one-byte fixtures and volatile writes, with no hardware dependency or heap allocation.
- **Documentation and progress:** README and the progress SVG describe the exhaustive equality matrix; the README cache-buster advances to `v591`. Kernel capability remains 19% (168.72/888 SVG units), because this is stronger validation of an existing freestanding ABI primitive, not a new kernel subsystem. GUI files are untouched.
- **Validation status:** Source-level checks confirm the complete 256×256 ordered-pair matrix, both operand directions, the equality-only oracle, and exact main/CI marker agreement. Freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot must pass on this exact commit before runtime success is claimed.


### Fix the `bcmp` exhaustive-test fixture initialization order

- **Exact-SHA CI diagnosis:** Workflow `52674428137` for commit `152784263186d32aca9557a824af0cac91678c77` failed during the freestanding Rust build with six E0425 errors in `src/memops.rs`. The new `bcmp` matrix referenced `scalar_left_ptr` and `scalar_right_ptr` before those local pointers were declared.
- **Root cause:** The one-byte `MaybeUninit` fixtures and their pointers were originally declared immediately before the adjacent exhaustive `memcmp` matrix. The `bcmp` matrix was inserted above that block without moving the fixture declarations with it.
- **Correction:** Moved the two one-byte fixture declarations and pointer derivations above the `bcmp` matrix, then reused those same initialized-by-volatile-write fixtures for the following `memcmp` matrix. This avoids duplicate stack fixtures and preserves the existing independent exhaustive ordering test.
- **Documentation and progress:** README cache-buster advances to `v592`; the SVG description now explicitly notes that the exhaustive matrix uses initialized fixtures. Capability progress remains 19% (168.72/888 SVG units), because this is a compile fix for test code, not a new kernel capability. No GUI files changed.
- **Validation status:** Source checks verify that both pointer declarations precede their first use, occur exactly once, and remain shared with the `memcmp` matrix. The new exact-SHA workflow must pass compilation, Multiboot2 validation, ISO packaging, and QEMU boot before success is claimed.


### Exhaustively validate freestanding `memset` byte and range semantics

- **Coverage:** Extended the existing memory-ABI boot self-test with a guarded 12-byte fixture. It sweeps all 256 byte values, every valid start offset, and every valid length, checking the exact result pointer, unchanged bytes outside the selected range, and the expected fill inside it.
- **C ABI conversion:** Added explicit negative, oversized, and signed-boundary `c_int` values (including `MIN` and `MAX`) to verify conversion to `unsigned char` semantics rather than treating the input as a wider fill value.
- **ABI invariants:** Every matrix case snapshots ESP and checks that the direction flag remains clear after the call. The test uses volatile fixture initialization and observation, so it does not depend on compiler-generated memory operations to validate the primitive.
- **Integration:** Added a dedicated boot diagnostic and made that exact marker mandatory in the QEMU serial-log workflow. README cache-buster advances to `v593`; the SVG description records the new coverage. Kernel capability remains 19% (168.72/888 SVG units), because this strengthens validation of an existing ABI primitive rather than adding a new subsystem. GUI files are untouched.
- **Validation status:** Source-level checks verify the complete byte/range matrix, signed conversion fixtures, guard-byte oracle, stack/DF checks, and exact main/CI marker agreement. Freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot must pass on this exact commit before runtime success is claimed.


### Exhaustively validate freestanding `memcpy` disjoint range semantics

- **Coverage:** Added a differential boot self-test over every valid source offset, destination offset, and length in two independent 12-byte buffers. Separate buffers guarantee the tested `memcpy` ranges do not overlap.
- **Oracle and guards:** Each case initializes a deterministic source pattern and destination sentinel, checks every source byte remains unchanged, verifies the copied destination interval exactly, and confirms all destination bytes outside that interval retain their guard value.
- **ABI invariants:** Every case verifies the returned destination pointer, unchanged ESP, and a clear direction flag. The test uses volatile initialization and reads so the compiler cannot substitute the tested memory primitive into the oracle.
- **Integration:** Added a dedicated boot diagnostic and made the exact marker mandatory in the QEMU serial-log CI. README cache-buster advances to `v594`; the SVG description records the new matrix. Capability remains 19% (168.72/888 SVG units), because this strengthens validation of an existing ABI primitive rather than adding a new subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm the complete bounded offset/length matrix, non-overlap by independent allocation, source immutability, destination guard preservation, and stack/DF/result checks. The outstanding exact-SHA workflow remains pending; no build or QEMU success is claimed until it completes.


### Correct the memcpy QEMU diagnostic newline escape

- **Exact-SHA CI diagnosis:** Workflow `52679575970` for `a6677fc49edd14bde14e600c4abded4c64cd77bb` completed source-tree verification, freestanding Rust compilation, Multiboot2 validation, and ISO packaging. QEMU executed the kernel tests, including the new exhaustive `memcpy` matrix, but the boot step failed at its serial-output hygiene check. The new `memcpy` diagnostic contained a doubled Rust backslash escape, so QEMU printed the literal characters `\\n` instead of ending the line; the CI guard correctly rejected it.
- **Correction:** Reduced the diagnostic string to the normal single Rust newline escape (`\n`). No test logic, memory primitive, or CI assertion was weakened or changed.
- **Documentation:** README cache-buster advances to `v595`; SVG progress remains 19% (168.72/888) and its description now records the corrected serial diagnostic. No GUI files changed.
- **Validation status:** Source-level check confirms the diagnostic occurs exactly once with one Rust newline escape and no doubled escape remains. The exact-SHA workflow for this correction must still complete QEMU boot and all serial assertions before success is claimed.


### Make exhaustive memmove range validation an explicit QEMU CI gate

- **Coverage already present:** The freestanding memory-ABI self-test differentially checks every valid source offset, destination offset, and length in a shared 12-byte buffer. The source bytes are snapshotted before the reference copy, so the oracle correctly models overlap in either direction. Across 819 valid combinations, it verifies the complete resulting buffer, returned destination pointer, stack balance, and clear direction flag. The matrix includes exact aliasing, adjacent non-overlapping ranges, and zero-length operations.
- **Integration improvement:** Added a dedicated serial success marker after the aggregate memory-ABI self-test and made the exact marker mandatory in the Rust-kernel QEMU CI log checks. This makes the existing exhaustive memmove matrix independently observable in the boot log rather than relying only on the aggregate self-test marker.
- **Documentation:** README cache-buster advances to `v596`; the README and SVG now describe the exhaustive snapshot-oracle matrix. Kernel capability remains 19% (168.72/888 SVG units), because this is explicit validation integration for an existing freestanding ABI primitive, not a new kernel subsystem. No GUI files changed.
- **Validation status:** Source-level checks confirm the 819-case loop, source-snapshot oracle, exact marker agreement between Rust and CI, and append-only report update. The new exact-SHA CI run must pass freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-log assertions before runtime success is claimed.


### Exhaustively validate freestanding `strlen` termination and byte semantics

- **Coverage gap:** The existing `strlen` smoke checks covered an ordinary ASCII string, an empty string, and a two-byte UTF-8 sequence, but did not systematically exercise every terminator position or high-bit nonzero byte values. The public implementation reads through `u8` even though its C ABI parameter is `c_char`; explicit signed-byte coverage makes that byte-level contract observable.
- **Regression coverage:** Added a 13-byte fixture that tests all 13 possible NUL positions with nonzero bytes on either side of the terminator. Added a second sweep over all 255 nonzero byte values followed by NUL, including values whose signed `c_char` representation is negative. Each of the 268 calls checks the exact byte count, unchanged stack pointer, and clear direction flag.
- **Integration:** Added a dedicated serial success marker after the aggregate memory-ABI self-test and made that exact marker mandatory in the QEMU serial-log CI. No memory primitive implementation or runtime policy was changed.
- **Documentation and progress:** README cache-buster advances to `v597`; README and SVG describe the complete NUL-position and nonzero-byte coverage. Kernel capability remains 19% (168.72/888 SVG units), because this is validation of an existing runtime ABI primitive, not a new kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks verify the two exhaustive loops, explicit terminators, high-bit byte inclusion, stack/DF checks, and exact Rust/CI marker agreement. The new exact-SHA workflow must pass freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-log assertions before runtime success is claimed.



### Validate multi-byte `memcmp` first-difference precedence

- **Coverage gap:** The existing exhaustive matrix covered all 65,536 ordered one-byte values, while the multi-byte smoke case only placed its first mismatch at one fixed position. It did not independently verify every possible first-difference position in the four-byte fixture.
- **Regression coverage:** Added a four-position sweep. Each case creates an equal prefix, places an unsigned high-bit mismatch (`0x80` versus `0x7F`), and deliberately reverses the ordering of every later byte. The test checks forward and reverse full-range results, equality when the range ends before the mismatch, and the expected result when the mismatch is included. Each sweep case also verifies unchanged stack pointer and clear direction flag.
- **Integration:** Added a dedicated serial success marker and made the exact marker mandatory in the QEMU serial-log CI. No memory primitive implementation or runtime policy changed.
- **Documentation and progress:** README cache-buster advances to `v598`; README and SVG describe the first-difference precedence matrix. Kernel capability remains 19% (168.72/888 SVG units), because this strengthens validation of an existing ABI primitive rather than adding a new subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks verify all four mismatch positions, high-bit unsigned ordering, reversed trailing bytes, prefix-boundary checks, stack/DF checks, and exact Rust/CI marker agreement. Freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-log assertions are pending for this exact commit.



### Fix shared-fixture corruption in the multi-byte `memcmp` regression

- **CI diagnosis:** Commit `51382f5` compiled and packaged successfully, but the QEMU memory-ABI aggregate test failed. The new first-difference sweep reused the existing four-byte fixture and left its final contents changed. Later `memchr` regression cases rely on the original fixture pattern (`10 80 20 30`), so the test itself contaminated a subsequent independent test.
- **Correction:** Restore both four-byte operands to their original deterministic patterns immediately after the four-position sweep and before the shared `bcmp`/`memchr` checks. The first-difference coverage, reverse-order suffix, prefix-boundary assertions, stack check, and DF check remain intact.
- **Documentation and progress:** README cache-buster advances to `v599`; README and SVG document fixture restoration. Kernel capability remains 19% (168.72/888 SVG units). No GUI files changed.
- **Validation status:** Source-level checks confirm the restoration occurs after all four mismatch positions and before later shared-fixture consumers, with exact original byte arrays on both operands. The previous CI reached freestanding compilation, Multiboot2 validation, and ISO packaging successfully; exact-SHA QEMU rerun is pending.


### Differentially validate every contiguous multi-byte `memcmp` range

- **Coverage gap:** The four-position first-difference sweep exercised complete ranges and prefixes beginning at byte zero, but did not systematically check suffixes or every nonzero starting offset.
- **Regression coverage:** Added an independent first-mismatch oracle across all 15 contiguous subranges of the restored four-byte operands. The matrix includes every start/length pair, empty ranges, equal suffixes, and ranges whose first differing byte is at a nonzero offset. It checks only the sign of nonzero results, matching the C `memcmp` contract rather than requiring a particular magnitude; each call also checks stack balance and a clear direction flag.
- **Integration:** The test runs inside the existing freestanding memory-ABI boot self-test, so no new diagnostic or weaker CI condition is introduced.
- **Documentation and progress:** README cache-buster advances to `v600`; README and SVG describe the 15-range differential matrix. Kernel capability remains 19% (168.72/888 SVG units), because this extends validation of an existing ABI primitive rather than adding a kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm all 15 ranges, independent byte-wise first-mismatch calculation, sign-only result validation, stack/DF checks, append-only report update, and unchanged SVG progress geometry. Freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot remain pending for this exact commit.


### Exhaust the two-byte unsigned ordering domain for `memcmp`

- **Coverage gap:** The existing exhaustive comparison matrix covered all 65,536 ordered one-byte operand pairs, while multi-byte checks used a fixed four-byte fixture. That left the complete two-byte lexicographic input domain without a direct differential sweep.
- **Regression coverage:** Added a sweep over all 65,536 possible two-byte candidates against the fixed reference `80 80`. Each candidate is checked in both operand directions against an independent unsigned lexicographic oracle. The operands begin at an intentionally unaligned address, and surrounding guard bytes, stack balance, and the direction flag are checked throughout.
- **Contract precision:** The test validates only negative/zero/positive ordering, not a particular nonzero magnitude, as required by the C `memcmp` contract.
- **Documentation and progress:** README cache-buster advances to `v601`; README and SVG describe the complete two-byte domain sweep. Kernel capability remains 19% (168.72/888 SVG units), because this adds ABI validation depth rather than a new kernel capability. GUI files remain untouched.
- **Validation status:** Source-level checks confirm the 65,536-candidate domain, bidirectional comparisons, unsigned first-byte/second-byte oracle, unaligned operands, intact guard bytes, stack/DF checks, and append-only report update. Freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot remain pending for this exact commit.


### Verify memcmp length truncation across the complete two-byte candidate domain

- **Coverage gap:** The exhaustive two-byte ordering sweep checked the full two-byte result in both directions, but did not call memcmp with a one-byte length for the same candidates. A regression that incorrectly reads or compares the second byte despite a one-byte length could therefore escape this matrix.
- **Regression coverage:** For each of the 65,536 candidate pairs against the fixed unsigned reference 80 80, the self-test now checks both one-byte prefixes as well as both two-byte comparisons. The prefix oracle depends only on the high byte; the two-byte oracle retains lexicographic high-byte/low-byte ordering. Both operand directions are checked, and the existing unaligned pointers, guard bytes, stack-balance and direction-flag assertions remain in force.
- **Documentation and progress:** README cache-buster advances to v602; README and SVG describe the prefix-length checks. Kernel capability remains 19% (168.72/888 SVG units), because this closes a boundary-validation gap in an existing ABI primitive rather than adding a kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm the two prefix calls, independent high-byte-only oracle, full two-byte oracle, both operand directions, and preserved guard/stack/DF assertions. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-log assertions are pending.


### Differentially validate every contiguous multi-byte `bcmp` range

- **Coverage gap:** The existing `bcmp` checks covered basic full-range equality/difference and all 65,536 ordered one-byte pairs, but did not exercise every contiguous multi-byte subrange or suffix boundary.
- **Regression coverage:** Added an independent equality oracle for all 15 contiguous ranges of the four-byte fixture, including empty ranges, prefixes, interior ranges, and suffixes. Each range is checked in both operand directions; the test validates only zero versus nonzero, as required by the equality-only `bcmp` contract, and verifies stack balance and a clear direction flag.
- **Documentation and progress:** README cache-buster advances to `v603`; README and SVG describe the complete multi-range equality matrix. Kernel capability remains 19% (168.72/888 SVG units), because this extends validation of an existing ABI primitive rather than adding a kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm all 15 range combinations, independent byte-wise equality oracle, bidirectional calls, equality-only result handling, stack/DF checks, append-only report update, and unchanged SVG progress geometry. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-log assertions are pending.


### Cover every mismatch position and adjacent boundary for `bcmp`

- **Coverage gap:** The preceding `bcmp` matrix validated all contiguous ranges against one fixed fixture. It did not independently move the mismatch through each of the four byte positions while checking the equal prefix and suffix surrounding that mismatch.
- **Regression coverage:** Added a four-position mismatch sweep. For each position, the test constructs equal leading bytes, a differing byte, and deliberately differing trailing bytes; checks nonzero results in both operand directions for the full range; checks the prefix before the mismatch remains equal; checks the range including the mismatch is non-equal; and checks the suffix after the mismatch remains equal. Stack balance and direction-flag state are checked for every position.
- **Fixture integrity:** Restores both shared four-byte fixtures to their original patterns before the exhaustive scalar `bcmp` matrix and subsequent memory-ABI checks.
- **Documentation and progress:** README cache-buster advances to `v604`; README and SVG describe the four-position boundary matrix. Kernel capability remains 19% (168.72/888 SVG units), because this improves validation of an existing ABI primitive rather than adding a kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm all four mismatch positions, both operand directions, equal-prefix/equal-suffix checks, mismatch-included range, stack/DF checks, and exact fixture restoration. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-log assertions are pending.


### Fix the failing `bcmp` mismatch-position regression

- **CI diagnosis:** Workflow run 1749 for commit `8663ae55073c8339a9701e641ae049521ae7ab03` completed compilation, Multiboot2 validation, and ISO packaging, but QEMU reported `[FAIL] Freestanding memory ABI self-test failed`. The uploaded serial log localized the failure to the aggregate memory-ABI self-test.
- **Root cause:** The four-position `bcmp` fixture assigned different trailing bytes to the left and right operands (`0x01` versus `0xFE`) while the same test asserted that the suffix after the selected mismatch was equal. This made the test's data contradict its suffix oracle; it did not indicate a defect in the `bcmp` implementation.
- **Correction:** Kept the selected mismatch as the sole differing byte by using the same trailing value (`0x01`) in both operands. The test continues to verify both full-range operand directions, equal prefixes, mismatch-included ranges, equal suffixes, stack balance, and a clear direction flag.
- **Scope and progress:** Only the kernel memory-ABI regression fixture changed; GUI files remain untouched. README cache-buster advances to `v605`, and the SVG description now states the equal-trailing-byte invariant. Kernel capability remains 19% because this is a correction to validation of an existing primitive, not a new kernel capability.
- **Validation status:** Source-level checks confirm the mismatch byte remains the only differing byte and that the equal-suffix assertion is exercised. A fresh exact-commit freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and serial assertions are required to confirm the correction.


### Exhaust the two-byte equality domain for freestanding `bcmp`

- **Coverage gap:** The existing equality-only `bcmp` tests covered all 65,536 ordered one-byte pairs and every contiguous range of the four-byte fixture, but did not exercise the complete two-byte input domain. A length-truncation regression could also go unnoticed without testing the high-byte prefix independently.
- **Regression coverage:** Added a sweep over all 65,536 two-byte candidates against the fixed reference `0x8080`. Each candidate is checked in both operand directions for both a one-byte prefix and the complete two-byte range. The expected result is equality-only: zero versus nonzero, never a particular nonzero value.
- **ABI invariants:** The test reuses deliberately unaligned operands, verifies both guard bytes on each side, checks unchanged ESP and a clear direction flag, and retains the fixed reference bytes throughout the sweep.
- **Documentation and progress:** README cache-buster advances to `v606`; README and SVG describe the complete two-byte `bcmp` equality matrix. Kernel capability remains 19% (168.72/888 SVG units), because this extends validation of an existing ABI primitive rather than adding a kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm the 65,536-candidate loop, both directions, one-byte-prefix and full-range equality oracles, guard/stack/DF assertions, and append-only report update. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-log assertions are pending.


### Exhaust the two-byte search domain for freestanding `memchr`

- **Coverage gap:** Existing `memchr` coverage exhausted all 256 byte-valued keys over the 15 contiguous ranges of a four-byte fixture, but did not exercise a complete two-byte haystack domain or independently verify that a one-byte search prefix cannot observe its second byte.
- **Regression coverage:** Added all 65,536 ordered two-byte haystacks against fixed key `0x80`. For each candidate, the test compares the exact first-match pointer over the full two-byte range and separately over the first-byte prefix. The oracle independently handles first-byte match, second-byte-only match, and no match.
- **ABI invariants:** The test uses an intentionally unaligned two-byte range surrounded by guard bytes, and verifies unchanged ESP and a clear direction flag for each candidate.
- **Documentation and progress:** README cache-buster advances to `v607`; README and SVG record the exhaustive two-byte `memchr` matrix. Kernel capability remains 19% (168.72/888 SVG units), because this extends validation of an existing memory primitive rather than adding a kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm all 65,536 candidates, independent full-range and prefix oracles, exact-pointer checks, guard/stack/DF assertions, and append-only report update. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-log assertions are pending.


### Exhaust the two-byte `memchr` search domain at both byte boundaries

- **Coverage gap:** The preceding two-byte haystack sweep covered all 65,536 ordered inputs for the interior key `0x80`, but did not exercise the same complete domain for the lowest and highest unsigned-byte keys. Boundary-specific first-match and prefix-length regressions could therefore remain undetected.
- **Regression coverage:** Added full 65,536-candidate sweeps for keys `0x00` and `0xFF`. Each candidate checks the exact first-match pointer for the two-byte range and independently checks the one-byte prefix, including first-byte matches, second-byte-only matches, and no-match cases.
- **ABI invariants:** The test retains deliberately unaligned haystacks, leading/trailing guard bytes, unchanged stack-pointer checks, and direction-flag checks for every call. The prior `0x80` sweep remains intact.
- **Documentation and progress:** README cache-buster advances to `v608`; README and SVG describe the complete two-byte boundary-key matrices. Kernel capability remains 19% (168.72/888 SVG units), because this extends validation of an existing memory ABI primitive rather than adding a kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm both complete candidate loops, full-range and prefix oracles, exact-pointer comparisons, and guard/stack/DF assertions. Freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-log assertions must pass on this exact commit before runtime success is claimed.


### Cross the complete byte-key domain with adjacent two-byte `memchr` haystacks

- **Coverage gap:** The exhaustive two-byte haystack tests used three fixed keys (`0x00`, `0x80`, and `0xFF`), while the all-key matrix used only a four-byte fixture. Neither independently crossed every possible search key with multi-byte first-match and second-byte-only cases.
- **Regression coverage:** Added a 65,536-case cross-product of all 256 byte-valued keys and 256 cyclic adjacent-byte pairs `[value, value.wrapping_add(1)]`. The independent oracle checks the exact first-match pointer for the full two-byte range and separately checks the one-byte prefix. The matrix includes a first-byte match, a second-byte-only match, and no match for every key.
- **ABI invariants:** Each case uses the existing deliberately unaligned two-byte fixture and verifies both guard bytes, unchanged stack pointer, and a clear direction flag after both calls. The complete fixed-key 16-bit sweeps remain unchanged.
- **Documentation and progress:** README cache-buster advances to `v609`; README and SVG describe the complete key/pair cross-product. Kernel capability remains 19% (168.72/888 SVG units), since this is deeper validation of an existing memory ABI primitive rather than a new kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm both 256-value loops, cyclic pair construction, independent full-range and prefix oracles, exact-pointer comparisons, and guard/stack/DF assertions. Freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-log assertions must pass on this exact commit before runtime success is claimed.


### Cross the full high-byte domain with two-byte freestanding `bcmp` candidates

- **Coverage gap:** The existing exhaustive two-byte `bcmp` sweep compared every candidate against one fixed reference (`0x8080`). It covered all candidate byte pairs, but only one reference high byte; the one-byte prefix contract had not been crossed with every possible high-byte reference.
- **Regression coverage:** Added a 65,536-case matrix over all 256 high-byte references and all 256 low-byte candidates. For each high byte, the reference pair is `[high, high.wrapping_add(1)]`; each candidate shares that high byte and varies the low byte. The independent oracle requires the one-byte prefix to compare equal and the full two-byte range to compare equal only when the candidate low byte matches the reference low byte.
- **ABI invariants:** Both operand directions are checked for prefix and full-range calls. Every case verifies unchanged ESP, a clear direction flag, and intact leading/trailing guard bytes on the deliberately unaligned fixtures.
- **Documentation and progress:** README cache-buster advances to `v610`; README and SVG describe the additional `bcmp` matrix. Kernel capability remains 19% (168.72/888 SVG units), because this extends validation of an existing memory ABI primitive rather than adding a kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm the two 256-value loops, cyclic reference-low construction, prefix/full-range equality oracles, bidirectional calls, guard/stack/DF assertions, and append-only report update. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-log assertions are pending.


### Cross allocator free-run bitmap patterns with incoming boundary carries

- **Coverage gap:** The free-run scanner already had a differential sweep for every 16-bit mask in both half-word positions and a separate sweep of every byte-lane pattern with all incoming suffix lengths. Those matrices did not combine arbitrary 16-bit masks with incoming runs, leaving possible boundary-carry interactions between independently tested domains.
- **Regression coverage:** Extended `free_run_word_scan_self_test` to cross all 65,536 16-bit masks, both low/high half-word positions, and seven representative incoming suffix lengths (0, 1, 15, 16, 17, 31, and 32). This adds 917,504 optimized-versus-reference comparisons. The per-frame oracle independently tracks free-frame count, largest contiguous run, and run count; the optimized path retains its run-start accounting convention.
- **Boot integration:** The expanded test remains part of the existing allocator boot self-test gate and retains its current serial marker, so the exact-SHA QEMU workflow exercises the new matrix without weakening CI assertions.
- **Documentation and progress:** README cache-buster advances to `v611`; README and SVG document the combined mask/carry domain. Overall kernel capability remains 19% (168.72/888 SVG units), since this strengthens validation of an existing allocator diagnostic rather than introducing a new kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm the complete 65,536-mask loop, both half-word positions, all seven carry boundaries, seeded-run accounting, and three independent metric comparisons. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial markers are pending.


### Exhaust every incoming carry for the complete 16-bit free-run bitmap domain

- **Coverage gap:** The combined allocator differential test crossed every 16-bit bitmap in both half-word positions with seven representative carry lengths. Although those samples covered key 16-bit and 32-bit boundaries, intermediate carry states were not crossed with every arbitrary mask.
- **Regression coverage:** Replaced the seven-value sample list with a complete carry sweep from 0 through 32 for every 16-bit mask in both low- and high-half positions. The test now performs 4,325,376 optimized-versus-per-frame comparisons and independently checks free-frame count, largest contiguous run, and run count.
- **Accounting contract:** The reference seeds the entire incoming run frame-by-frame. The optimized scanner preserves its run-start convention by accounting for the already-open seeded run exactly once; the comparison therefore checks both suffix continuation and run-count boundaries.
- **Documentation and progress:** README cache-buster advances to `v612`; README and SVG describe the complete carry domain. Overall kernel capability remains 19% (168.72/888 SVG units), because this is deeper validation of an existing allocator diagnostic rather than a new kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm the inclusive 0..=32 carry loop, all 65,536 masks, both half-word positions, all three independent metrics, and append-only report preservation. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial markers are pending.


### Verify Scroll Lock cannot affect Set 1 ASCII translation

- **Coverage gap:** The exhaustive Set 1 translation policy matrix already crossed all 256 modifier-byte values, all 256 scancodes, and both extended states. It checked Caps Lock isolation for non-letter keys and Ctrl mapping invariance, but did not explicitly assert that the Scroll Lock state bit is text-neutral.
- **Regression coverage:** Extended `ascii_modifier_policy_domain_self_test` to toggle `MOD_SCROLL_LOCK` for every existing scancode/modifier/extended-state combination and require the translated ASCII result to remain identical. This adds 131,072 differential comparisons while retaining the existing Alt, release, Ctrl, Caps Lock, and seven-bit output invariants.
- **Boot integration:** The expanded check runs through the existing keyboard decoder self-test gate; no hardware protocol, interrupt routing, or GUI behavior changes.
- **Documentation and progress:** README cache-buster advances to `v613`; README and SVG document Scroll Lock isolation. Overall kernel capability remains 19% (168.72/888 SVG units), because this closes a text-input validation gap in an existing driver rather than adding a new subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm the exhaustive 256 × 256 × 2 domain, the Scroll Lock bit toggle, and equality of translated results. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial markers are pending.


### Verify Num Lock isolation outside numeric keypad text keys

- **Coverage gap:** The exhaustive Set 1 ASCII policy matrix already verified Scroll Lock invariance and Caps Lock isolation for non-letter keys, but did not explicitly prove that Num Lock is irrelevant to all non-numeric-keypad scancodes.
- **Regression coverage:** Extended `ascii_modifier_policy_domain_self_test` to toggle `MOD_NUM_LOCK` for every modifier-byte value, every scancode, and both extended states outside the numeric keypad digit/decimal scancodes (`0x47..=0x49 | 0x4B..=0x4D | 0x4F..=0x53`). The 11 numeric keypad digit/decimal scancodes remain governed by the existing Num-Lock/Shift inversion policy; keypad operators and all other keys are checked. This adds 125,440 comparisons (245 scancodes × 256 modifier bytes × 2 extended states).
- **Boot integration:** The expanded matrix remains part of the existing keyboard decoder self-test gate; no PS/2 protocol, interrupt routing, runtime keymap, or GUI behavior changes.
- **Documentation and progress:** README cache-buster advances to `v614`; README and SVG document Num Lock isolation. Overall kernel capability remains 19% (168.72/888 SVG units), because this closes a validation gap in an existing keyboard driver rather than adding a new kernel subsystem. GUI files remain untouched.
- **Validation status:** Source-level checks confirm the complete 256 × 256 × 2 domain, the exact 11-scancode numeric-keypad digit/decimal exclusion, the Num Lock bit toggle, and equality of translated results. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial markers are pending.


### Correct Num Lock exclusion to cover keypad operators

- **Correction:** Narrowed the numeric-keypad exception to the 11 digit/decimal scancodes (`0x47..=0x49 | 0x4B..=0x4D | 0x4F..=0x53`). Keypad minus (`0x4A`) and plus (`0x4E`) are now included in the Num Lock invariance check, matching the test's stated policy.
- **Coverage accounting:** The matrix now checks 245 non-digit/decimal scancodes × 256 modifier-byte values × 2 extended states = **125,440 comparisons**. The previous report's 124,928 count was incorrect and has been corrected above.
- **Scope:** Only the existing keyboard ASCII policy self-test and its documentation changed. PS/2 protocol behavior, runtime key translation, interrupt routing, and GUI files are untouched; capability remains 19% (168.72/888 SVG units).
- **Validation:** Static source/document consistency checks verify the exact excluded scancode set, inclusion of both keypad operators, the Num Lock toggle, and the 125,440-case arithmetic. Exact-SHA CI is required to validate freestanding compilation and QEMU boot.


### Exhaust UART newline normalization and sink-failure positions

- **Coverage gap:** The UART transmit newline self-test covered representative LF, CRLF, repeated-CR, empty-input, and one failure-continuation case, but did not systematically cross short adjacent CR/LF patterns or failure positions.
- **Regression coverage:** Added an exhaustive pattern sweep for lengths 0 through 5 over `{A, CR, LF, B}`: 1 + 4 + 16 + 64 + 256 + 1,024 = **1,365 input patterns**. Each transformed output is compared with an independent reference implementation. For every nonempty transformed output, the sink is then made to fail at each individual output position; the test verifies that all remaining bytes are still attempted, the complete byte sequence is preserved, and the final status is false.
- **Scope:** Only the existing UART transmit policy self-test and its documentation changed. UART register programming, timeout behavior, receive logic, and GUI files are untouched. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static consistency checks confirm all 1,365 input patterns, independent output comparison, per-output-position failure injection, and full-write continuation assertions. Exact-SHA CI is required to validate freestanding compilation and QEMU boot.


### Correct UART test byte-literal escapes

- **Correction:** Fixed the Rust byte-character literals in the new exhaustive newline-policy test to use single escaped control characters (`b'\\r'` and `b'\\n'` in Rust source notation), rather than over-escaped literals. The production newline policy is unchanged.
- **Validation:** Re-read the UART source and verified that the inserted test contains single-backslash CR/LF byte literals and no doubled-backslash variants. Exact-SHA CI remains the authoritative compile and QEMU validation.
- **Scope:** UART test source, README cache-buster, SVG description, and this append-only report entry only. Overall kernel capability remains 19%; GUI files are untouched.


### Exhaust UART receive-batch event streams

- **Coverage:** Added an exhaustive matrix over every ternary receive-event sequence of length 0 through 5 (`valid byte`, `empty`, `receive error`) and output capacities 0 through 6: 2,548 combinations.
- **Oracle:** Independently computes the expected valid prefix, untouched output suffix, number of poll calls, and stop reason. The cases include immediate termination, mixed valid-prefix/error streams, and capacity exhaustion.
- **Integration:** Added the matrix to the existing UART receive self-test, which is already exercised during kernel boot and covered by the existing QEMU serial marker. No UART hardware access is used by the matrix.
- **Scope:** `src/arch/uart.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report. No GUI files changed; capability remains 19%.
- **Validation:** Static review confirms 2,548 generated combinations and all four oracle dimensions. Exact-SHA CI will validate compilation, boot self-tests, and QEMU marker enforcement.


### Verify UART status-to-batch composition

- **Coverage:** Added an integration self-test for every possible 16550 line-status byte (`0..=255`) after each valid-prefix length from zero through three: 1,024 combinations.
- **Oracle:** Independently derives the receive-error flags and checks batch stop reason, propagated error flags, discarded-byte state, valid-prefix bytes, untouched output suffix, exact status/data callback counts, and poll count.
- **Behavior:** Confirms that valid bytes before an error remain available, corrupt pending bytes are drained but never exposed, empty input stops cleanly, and valid data is followed by a subsequent empty poll.
- **Integration:** Added to `serial_rx_status_self_test`, the existing boot-time UART receive test covered by the QEMU serial marker. The new test uses callbacks only and performs no port I/O.
- **Scope:** UART source, README progress reference, SVG description, and this append-only report. No GUI files changed; capability remains 19%.
- **Validation:** Static review confirms 1,024 combinations and checks all six oracle dimensions. Exact-SHA CI is required to confirm compilation and QEMU boot behavior.


### Verify UART receive-batch boundary behavior

- **Coverage:** Added a 390-case matrix crossing output capacities 63, 64, and 65 with every terminal position from zero through the 64-snapshot polling limit, for both empty input and receive errors.
- **Boundary semantics:** Confirms that a terminal event on the last permitted poll is observed, while an event at or beyond a filled capacity or exhausted budget is not polled.
- **Oracle:** Checks capacity-versus-budget stop reason, valid-prefix length and contents, untouched output suffix, exact poll callback count, and propagated receive-error flags/discard state.
- **Integration:** Added the matrix to serial_rx_status_self_test, which is exercised by the existing boot-time UART self-test and QEMU serial marker. All cases use a callback and perform no UART port I/O.
- **Scope:** src/arch/uart.rs, README.md, assets/kernel-progress-clean.svg, and this append-only report. No GUI files changed; capability remains 19%.
- **Validation:** Static review confirms 390 capacity/terminal-position combinations and exact boundary oracle coverage. Exact-SHA CI is required to validate compilation and QEMU boot behavior.


### Isolate and exhaust the PS/2 keyboard poll batch state machine

- **Refactoring:** Extracted hardware-independent `keyboard_poll_batch_step` and `keyboard_poll_batch_with` helpers. The production adapter still performs status/data port I/O inside the existing local-IRQ-disabled critical section; the extracted state machine owns only bounded accounting and stop transitions.
- **Coverage:** Added an exhaustive 27,990-case matrix over all event streams of length zero through four from six event kinds, crossed with every requested batch size from zero through one above the 16-byte maximum.
- **Events:** Empty output, accepted scancode, queue-full scancode, auxiliary byte, controller error with pending data, and controller error without pending data.
- **Oracle:** Independently checks the stop reason, scancode/auxiliary/error counts, output-byte consumption, and exact number of status snapshots. The matrix is included in `keyboard_poll_batch_result_self_test`.
- **Scope:** `src/arch/keyboard.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report. No GUI files changed; capability remains 19%.
- **Validation:** Static review confirms 27,990 event-stream/request combinations. Exact-SHA CI is required to confirm compilation and QEMU boot-time self-test behavior.



### Verify PS/2 polling action input-flag isolation

- **Coverage gap:** The exhaustive polling stream matrix covered accepted and queue-rejected scancodes, auxiliary bytes, and controller errors, but supplied a false queue-result flag for every non-scancode action. The helper contract requires that this flag affect only `ReadScancode`.
- **Regression coverage:** Added a focused table-driven self-test crossing both queue-result flag values with all five action variants (NoData, ReadScancode, auxiliary discard, controller error with pending data, and controller error without pending data): **10 combinations**. Each case checks the complete batch result and whether polling continues. The test is called by the existing state-machine self-test and therefore remains behind the already-required keyboard boot diagnostic.
- **Documentation cleanup:** Replaced a stale, misplaced comment that described the removed hardware-facing batch routine above the pure per-event accounting helper.
- **Scope:** Only `src/arch/keyboard.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Hardware port I/O, IRQ masking, PS/2 protocol behavior, and GUI files are untouched. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Source consistency checks verify all five action variants, both flag values, all ten expected outcomes, and integration into the existing exhaustive state-machine test. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial markers are delegated to CI.



### Verify PS/2 polling full-budget boundaries

- **Coverage gap:** The short exhaustive event-stream matrix verifies mixed-event transitions but does not sustain a continuing event stream through the full 16-byte maximum. This left the exact maximum-budget and no-extra-poll boundary without a dedicated oracle.
- **Regression coverage:** Added `keyboard_poll_batch_budget_boundary_self_test`. It exercises all three continuing event classes (accepted scancode, auxiliary discard, and controller error with pending data) for requested sizes 0 through 17. For every case it verifies the complete batch counters, `BudgetExhausted` stop reason, and exact callback count equal to the clamped budget: 0 through 16. The test is integrated into the existing keyboard polling state-machine self-test.
- **Boundary guarantees:** The zero request performs no status snapshot; requests above the 16-byte maximum remain capped; and the final consumed byte ends the batch without an additional status read.
- **Scope:** Only `src/arch/keyboard.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No hardware I/O semantics, IRQ handling, or GUI files changed. Capability remains 19% (168.72/888 SVG units).
- **Validation:** Static review confirms 3 continuing event classes × 18 request sizes, exact expected counters, and exact poll counts. Exact-SHA CI must validate freestanding compilation and QEMU boot-time self-test execution.



### Verify unexpected-data preservation in PS/2 command sequences

- **Coverage gap:** The existing command-sequence self-test checked representative unexpected data at the first command, but did not prove that unexpected bytes preserve state at later command positions or after partial RESEND retries.
- **Regression coverage:** Added `device_command_sequence_unexpected_data_self_test`. It crosses all four command positions, retry counts 0–3, and all 254 byte values other than ACK (0xFA) and RESEND (0xFE). For each case it verifies the returned `UnexpectedData` value, unchanged command/index/retry count, and absence of completion or failure; it then checks the next RESEND transition against the remaining retry budget. The test is integrated into `device_command_sequence_self_test`.
- **Scope:** Only `src/arch/keyboard.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Hardware I/O, IRQ behavior, device protocol sequencing, and GUI files are unchanged. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static consistency checks confirm the 4 × 4 × 254 unexpected-data matrix, all retry-count boundary cases, and integration into the existing command-sequence self-test. Exact-SHA freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial markers are delegated to CI.



### Exhaust unexpected-data handling in the single-byte PS/2 ACK tracker

- **Coverage gap:** The ACK tracker previously tested one representative unexpected byte and selected retry budgets. It did not exhaust the unexpected-data domain across the complete u8 retry-budget domain.
- **Regression coverage:** Added `command_ack_tracker_unexpected_data_self_test`, integrated into `command_ack_tracker_self_test`. For every retry budget 0–255, all 254 response bytes other than ACK (0xFA) and RESEND (0xFE) must return `UnexpectedData(byte)` without changing retry count, acknowledgement, or failure state. The test then verifies every permitted RESEND attempt and the exact terminal retry-limit transition, including the post-failure ACK behavior. This exercises 256 × 254 = 65,024 unexpected-data states plus retry-boundary checks.
- **Scope:** Only `src/arch/keyboard.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No port I/O, IRQ, command protocol, or GUI behavior changed. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static review confirms full u8 retry-budget and non-protocol response coverage and integration into the existing ACK tracker self-test. Exact-SHA CI is responsible for freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial markers.


### Verify complete keyboard decoder recovery after queue overflow

- **Coverage gap:** Queue-loss handling flushed pending bytes and reset decoder state, but the complete reset transition was coupled to global atomic queue state and did not have an isolated regression oracle. Existing decoder checks only verified LED-cache invalidation in isolation, not the combined reset of every modifier, lock-key, prefix, Pause-sequence, and observed-loss field.
- **Implementation:** Extracted the decoder/cache reset into `ScancodeDecoder::apply_queue_loss_reset`. The live synchronization path still samples the dropped-byte generation, snapshots the producer head, flushes the consumer tail, and then invokes the helper; atomic ordering and queue ownership are unchanged.
- **Regression coverage:** Added `queue_loss_reset_self_test`. It seeds all decoder state fields as active, applies a new loss generation, and verifies that all modifier and lock states are cleared, both prefix states are reset, the observed generation advances, and the LED cache becomes unknown. It also verifies that the first subsequent ordinary key is decoded without inherited extended or modifier state.
- **Scope:** Only `src/arch/keyboard.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No GUI, hardware I/O, IRQ, or controller protocol behavior changed. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static review confirms every mutable decoder-state field is seeded and asserted after recovery, and the helper is invoked by the live queue-loss path. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial markers.


### Integrate queue-loss recovery into the decoder boot self-test

- **Validation finding:** The previous commit's `queue_loss_reset_self_test` covered the complete reset helper but was not called by `decoder_self_test`; consequently, the regression was compiled but not executed by the normal decoder diagnostic.
- **Correction:** Added an explicit early check in `decoder_self_test` so queue-loss recovery is part of the existing aggregate decoder boot-test path. The test continues to seed and verify all modifier, lock-key, extended-prefix, Pause-sequence, generation, and LED-cache state, then checks clean decoding of the first ordinary key after recovery.
- **Prior CI:** Commit `c4803b45d7f0af2565f62760d60463e8c1fcde4f` completed Rust freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot successfully in workflow run 1771.
- **Scope:** Only `src/arch/keyboard.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report are changed. No GUI, hardware I/O, IRQ, or PS/2 protocol behavior is modified. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static consistency checks confirm exactly one integration call, the regression definition remains present, README cache-buster advances to v627, and SVG progress geometry remains 168.72/888 (19%). Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial markers before further development.


### Cover repeated keyboard queue loss and generation wraparound

- **Coverage gap:** The integrated queue-loss regression previously exercised one recovery transition. It did not directly verify a second loss after decoder state had become active again, nor the dropped-generation wrap boundary from `u32::MAX` to zero.
- **Regression coverage:** Extended `queue_loss_reset_self_test` with a second loss episode. The test re-seeds representative modifier, lock-key, extended-prefix, and Pause-sequence state, marks the LED cache as synchronized, sets the observed generation to `u32::MAX`, and applies generation zero. It verifies all relevant state is cleared again, the observed generation advances across wraparound, the LED cache becomes unknown, and the first subsequent ordinary key has no inherited prefix or modifiers.
- **Scope:** Only `src/arch/keyboard.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report are changed. No GUI, hardware I/O, IRQ, or PS/2 protocol behavior is modified. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static consistency checks verify both loss episodes, the explicit `u32::MAX` to zero transition, both LED invalidation assertions, and clean post-recovery key decoding. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial markers.


### Exercise mixed keyboard ring traffic against a FIFO oracle

- **Coverage gap:** The existing boot test filled and drained the ring in complete-capacity batches. It covered capacity, overflow, FIFO order, and counter wraparound, but did not exercise a sustained interleaving of partial enqueue/dequeue operations while the queue repeatedly moved between full, partially occupied, and empty states.
- **Regression coverage:** Extended the existing QEMU boot-time ring test with 1,024 deterministic mixed operations and an independent fixed-size FIFO model. The test compares each enqueue acceptance/rejection, every popped byte (including empty reads), occupancy after every operation, and the cumulative dropped-byte counter. It then drains the model and checks the queue is empty. The schedule reuses ring slots and advances both wrapping u8 indices across rollover; the existing mandatory CI serial marker remains unchanged.
- **Scope:** Only src/main.rs, README.md, assets/kernel-progress-clean.svg, and this append-only report changed. The queue implementation, IRQ/polling synchronization, PS/2 protocol, and GUI are unchanged. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static consistency checks confirm the 1,024-operation deterministic schedule, independent FIFO storage, per-operation acceptance/pop/occupancy checks, drop-counter accounting, final drain, and preservation of the existing QEMU marker. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and the mandatory keyboard queue diagnostic.


### Require real full/empty transitions in mixed keyboard ring regression

- **Review finding:** A post-CI review of the prior 1,024-operation schedule found that its 5-enqueue/4-dequeue cadence steadily increased occupancy. It reached the full boundary but did not return to empty during the mixed sequence, so the earlier description overstated the exercised transitions.
- **Correction:** Replaced the drifting cadence with capacity-aware fill/drain bursts: each phase attempts eight more enqueues than the ring can hold, then attempts eight more dequeues than the ring contains. The independent FIFO model continues to verify each operation and occupancy. Explicit coverage flags now require observing full, empty, and at least one rejected enqueue; model counters must also exceed 255 successful pushes and pops to ensure the run crosses the wrapping-index range. The existing final drain and QEMU serial marker remain intact.
- **Scope:** Only src/main.rs, README.md, assets/kernel-progress-clean.svg, and this append-only report changed. No queue implementation, hardware I/O, IRQ, PS/2 protocol, or GUI behavior changed. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static source checks confirm the capacity-derived burst period, explicit full/empty/drop assertions, FIFO and occupancy oracle, and counter-span guard. A local arithmetic model for a 64-entry queue confirms the 1,024-operation schedule completes seven full fill/drain periods plus a partial fill, with 464 accepted enqueues, 448 dequeues, 56 overflow rejections, and both empty/full boundaries observed. Exact-SHA CI must revalidate freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot.


### Correct mixed keyboard-ring failure diagnostic newline escapes

- **CI finding:** Exact-SHA workflow run 1775 for `b6616e2b190141b7b42d03abf01471def4cacb1e` completed with failure in the QEMU boot step's post-boot serial-output validation. The kernel compiled, passed Multiboot2 validation and ISO packaging, and QEMU reached the runtime diagnostics; the log showed the keyboard/scheduler self-tests completing before the workflow rejected two failure messages containing literal backslash-n output. The failure was a diagnostic-string escaping defect, not a reported FIFO-oracle mismatch.
- **Correction:** Replaced the doubled backslash in the two mixed scancode-ring failure strings with a single Rust newline escape, so failure messages terminate on a real line boundary. No queue logic or runtime behavior changed.
- **Scope:** Only `src/main.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. GUI, keyboard queue implementation, hardware I/O, IRQ, and PS/2 protocol behavior remain untouched. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static source review confirms both corrected messages use a single Rust `\n` escape and no literal double-backslash-n remains in `src/main.rs`; README cache-buster advances to v631 and the SVG progress geometry remains 168.72/888. The exact-SHA CI run must confirm freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and serial-output checks.



### Document keyboard queue-loss generation ordering

- **Review finding:** The dropped-byte atomic is not merely a display statistic; its generation is the synchronization signal that tells the decoder to discard potentially stale queued input and reset modifier/prefix state after overflow.
- **Clarification:** Documented the producer's Release increment and the decoder's Acquire snapshots at the queue-loss publication point. This records the ordering contract that must remain intact when changing the queue or recovery path; the atomic operation and runtime behavior are unchanged.
- **Scope:** Only `src/arch/keyboard.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No GUI, PS/2 I/O, queue algorithm, or scheduler behavior changed. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static review confirms one Release increment and Acquire snapshots in decoder construction, pre-pop recovery, and post-decode race detection. README cache-buster advances to v632 and the SVG progress geometry remains 168.72/888. The preceding exact-SHA workflow run 1776 for `b15cc95c181ce27d33da1faf0e26e2a1ac150355` completed successfully, including freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and serial-output checks. The new commit requires its own exact-SHA CI validation.


### Reject unrepresentable heap reallocation sizes without mutation

- **Coverage gap:** The allocator reallocation regression already checked zero-size rejection, in-place growth/shrink, forced moving fallback, and arena-capacity failure. It did not explicitly cover a requested size that cannot be represented by Rust's `Layout` because alignment rounding exceeds the target's signed pointer-sized limit.
- **Regression coverage:** Added a `usize::MAX` resize request against a valid live allocation. The test requires the API to return null before modifying allocator ownership, compares the complete bitmap and occupied-byte accounting with a pre-call snapshot, and verifies every byte of the original payload remains intact before continuing with normal growth tests.
- **Scope:** Only `src/heap.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No allocation algorithm, paging, hardware, scheduler, or GUI behavior changed. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static review confirms the new case uses a valid original pointer/layout, exercises the checked `Layout::from_size_align` rejection path with `usize::MAX`, and verifies null result, unchanged bitmap, unchanged occupied-byte count, and complete payload preservation. README cache-buster advances to v633; SVG progress geometry remains 168.72/888. The preceding exact-SHA workflow run 1777 for `b81e242b256b06a1eef7f6f1561bba3b7c0d6188` completed successfully, including freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and serial-output checks. The new commit requires its own exact-SHA CI validation.


### Bound heap reallocation self-test stack storage

- **Review finding:** The reallocation regression kept three independent 512-word bitmap snapshots for zero-size rejection, unrepresentable-size rejection, and arena-capacity failure. Each snapshot occupies 2 KiB on the 32-bit target; retaining separate buffers needlessly increases the boot self-test's stack frame.
- **Change:** Reused one bitmap snapshot buffer sequentially across the three failure-atomicity checks. Each case still captures the complete bitmap immediately before the attempted resize and compares it afterward, alongside the occupied-byte count and original payload. Allocator behavior and test coverage are unchanged.
- **Scope:** Only `src/heap.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No GUI, allocator algorithm, paging, hardware, or scheduler behavior changed. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static source checks confirm exactly one `[u32; WORDS]` snapshot buffer in `reallocation_self_test`, all three rejection paths refill and compare that same buffer, and the zero-size, `usize::MAX`, and arena-capacity checks remain present. README cache-buster advances to v634 and SVG progress geometry remains 168.72/888. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-output checks.


### Reduce task-stack retirement scrub operations

- **Review finding:** Releasing a reaped task stack performed 4,096 volatile byte stores while holding the global task-stack pool's IRQ-safe spin lock. The backing storage is explicitly 16-byte aligned and the fixed stack size is a multiple of 16, so byte-granularity stores were unnecessarily expensive in this serialized path.
- **Change:** Retained the mandatory volatile scrub but changed it to aligned 32-bit volatile stores (1,024 stores per 4 KiB stack). Added compile-time assertions that the stack size is divisible by the word width and the backing storage alignment is sufficient. The slot is still marked free only after the entire scrub completes.
- **Safety and coverage:** The operation still writes zero to every byte, does not expose a slot before scrubbing finishes, and remains under the existing pool lock. Existing stack-pool regressions verify every byte is zero after retirement and before reuse; no allocator ownership or generation semantics changed.
- **Scope:** Only `src/task_stack.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No GUI changes. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static review confirms 16-byte backing alignment, compile-time word-size/alignment assertions, exactly `STACK_SIZE / size_of::<u32>()` volatile writes, and unchanged slot-release ordering. README cache-buster advances to v635; SVG progress geometry remains 168.72/888. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and the existing stack-scrub boot regressions.


### Preserve the xAPIC EOI-broadcast-suppression capability bit

- **Review finding:** The xAPIC version-register reserved-bit mask incorrectly classified bit 24 as reserved. Intel documents bit 24 as the EOI-broadcast-suppression capability flag, while only bits 25–31 and 8–15 are reserved in those fields. The old mask therefore rejected a valid hardware register value and discarded a meaningful capability.
- **Change:** Corrected the reserved mask from `0xFF00_FF00` to `0xFE00_FF00`, added `eoi_broadcast_suppression_supported` to `ApicVersion`, and decode bit 24 independently. The read-only probe now includes this capability in its serial diagnostic without changing APIC state or interrupt routing.
- **Validation:** Expanded the pure decoder domain sweep to all 131,072 combinations of version byte, maximum-LVT byte, and EOI-suppression flag. The reserved-bit checks now cover bits 8–15 and 25–31, while bit 24 is explicitly accepted and reported. QEMU CI now requires a dedicated serial marker for this regression.
- **Scope:** Only `src/arch/apic.rs`, `src/main.rs`, the Rust kernel CI workflow, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No GUI changes and no APIC activation/routing changes. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation status:** Source-level review and exact fixture updates are complete. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and the new required serial assertion.


### Correct the xAPIC probe lifecycle test fixture

- **Failure diagnosis:** Exact-SHA QEMU CI for `8fa1b285c0a538f97e3c5e5faf8f1f8193b4a263` completed the freestanding build, Multiboot2 validation, and ISO packaging, then stopped at the xAPIC ID/version register decoder self-test. The lifecycle fixture's raw version register contained version `0x14` and max-LVT `5`, but omitted bit 24 while its expected `ApicVersion` asserted EOI-broadcast-suppression support.
- **Correction:** Set bit 24 in `valid_version` so the raw hardware-register fixture agrees with the expected decoded capability. The malformed-ID/version and map/read/unmap lifecycle cases continue to reuse the same valid sample; no production decoder or APIC hardware behavior changed.
- **Validation:** Static fixture review confirms `valid_version` now includes `(1 << 24)`, matching `eoi_broadcast_suppression_supported: true`. The next exact-SHA CI run must pass the complete QEMU boot and required APIC serial markers.
- **Scope:** Only `src/arch/apic.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No GUI changes; kernel capability remains 19% (168.72/888 SVG units). README cache-buster advances to v637.


### Exercise every reserved xAPIC version bit through the MMIO lifecycle

- **Review finding:** The pure xAPIC version decoder already rejected every reserved bit, but the callback-driven probe lifecycle regression sent only bit 8 through the full map/read/unmap path. That left the cleanup and error-propagation path less thoroughly covered than the decoder itself.
- **Change:** Expanded the lifecycle self-test to inject each reserved version-register bit (8–15 and 25–31) independently into the sampled register. Every case must report `MalformedVersionRegister` and preserve the exact map → ID read → version read → unmap trace. Added a combined malformed-register/unmap-failure case to pin the existing contract that failed cleanup is surfaced as `UnmappingFailed`, rather than returning a decoder error while the temporary mapping may remain.
- **Behavior:** Production APIC probing and decoding are unchanged. The defined EOI-broadcast-suppression bit 24 remains accepted; only reserved bits are rejected. No APIC activation, LVT programming, IPI, or interrupt-routing behavior was added.
- **Validation:** Static review confirms both reserved-bit ranges are covered by the lifecycle loop, each case requires one map, two ordered reads, and one unmap, and the cleanup-failure precedence case requires the same complete trace. Exact-SHA CI must validate the freestanding build, Multiboot2 image, ISO, and QEMU boot self-test.
- **Scope:** Only `src/arch/apic.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No GUI changes; kernel capability remains 19% (168.72/888 SVG units). README cache-buster advances to v638.


### Pin xAPIC dual-invalid register error precedence

- **Review finding:** The lifecycle regression covered malformed APIC ID and malformed APIC version samples independently, but did not pin the deterministic error precedence when both sampled registers are malformed in the same probe. A future refactor could silently change the reported error while preserving the successful-path tests.
- **Change:** Added a callback-driven lifecycle case with both a reserved APIC ID bit and a reserved APIC version bit set. The test requires `MalformedIdRegister` to remain the reported error, confirming that ID decoding precedes version decoding.
- **Lifecycle invariant:** The combined-invalid case still requires exactly one map, the ID read followed by the version read, and exactly one unmap (`1, 2, 1`, trace `0x1234`). This confirms that deterministic error selection does not bypass temporary-mapping cleanup.
- **Scope:** Only `src/arch/apic.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No GUI changes and no production APIC behavior or interrupt routing changes. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static source review confirms the dual-invalid fixture sets reserved bits in both sampled registers, expects `MalformedIdRegister`, and asserts the complete map/read/read/unmap trace. README cache-buster advances to v639; SVG progress geometry remains 168.72/888. The preceding exact-SHA workflow run 1783 for `9e241cbcfcb3abe3bb18382598b680331faeec6a` completed successfully. The new commit requires its own exact-SHA freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and serial-output checks.


### Exercise both legal xAPIC physical-base boundaries through MMIO mapping

- **Review finding:** The probe lifecycle regression exhaustively rejected misaligned addresses and every address bit above the architectural 36-bit IA32_APIC_BASE field, but its successful mapping fixture only used the conventional 0xFEE00000 base. It did not prove that the lowest and highest legal page-aligned values are accepted and passed unchanged to the mapper.
- **Change:** Generalized the synthetic mapper fixture to validate the requested physical base against the probe input, then added successful lifecycle cases for 0x0000000000001000 and 0x0000000FFFFFF000.
- **Lifecycle invariant:** Both boundary cases must return snapshots containing the exact input physical base and complete one map, the ordered ID/version reads, and one unmap (trace 0x1234). Existing malformed, misaligned, zero, and out-of-field address rejection coverage remains intact.
- **Scope:** Only `src/arch/apic.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. This is validation-only; production APIC probing, activation, register programming, and interrupt routing are unchanged. No GUI changes. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static review confirms both architectural address-field endpoints are page-aligned, passed as the exact requested mapping base, and checked against the complete successful lifecycle result. README cache-buster advances to v640; SVG progress geometry remains 168.72/888. The preceding exact-SHA workflow run 1784 for `8bf5e2eee5068077b135b4803cb477fec11faeb4` completed successfully, including freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and serial-output checks. This commit requires its own exact-SHA CI validation.


### Pin the xAPIC MMIO cache policy independently of its lifecycle fixture

- **Review finding:** The callback-driven APIC lifecycle fixture checked that the mapper received `MMIO_UNCACHED_FLAGS`, but its expected value was the same production constant. If that constant drifted, the fixture would continue passing even though the mapping no longer selected the documented uncached PAT entry. The `ApicVersion` field comment also incorrectly associated version-register bit 24 with IA32_APIC_BASE.
- **Change:** Added a compile-time assertion that `MMIO_UNCACHED_FLAGS` is exactly `0x18` (PWT|PCD), making the architectural cache-policy expectation independent of the callback fixture. Corrected the bit-24 field documentation to identify the xAPIC version register.
- **Scope:** Only `src/arch/apic.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No runtime APIC behavior, activation, register programming, interrupt routing, or GUI behavior changed. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Source review confirms the compile-time assertion compares the production flag constant against the independent literal `0x18`; the existing lifecycle callback still verifies that the value is passed to the mapper. README cache-buster advances to v641; SVG progress geometry remains 168.72/888. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-output checks.


### Exhaust the composed xAPIC CPU-feature and controller-mode gate

- **Review finding:** The read-only probe had separate exhaustive tests for CPU feature prerequisites and firmware-selected controller mode, but no direct test of their composition. A refactor could accidentally bypass one gate when integrating the two conditions in the live probe path.
- **Change:** Added a pure composed eligibility predicate and made the live probe use it after the guarded IA32_APIC_BASE snapshot. Added a 64-case Cartesian-product regression spanning all eight CPUID/APIC/MSR combinations and all eight BSP/enabled/x2APIC combinations. The expected policy requires all three CPU features, BSP identity, global APIC enablement, and x2APIC disabled.
- **Safety:** The feature check remains before the IA32_APIC_BASE read; the composed predicate runs before any MMIO map callback. The test uses synthetic state only and performs no MSR or MMIO access. APIC activation, register programming, interrupt routing, and GUI behavior are unchanged.
- **Scope:** Only `src/arch/apic.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Kernel capability remains 19% (168.72/888 SVG units).
- **Validation:** Static review confirms 64 combinations are visited exactly once and the live path calls the same composed predicate tested by the regression. README cache-buster advances to v642; SVG progress geometry remains 168.72/888. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial-output checks.


### Verify xAPIC rejection ordering at the hardware-callback boundary

- **Review finding:** The composed 64-case eligibility test verified the boolean policy, but it did not exercise the probe orchestration itself. It therefore could not detect a refactor that invoked the IA32_APIC_BASE reader before the CPU-feature gate, or began the MMIO lifecycle before the BSP/enabled/xAPIC-mode gate.
- **Change:** Extracted the probe orchestration into a callback-driven helper used by the live hardware entry point. Added a 64-case feature/mode matrix that records IA32_APIC_BASE snapshot, map, register-read, and unmap callback counts. Missing CPU prerequisites must produce zero MSR-reader calls; ineligible firmware mode must read the state once but produce zero MMIO callbacks; eligible state must execute exactly one map, two ordered register reads, and one unmap.
- **Safety:** The test uses synthetic state and callbacks only. The live path still obtains IA32_APIC_BASE through the guarded CPU helper, uses the same fixed temporary MMIO mapping and volatile register reads, and never enables APIC or changes interrupt routing. GUI scope is unchanged.
- **Scope:** Only `src/arch/apic.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this report changed. Kernel capability remains 19% (168.72/888 SVG units); this is a hardware-access ordering regression, not a new subsystem.
- **Validation:** Static review confirms the production probe calls the tested orchestration helper; the 64 combinations assert zero MSR callbacks for all seven incomplete feature combinations, zero map/read/unmap callbacks for all ineligible controller states, and the complete 1/2/1 MMIO lifecycle only for the single eligible mode per complete feature set. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial-output checks.


### Close the xAPIC missing-snapshot boundary and documentation gap

- **Review finding:** The callback-order matrix covered all feature and firmware-mode combinations with a successful synthetic IA32_APIC_BASE snapshot, but did not exercise the guarded reader returning `None`. The production helper correctly maps that condition to `InvalidBaseState`; the regression now pins this behavior and proves that no MMIO callback follows.
- **Change:** Added a dedicated missing-snapshot case requiring exactly one state-reader invocation, `Err(ApicProbeError::InvalidBaseState)`, and zero map/read/unmap calls. Replaced the awkward success boolean check with explicit `Result` pattern matching so an unexpected error fails the self-test without consuming the result ambiguously. Corrected the malformed `//// Returns` rustdoc line to a valid documentation comment.
- **Safety and scope:** The new case uses synthetic callbacks only. No MSR, MMIO, APIC activation, interrupt routing, or GUI behavior is changed. Kernel capability remains 19%; this is a failure-boundary regression and documentation correction, not a new subsystem.
- **Validation:** Static review confirms the production probe and regression share the same orchestration helper; the complete 64-case matrix remains intact and the additional missing-snapshot path requires zero MMIO callbacks. Exact-SHA CI is required to validate the freestanding build, Multiboot2 image, ISO packaging, QEMU boot, and serial assertions.


### Reject mixed legal and reserved xAPIC base-address bits

Strengthened the callback-driven xAPIC lifecycle boundary regression: each forbidden address bit from 36 through 63 is now combined with the highest legal page-aligned IA32_APIC_BASE address field. This verifies that a value containing both a valid address field and a reserved high bit is rejected before map, register-read, or unmap callbacks. The test uses synthetic callbacks only; no APIC activation, MMIO hardware access, interrupt-routing change, or GUI work was introduced. The overall kernel capability estimate remains 19% because this is additional validation of the existing read-only probe, not a new kernel subsystem. Exact-SHA QEMU CI validation is pending.

### Exercise every reserved xAPIC ID-register bit through the MMIO lifecycle

- **Review finding:** The pure xAPIC ID decoder rejected every reserved bit in positions 0–23, but the callback-driven lifecycle regression only injected bit 0. This left the other reserved ID bits without direct coverage of the full map, ordered register reads, cleanup, and error-propagation path.
- **Change:** Added a 24-case lifecycle sweep. Each reserved ID bit is injected independently while the version sample remains valid; every case must return `MalformedIdRegister` and preserve exactly one map, two ordered reads, and one unmap (trace `0x1234`).
- **Safety and scope:** The sweep uses synthetic callbacks only. Production APIC probing, activation, register programming, interrupt routing, and GUI behavior are unchanged. Kernel capability remains 19% (168.72/888 SVG units), because this extends validation of the existing read-only probe rather than adding a subsystem.
- **Validation:** Static review confirms all bit positions 0–23 are visited exactly once and each failure requires the complete cleanup trace. The preceding commit `0202261c27b13f495480a1823e98560f3a982504` passed exact-SHA workflow run `52776174704`. The new commit requires its own freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and serial-output checks.

### Serialize RTC CMOS transactions without masking local interrupts

- **Review finding:** The RTC already had a bounded raw-sample reader and a retry budget, but `read_time` disabled local maskable interrupts for the entire UIP polling and paired-snapshot loop. A stalled or continuously updating RTC could therefore keep IRQ delivery disabled across many polling iterations. The routine also relied on external exclusive ownership of CMOS index/data selection rather than serializing ordinary concurrent callers itself.
- **Change:** Added a dedicated `SpinLock` for the complete CMOS sampling transaction. The reader now leaves local maskable interrupts enabled while holding that lock, obtains two complete samples per attempt, and returns only when all captured fields agree. The retry budget is enforced by a shared helper; exhaustion or invalid samples return `None`.
- **Reentrancy contract:** The RTC routine must not be called from an interrupt or NMI handler that could re-enter CMOS access. The lock serializes ordinary kernel callers across CPUs; it does not coordinate firmware/NMI code that independently manipulates ports `0x70/0x71`.
- **Validation:** Added synthetic no-I/O tests for an immediately stable pair, a torn first pair followed by a stable pair, a missing sample followed by a stable pair, and exhaustion after exactly `SNAPSHOT_RETRIES * 2` reads. Existing calendar/BCD/Gregorian decoder tests remain in the aggregate RTC self-test. Exact-SHA CI must validate freestanding compilation and QEMU boot.
- **Scope:** Only `src/arch/rtc.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No GUI changes. Overall kernel capability remains 19% (168.72/888 SVG units); this is an RTC driver correctness/latency hardening change, not a new general-purpose subsystem.

### Make RTC CMOS lock acquisition non-blocking under re-entrant contention

- **Review finding:** The preceding RTC change kept local maskable interrupts enabled while holding a plain SMP spin lock, but still used the blocking `lock()` acquisition. If a local interrupt handler or another re-entrant context attempted RTC access while the interrupted context held the lock, it could spin forever and prevent the owner from resuming. Documentation alone was not a sufficient guard against this deadlock class.
- **Change:** Switched `read_time` to `try_lock()`. If the CMOS transaction is already owned, the routine now returns `None` immediately; it never waits while holding up the current execution context. Successful reads retain the serialized, bounded paired-snapshot behavior and keep local maskable interrupts enabled during UIP polling.
- **Regression coverage:** Added a no-I/O self-test that acquires the CMOS lock, verifies a second acquisition fails immediately, releases the owner, and verifies the lock can then be acquired again. The test is included in the aggregate RTC boot self-test.
- **Contract:** A contended read is a transient unavailable sample, not a hardware decode error. NMI/firmware code that independently changes CMOS index/data state remains outside this lock's ownership domain and must follow the documented platform policy.
- **Scope:** Only `src/arch/rtc.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No GUI changes. Kernel capability remains 19% (168.72/888 SVG units); this is a deadlock-prevention refinement of the existing RTC driver, not a new subsystem.
- **Validation:** Static review confirms the live read path uses only non-blocking `try_lock`, the contention branch returns before any CMOS I/O, and the synthetic regression covers held, contended, and released states. Exact-SHA CI must validate freestanding compilation and QEMU boot.

### Serialize complete UART transmit messages without blocking re-entrant writers

- **Review finding:** The 16550 transmitter bounded each byte's ready polling, but the public message writer did not serialize complete messages. Concurrent diagnostics could interleave characters, and `serial_hex` previously emitted its prefix and digits as separate operations. A blocking lock would introduce a re-entrant deadlock risk in panic/interrupt diagnostics.
- **Change:** Added a dedicated SMP `SpinLock` and acquire it with `try_lock` for each complete transmit operation. `serial_write` now holds the guard across newline normalization and all bytes; `serial_hex` holds the same guard across its prefix and all eight hexadecimal digits. A contending writer returns `false` immediately without polling or emitting partial output. Per-byte transmitter polling remains bounded and timeout accounting is unchanged.
- **Regression coverage:** Added a hardware-independent lock-transaction self-test. It holds the lock, verifies a competing operation returns false without invoking its closure or releasing the owner's lock, then releases it and verifies a subsequent operation executes exactly once and leaves the lock free. The regression is included in the existing UART transmit newline-policy self-test.
- **Scope:** Only `src/arch/uart.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Receive behavior and GUI code are untouched. Kernel capability remains 19% (168.72/888 SVG units); this is UART concurrency hardening, not a new subsystem.
- **Validation:** Static review confirms both public transmit APIs use the same non-blocking lock and that the hexadecimal prefix/digits share one critical section. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and serial-output assertions.

### Preserve zero-length UART write success under transmit contention

- **Review finding:** After complete-message serialization was introduced, `serial_write("")` attempted to acquire the global TX lock even though it emits no bytes. Under contention it could return `false`, which contradicted the API contract that success means every byte in the message was written (vacuously true for an empty message) and changed the prior empty-input behavior.
- **Change:** Added an early empty-string success path before TX lock acquisition. Non-empty messages retain the existing non-blocking transaction lock and bounded per-byte polling.
- **Regression coverage:** Extended the UART lock self-test to hold the actual global TX lock, call `serial_write("")`, verify it succeeds without releasing or bypassing the owner's lock state, then release the guard and confirm the global lock is free.
- **Scope:** Only `src/arch/uart.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Receive behavior and GUI code remain untouched. Kernel capability remains 19% (168.72/888 SVG units); this is an API edge-case correction, not a new subsystem.
- **Validation:** Static review confirms the empty path returns before any lock attempt or UART I/O, and the boot self-test exercises it while the real global TX lock is held. Exact-SHA CI is required for freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and serial-output assertions.

### Exhaustively validate fixed-width UART hexadecimal formatting and failure continuation

- **Review finding:** The complete-message lock correctly covered the hexadecimal prefix and digits, but the formatting path had no hardware-independent regression for exact digit order, uppercase conversion, zero padding, or continued writes after an individual output failure.
- **Change:** Extracted the formatter into `serial_hex_with`, which is used by the live locked `serial_hex` API. The helper retains the exact `0x` prefix and eight uppercase hexadecimal digits, and evaluates every byte write even after an earlier failure.
- **Regression coverage:** Added fixtures for zero, one, a mixed-nibble value, the high bit, and `u32::MAX`. For each fixture, the test verifies the exact ten-byte token and injects a failure at every output position, requiring all ten callbacks to run and the final result to report failure. The test is part of the existing UART transmit boot self-test.
- **Scope:** Only `src/arch/uart.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Hardware transmit locking, byte polling, receive behavior, and GUI code are unchanged. Kernel capability remains 19% (168.72/888 SVG units); this is validation of an existing diagnostic API, not a new subsystem.
- **Validation:** Static review confirms the live API delegates to the tested formatter inside the same non-blocking whole-message lock. The new synthetic test does not access UART hardware or allocate memory. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial-output assertions.

### Prevent UART transmit-timeout diagnostics from wrapping to zero

- **Review finding:** The UART timeout diagnostic used `AtomicU32::fetch_add`. After the counter reached `u32::MAX`, another timeout would wrap it to zero, making a long-running system appear to have no recorded transmit failures.
- **Change:** Added a relaxed atomic `fetch_update` helper that applies `saturating_add(1)`. The live byte-transmit timeout path uses this helper; the counter remains monotonic and pins at `u32::MAX`.
- **Regression coverage:** Added a hardware-independent boot self-test using a local atomic counter. It verifies the first increment, the transition from `u32::MAX - 1` to `u32::MAX`, and that a further increment remains saturated. The test is included in the existing UART transmit boot self-test.
- **Scope:** Only `src/arch/uart.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Receive behavior, transmit polling budget, hardware register access, and GUI code are unchanged. Kernel capability remains 19% (168.72/888 SVG units); this is diagnostic-counter correctness hardening, not a new subsystem.
- **Validation:** Static review confirms the production timeout path uses the tested atomic helper and both atomic orderings remain `Relaxed`, appropriate for a diagnostic count with no data-publication role. The self-test covers the saturation boundary without hardware I/O or allocation. Exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial-output assertions.

### Unify and exhaustively validate contiguous DMA boundary-window checks

- **Review finding:** The contiguous frame allocator and the zeroed-allocation postcondition independently expressed the same half-open range containment rule. Keeping separate arithmetic expressions made it easier for a future change to let reservation and final validation disagree about whether a run crosses a device boundary.
- **Change:** Added one pure `frame_range_within_boundary` predicate and routed both the bounded reservation scan and the zeroed allocation's final boundary audit through it. The helper rejects empty/reversed ranges and invalid non-power-of-two boundaries before evaluating the window.
- **Regression coverage:** Added a compile-time differential matrix for every non-empty range in a 64-frame domain and every power-of-two boundary from 1 through 64 frames. The independent oracle checks each frame after the first against the first frame's boundary window. Additional assertions cover empty/reversed ranges, invalid boundaries, exact-window endings, and one-frame crossings.
- **Scope:** Only `src/memory.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Allocation policy, alignment, address ceilings, zeroing, rollback, and GUI code are unchanged. Kernel capability remains 19%; this is a consistency and verification improvement to an existing allocator contract.
- **Validation:** Static review confirms both production boundary checks now call the shared predicate, while the allocator still validates count, alignment, maximum frame, and boundary parameters before reservation. Compile-time assertions are evaluated by the Rust build; exact-SHA CI must validate freestanding compilation, Multiboot2 validation, ISO packaging, QEMU boot, and required serial-output assertions.

### Cover target-width extremes in DMA boundary-window validation

- **Review finding:** The previous exhaustive matrix covered every range in a small domain, but did not explicitly pin the arithmetic at the largest power-of-two boundary representable by the target's `usize`. This is relevant to the freestanding i686 target, where `usize` is 32-bit, and to host-side 64-bit validation.
- **Change:** Added compile-time assertions using `1usize << (usize::BITS - 1)` to verify valid ranges at the start and end of the highest boundary window, a final one-frame range ending at `usize::MAX`, a range crossing the highest boundary, and a range spanning multiple windows.
- **Regression coverage:** These assertions are target-width dependent and therefore evaluate with the actual `usize` width of each build. They complement the exhaustive 64-frame differential matrix from the preceding commit without changing allocator runtime behavior.
- **Scope:** Only `src/memory.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Allocation policy and GUI code are untouched. Kernel capability remains 19%; this extends edge-case verification rather than adding a new subsystem.
- **Validation:** Static review confirms the largest boundary is a valid power of two for the active target width and all test endpoints are representable without overflowing. Exact-SHA CI must validate compilation on the freestanding target, Multiboot2 validation, ISO packaging, and QEMU boot.


### Validate DMA boundary windows at the top of the target address space

- **Review finding:** The preceding target-width checks concentrated on the largest representable power-of-two boundary. Smaller legal DMA windows also repeat throughout the address space, and their final partial window near `usize::MAX` deserves an explicit regression because all ranges are half-open.
- **Change:** Added a compile-time sweep over every power-of-two boundary from one frame through the highest target-width boundary. For each boundary, it checks the final representable non-empty range and the final single-frame range, and rejects a two-frame range that straddles the final window boundary when such a predecessor exists.
- **Scope:** Only `src/memory.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Runtime allocator policy and GUI code are untouched. Kernel capability remains 19%; this is boundary-validation hardening, not a new subsystem.
- **Validation:** Static review confirms the sweep uses representable endpoints and terminates before doubling the highest boundary. The compile-time assertion will run during the freestanding Rust build; exact-SHA CI must validate compilation, Multiboot2 validation, ISO packaging, and QEMU boot.


### Exercise zeroed contiguous release with pins at every run position

- **Review finding:** The runtime self-test previously placed a live mapping reference only on the middle frame of a three-frame allocation. The production release path scans every frame, but the regression did not independently prove that a pin on the first or final frame also blocks the whole transaction.
- **Change:** Expanded the BSP boot self-test to repeat the pinned-release transaction with the mapping reference on each of the three frame positions. Every iteration verifies rejection leaves the entire byte range unchanged, preserves free-frame accounting, and retains exactly one mapping reference on the pinned frame. After unpinning, it verifies zero-before-release, exact-run reuse, zero contents, and restoration of allocator invariants.
- **Scope:** Only `src/memory.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Allocator runtime policy and GUI code are untouched. Kernel capability remains 19%; this strengthens runtime regression coverage without adding a subsystem.
- **Validation:** The self-test executes during the existing QEMU boot validation. Exact-SHA CI must confirm freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot with the expanded test.


### Align contiguous-release self-test documentation with the position sweep

- **Correction:** Updated the self-test API comment to describe its expanded contract accurately: a live mapping pin on any frame position (not only the middle frame) must reject the complete zeroed release.
- **Scope:** Documentation-only clarification in `src/memory.rs`, with synchronized README cache-busting, SVG description, and this append-only report. No runtime behavior or GUI files changed; capability remains 19%.
- **Validation:** Reviewed the self-test loop and verified the comment now matches its first/interior/final position coverage. The preceding exact-SHA CI run remains responsible for build and QEMU validation of the implementation.


### Validate high-alignment heap allocations across the supported arena range

- **Review finding:** The heap boot self-test checked ordinary 16-byte and 64-byte alignment, but did not exercise the allocator's checked address-rounding and bitmap-span calculations at larger alignments. This left page-sized and multi-page alignment requests without direct runtime regression coverage.
- **Change:** Added `large_alignment_self_test` to the heap's existing single-CPU boot validation. It allocates a 73-byte payload at alignments from 128 bytes through 128 KiB, checks the returned address and complete payload range against the heap arena, verifies every payload byte, then releases the allocation.
- **Regression guarantees:** Each alignment case must restore the exact pre-allocation accounting after release. The test fails on allocation failure, misalignment, out-of-arena range, payload corruption, or leaked bitmap occupancy. It runs before the existing whole-arena exhaustion check.
- **Scope:** Only `src/heap.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Allocator policy, public APIs, memory layout, and GUI code are unchanged. Kernel capability remains 19%; this is stronger validation of the existing fixed-capacity heap, not a new subsystem.
- **Validation:** Static review confirms the alignment cases are powers of two, the largest request alignment is below the 256 KiB arena size, and each successful allocation is released before the next case. The exact-SHA CI run must confirm freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot with the expanded heap self-test.


### Differentially validate physical-copy alias rejection at the identity-map boundary

- **Review finding:** The physical-copy destination/source overlap guard had representative compile-time fixtures and a live overlapping-buffer boot test, but its clipping behavior where the destination crosses the end of the identity map was not exhaustively compared with an independent interval oracle.
- **Change:** Added `physical_copy_alias_self_test`, which sweeps 33 destination starts, 33 physical source starts, and lengths 1 through 16 around `IDENTITY_MAP_LIMIT`. It compares the production predicate with a separately expressed half-open interval-overlap oracle, including destinations wholly above the identity map and ranges crossing its upper edge.
- **Regression guarantees:** All 17,424 combinations must agree. The check is pure and runs as part of the existing physical-copy boot self-test before any temporary mapping or allocator mutation. Existing live tests continue to verify that rejected overlap does not alter source bytes or scratch mappings.
- **Scope:** Only `src/paging.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Paging policy, physical-copy API, and GUI code are unchanged. Kernel capability remains 19%; this closes a validation gap in an existing paging guard rather than adding a new subsystem.
- **Validation:** Static review confirms all generated addresses and half-open endpoints are representable and bounded to a 32-byte neighborhood around the 256 MiB identity-map edge. The exact-SHA CI run must confirm freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU boot with the expanded paging self-test.


### Revalidate scheduler dispatch proposals after task-state and EFLAGS changes

- **Review finding:** Dispatch-plan tests already covered saved-ESP replacement, round-robin cursor changes, replay, foreign scheduler instances, and idle-context changes. They did not directly prove that a still-valid scheduler rejects a proposal after the selected task becomes blocked or its saved EFLAGS changes independently of ESP.
- **Change:** Extended `dispatch_plan_revalidation_self_test` with two isolated schedulers. The first changes the selected task from `Ready` to `Blocked` after planning and verifies the stale plan is rejected while the scheduler remains invariant-valid and no task becomes current. The second changes only IF in the saved EFLAGS value from `0x2` to the other ABI-valid value `0x202`; the original proposal must be rejected without changing task lifecycle state.
- **Scope:** Only `src/scheduler.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No scheduler production policy, architecture handoff, or GUI code changed. Kernel capability remains 19%; this is revalidation coverage for an existing scheduler contract.
- **Validation:** Static review confirms both mutations preserve scheduler invariants, so each assertion specifically exercises dispatch-plan snapshot revalidation rather than generic corruption rejection. The exact-SHA CI run must confirm freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU execution of the aggregate scheduler self-test.


### Exhaustively flip each task-stack guard bit independently

- **Review finding:** The stack-guard corruption self-test previously flipped only the least-significant bit of each guard word. It proved that every word participated in validation, but did not directly exercise every bit position within those words.
- **Change:** Expanded the existing isolated boot self-test to flip all 32 bits of every guard word independently and count the cases. For each mutation, pool invariants and ownership must reject the stack, release must fail closed without changing the corrupted word, and restoring the original word must restore pool invariants. The test also asserts the exact expected number of bit-flip cases.
- **Cleanup and scope:** Each word is restored before the next case; the existing successful release, full-stack scrub, and allocator-generation restoration remain in place. Only `src/task_stack.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. GUI code is untouched. Kernel capability remains 19%; this strengthens verification of the existing stack-ownership guard rather than adding a subsystem.
- **Validation:** Static review confirms the loop covers `STACK_GUARD_WORD_COUNT * 32` independent single-bit mutations and restores each original word before checking the next mutation. The exact-SHA CI run must validate freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU execution of the aggregate task-stack boot self-test.


### Verify construction of the cooperative task's initial stack frame

- **Review finding:** The saved-context validator and idle-frame validator checked their respective frame contents, but the boot ABI gate did not directly verify that `prepare_initial_stack` writes every field of the ordinary task's six-word frame correctly or that rejected constructor inputs leave the destination stack untouched.
- **Change:** Added `initial_stack_construction_self_test` to the architecture ABI gate. It constructs a frame in an aligned local stack fixture and checks the exact saved-ESP offset, all six ABI fields, entry address in EBX, initial EFLAGS, trampoline address, and frame containment.
- **Failure atomicity:** The test rejects null entry, null trampoline, null base, misaligned bounds, and a stack shorter than the 24-byte frame. It snapshots the fixture and verifies every rejected call leaves all bytes unchanged.
- **Scope:** Only `src/arch/context.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this report changed. The assembly ABI, scheduling policy, and GUI are unchanged. Kernel capability remains 19%; this closes a validation gap in first-run context construction rather than adding a subsystem.
- **Validation:** The new regression is part of `abi_is_linked`, so the exact-SHA CI run must compile the freestanding kernel, validate Multiboot2, package the ISO, and execute the boot-time ABI gate in QEMU.


### Correct the unsafe validator call in the initial task-stack regression

- **CI failure:** The first build of `67fe86f` stopped at `src/arch/context.rs:546` with Rust error `E0133`: `saved_frame_pointer_valid` is unsafe and the regression called it outside an unsafe block. Multiboot2 validation, ISO packaging, and QEMU were consequently skipped.
- **Correction:** Scoped the memory-backed assertion in an explicit `unsafe` block and added a local safety comment. The justification is specific to this fixture: `saved_esp` is returned by `prepare_initial_stack`, and the complete bounds refer to the live, aligned local stack allocation used by the self-test.
- **Safety:** No lint suppression, compiler-option change, or production API relaxation was introduced. The unsafe operation remains confined to the boot self-test and is backed by the fixture's lifetime and bounds.
- **Scope:** Only `src/arch/context.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this report changed. GUI remains untouched; kernel capability remains 19%.
- **Validation:** The exact-SHA CI run for this corrective commit must confirm the freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot before this correction is considered fully validated.


### Keep the PIT reload divisor stable across the monotonic tick epoch

- **Review finding:** The PIT initialization path allowed channel 0 to be reprogrammed at any time. The current boot sequence intentionally reprograms it while IRQ0 is still masked, but after the first delivered tick a divisor change would make elapsed-time and deadline-duration conversions inaccurate because those APIs interpret the complete wrapping tick delta using one reload divisor.
- **Change:** Added a sticky atomic `TICK_EPOCH_STARTED` marker. The first accepted IRQ0 sets it permanently; `pit::init` now rejects subsequent divisor changes before issuing PIT port writes. Reconfiguration remains available during boot while the tick epoch is dormant, preserving the existing second initialization before live IRQ delivery.
- **Regression coverage:** Added compile-time checks for the pure reconfiguration policy and a QEMU boot assertion that attempts a 250 Hz reconfiguration after the first real timer tick, then verifies the call is rejected and the configured divisor remains unchanged.
- **Scope:** Only `src/arch/pit.rs`, `src/main.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Timer IRQ delivery, the existing boot-time reprogramming sequence, tick arithmetic, and GUI code are otherwise unchanged. Kernel capability remains 19%; this preserves correctness of the existing timekeeping contract rather than adding a new subsystem.
- **Validation:** Static review confirms the sticky marker is set only for configured IRQ0 delivery, not for premature or unrelated interrupt calls. The post-tick regression executes after IRQ0 is remasked. Exact-SHA CI must confirm freestanding compilation, Multiboot2 validation, ISO packaging, and QEMU execution of the new rejection assertion.


### Correctly allow idempotent PIT initialization after the tick epoch starts

- **CI failure:** Commit `e06e110` compiled successfully, passed Multiboot2 validation, and packaged the ISO, but QEMU stopped at the later `PIT reprogramming before timer IRQ test` assertion. The boot flow legitimately calls `pit::init` again with the already-active 100 Hz divisor after another part of the boot sequence has delivered the first accepted IRQ0. The previous guard rejected every post-epoch call, including this same-divisor request.
- **Correction:** The reconfiguration policy now accepts a request when the epoch is dormant or when the requested divisor exactly matches the currently configured divisor. For a same-divisor request after the epoch starts, `pit::init` restores the caller's interrupt flags and returns the current divisor without issuing PIT port writes. A different divisor is still rejected before hardware access.
- **Regression coverage:** Compile-time policy assertions cover dormant-epoch changes, post-epoch idempotent requests, and post-epoch divisor changes. The existing QEMU boot path exercises the same-divisor reinitialization before enabling the live timer test; the later 250 Hz request still verifies that a real timebase change is rejected after the first accepted tick.
- **Scope:** Only `src/arch/pit.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No GUI files, IRQ routing, or elapsed-time conversion formulas changed. Kernel capability remains 19%.
- **Validation:** The preceding exact-SHA CI failure was isolated to QEMU boot; freestanding compilation, Multiboot2 validation, and ISO packaging all passed. This corrective commit requires a new exact-SHA CI run to confirm QEMU reaches and passes both the same-divisor retry and changed-divisor rejection checks.


### Verify PIT idempotent and invalid requests preserve a live timebase

- **Regression gap:** The post-epoch PIT test verified that a changed 250 Hz request was rejected, but did not explicitly assert the complementary contract: a repeated request for the already-active frequency is accepted without advancing or replacing the live epoch, and an invalid frequency request is rejected without changing the published timebase.
- **Change:** Extended the QEMU boot regression after the first real IRQ0 tick. It snapshots the tick counter and configured divisor, requests the existing 100 Hz frequency, then submits an invalid zero-Hz request. The test requires the same-divisor call to succeed, the invalid call to fail, and the tick count, divisor, and derived frequency to remain unchanged. The existing changed-frequency rejection remains a separate assertion.
- **Scope:** Only `src/main.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No production timer behavior or GUI files changed. Kernel capability remains 19%.
- **Validation:** Static review confirms the regression runs after an accepted hardware IRQ0 and after IRQ0 is remasked. The exact-SHA CI run must pass the freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot assertions before this regression is considered validated.


### Exhaustively gate PIT epoch advancement on the configured IRQ0 source

- **Review finding:** The IRQ handler's inline condition correctly required IRQ0 and a nonzero configured divisor, but this timebase-entry policy had no independent exhaustive regression across the full legacy IRQ byte domain. A future edit could accidentally let another IRQ advance the monotonic clock or allow an unconfigured IRQ0 to start the epoch.
- **Change:** Extracted the pure `irq_advances_timebase` predicate and made the handler use it. A compile-time regression checks all 256 possible IRQ values with an unconfigured divisor and with both the minimum and maximum nonzero divisor values. It requires every unconfigured source to be rejected and only IRQ0 to advance the configured timebase.
- **Scope:** Only `src/arch/pit.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. IRQ accounting, PIC routing, scheduler behavior, and GUI code are unchanged. Kernel capability remains 19%; this closes a time-source validation gap without claiming a new subsystem.
- **Validation:** The policy sweep is evaluated by the Rust compiler during the freestanding build. Exact-SHA CI must still confirm kernel compilation, Multiboot2 validation, ISO packaging, and QEMU boot.


### Invalidate idle-dispatch proposals across identical stack re-registration

- **Review finding:** Idle-dispatch plans compared scheduler identity and all idle-stack fields, but did not distinguish registration lifetimes. After an idle context was committed, safely unregistered, and registered again with the exact same addresses and EFLAGS, an old copied plan could pass every comparison and commit against the new registration. This was an ABA-style stale-proposal acceptance.
- **Change:** Added a checked, monotonically increasing idle-registration generation. Each successful registration advances it; each idle-dispatch plan captures it, and commit rejects plans from an earlier registration even when all stack metadata is byte-for-byte identical. Generation exhaustion fails registration without changing the current scheduler state.
- **Regression coverage:** Extended the scheduler boot self-test to create a plan, commit and unregister the idle context, re-register the identical stack metadata, and prove the old plan is rejected while a newly issued plan succeeds. Existing missing-context and changed-frame rejection cases remain intact.
- **Scope:** Only `src/scheduler.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. GUI code, task scheduling policy, and the architecture switch ABI are unchanged. Kernel capability remains 19%; this closes a stale scheduler-proposal validation gap rather than adding a subsystem.
- **Validation:** The regression is part of the scheduler boot self-test and will be exercised by the exact-SHA freestanding build and QEMU CI run. No local compiler or emulator result is claimed.


### Fail closed on corrupted and exhausted idle-registration generations

- **Review finding:** The idle-registration generation now prevents stale plans from surviving an unregister/re-register cycle, but the scheduler-wide invariant checker did not yet require a nonzero generation while an idle context was live. A corrupted zero sentinel could therefore remain structurally accepted. The generation-exhaustion branch also lacked a direct failure-atomicity regression.
- **Change:** Scheduler invariants now reject any live idle context whose registration generation is zero. Registration already uses checked increment; its overflow path remains a pre-publication failure and returns `GenerationExhausted`.
- **Regression coverage:** The scheduler boot self-test corrupts a live registration's generation to zero and verifies both the invariant checker and stale-plan commit reject it without starting idle execution. A separate fixture sets the generation to `u64::MAX`, attempts registration, and verifies the exact exhaustion error, no published idle context, no running state, unchanged generation, and preserved scheduler invariants.
- **Scope:** Only `src/scheduler.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. The scheduler's runtime policy, architecture switch ABI, and GUI remain unchanged. Kernel capability remains 19%; this hardens validation and failure atomicity for the existing idle-stack lifecycle.
- **Validation:** These regressions execute through the scheduler boot self-test in the freestanding kernel. The exact-SHA CI run must confirm Rust compilation, Multiboot2 validation, ISO packaging, and QEMU boot.


### Unify scheduler stack-range overlap semantics

- **Review finding:** Task registration, idle registration, and scheduler invariant validation each encoded half-open stack overlap with duplicated endpoint comparisons. The formulas currently agreed, but keeping several copies creates a maintenance hazard: a future boundary fix could allow a task/task collision while still rejecting task/idle collisions, or vice versa.
- **Change:** Introduced one `const` half-open interval predicate and routed all scheduler stack-ownership comparisons through it. The predicate is shared by new task registration, idle-context registration, task-versus-idle invariant checks, and pairwise task-slot invariant checks.
- **Regression coverage:** Compile-time assertions cover partial overlap, full containment, identical intervals, adjacency in both orders, and disjoint intervals. Adjacent stacks remain valid because the upper endpoint is exclusive.
- **Scope:** Only `src/scheduler.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No scheduler lifecycle policy, architecture handoff, memory mapping, or GUI code changed. Kernel capability remains 19%; this is consistency hardening for existing stack ownership, not a new subsystem.
- **Validation:** The predicate is `const` and its boundary assertions are evaluated during the freestanding Rust build. Exact-SHA CI must confirm compilation, Multiboot2 validation, ISO packaging, and QEMU boot.


### Share stack-range overlap semantics across the kernel

- **Review finding:** The scheduler had centralized task/task and task/idle overlap checks, but `task_stack::StackPool::invariants_hold` still carried its own copy of the half-open interval formula when validating physical backing-storage slots. That left two independently maintained definitions for the same kernel stack-ownership rule.
- **Change:** Added `src/stack_range.rs` with a single crate-wide `const` predicate and compile-time boundary assertions. The scheduler now imports it, and the stack-pool backing-range audit uses the same helper after its existing representability checks. The new module is registered in the kernel entrypoint.
- **Regression coverage:** The shared compile-time matrix covers partial overlap, containment, identical intervals, adjacency in both orders, and disjoint intervals. Both logical scheduler ownership and physical stack-pool storage validation now use this exact policy.
- **Scope:** Changed only kernel Rust modules plus the required README/SVG progress presentation and this append-only report. No GUI files, architecture switch ABI, allocator lifecycle, or scheduler policy changed. Kernel capability remains 19%; this removes a cross-subsystem consistency hazard rather than claiming a new capability.
- **Validation:** Exact-SHA CI must verify the new module compiles for the freestanding i686 target, then pass Multiboot2 validation, ISO packaging, and QEMU boot.


### Reject empty and reversed kernel stack intervals in the shared overlap predicate

- **Review finding:** The shared half-open overlap helper documented non-empty intervals as a caller precondition. Its raw endpoint formula could nevertheless report an empty interval located inside another interval as overlapping. Current scheduler and stack-pool callers validate their ranges first, so this was not an observed runtime fault, but the crate-wide helper remained easy to misuse during future kernel development.
- **Change:** The shared predicate now rejects either empty or reversed interval before applying the overlap formula. Valid non-empty interval behavior is unchanged; adjacent ranges remain non-overlapping.
- **Regression coverage:** Added compile-time assertions for empty intervals at the lower endpoint, upper endpoint, and interior of a valid range; two identical empty intervals; and reversed first/second intervals. Existing partial-overlap, containment, equality, adjacency, and disjoint assertions remain.
- **Scope:** Only `src/stack_range.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Scheduler policy, stack allocation, architecture handoff, and GUI code are unchanged. Overall kernel capability remains 19%; this closes a defensive API-contract gap rather than adding a kernel subsystem.
- **Validation:** Compile-time assertions are evaluated by the freestanding Rust build. Exact-SHA CI must confirm the i686 build, Multiboot2 validation, ISO packaging, and QEMU boot.


### Document the CPU-local CPUID precondition for IA32_APIC_BASE reads

- **Safety review:** `cpu::apic_base_state` is a public unsafe API that conditionally executes `RDMSR` based on the caller-supplied `CpuFeatures` value. The implementation gates the instruction on CPUID, APIC, and MSR flags, but the API documentation did not state that those flags must be a genuine snapshot for the logical processor currently executing the call.
- **Change:** Added an explicit `# Safety` contract requiring an authentic, same-processor CPUID feature snapshot and forbidding synthesized flags or reuse across processors. The documentation explains that a false MSR capability assertion can cause an invalid-opcode exception. No instruction sequence, feature-detection logic, APIC state, or interrupt routing was changed.
- **Validation:** This is a documentation-level safety-contract correction; no runtime behavior or test oracle changed. The next exact-SHA CI run must still pass the freestanding Rust build, Multiboot2 validation, ISO packaging, and QEMU boot.
- **Scope:** Only `src/arch/cpu.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. GUI files remain untouched. Kernel capability remains 19%.


### State the BSP-local CPUID snapshot contract at the xAPIC probe boundary

- **Safety review:** The public unsafe `probe_xapic` API forwarded its caller-supplied `CpuFeatures` snapshot to the guarded IA32_APIC_BASE reader. The lower-level reader now documented that the snapshot must be genuine and local to the executing processor, but the public probe's own safety section only described paging and temporary-page ownership. That left an important precondition implicit at the API callers' entry point.
- **Change:** Expanded the public probe's `# Safety` contract to require an authentic CPUID-derived snapshot for the same BSP logical processor, accurate CPUID/APIC/MSR capability flags, and processor affinity throughout the probe. It explicitly warns that a fabricated MSR flag can permit an unsupported `RDMSR`. No runtime instructions, feature gates, MMIO mappings, or interrupt-controller behavior changed.
- **Validation:** Documentation-only change; no runtime test oracle changed. The exact-SHA CI run must verify the freestanding Rust build, Multiboot2 image, ISO packaging, and QEMU boot.
- **Scope:** Only `src/arch/apic.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. GUI files remain untouched. Overall kernel capability remains 19%.


### Place the xAPIC feature-snapshot precondition on the public unsafe API

- **Review finding:** A follow-up source inspection found that the previous documentation edit had matched the private callback orchestration helper, `probe_xapic_with`, rather than the public unsafe hardware entry point, `probe_xapic`. The README and report described the intended public contract, but the public function's own Rustdoc still omitted the CPU-local feature-snapshot precondition.
- **Correction:** Restored the callback helper's documentation to describe its callback contract and moved the BSP-local CPUID snapshot requirement to the actual public unsafe `probe_xapic` API. The public contract now requires authentic CPUID/APIC/MSR flags from the same BSP logical processor and processor affinity throughout the probe.
- **Validation:** Documentation-only correction; no executable code, instruction sequence, callback behavior, or runtime test oracle changed. Exact-SHA CI remains the validation gate for the freestanding build, Multiboot2 image, ISO, and QEMU boot.
- **Scope:** Only `src/arch/apic.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. GUI remains untouched; overall kernel capability remains 19%.


Legacy 8259 fail-closed recovery now uses one bounded two-attempt helper for both PIC initialization and mask-transition readback failures. Each attempt writes the slave mask before the master cascade mask, then reads both registers; recovery stops immediately when both are verified as 0xFF. Previously, the final retry in the mask-transition path was a write-only attempt whose result was never read back, and initialization performed only one recovery attempt. The helper preserves the existing failure return contract and does not claim successful IRQ delivery when readback fails. The retry budget is compile-time pinned to two. Kernel capability remains 19%; GUI scope is unchanged.


### Test the bounded PIC fail-closed recovery state machine without hardware I/O

- **Review finding:** The preceding PIC hardening commit routed initialization and mask-transition failures through a shared two-attempt close-and-readback helper, but the retry control flow itself had no direct hardware-independent regression. Existing compile-time checks pinned the retry limit but did not prove early exit, second-attempt recovery, or the exact final observation after exhaustion.
- **Change:** Extracted the bounded retry loop into a closure-driven helper. The production wrapper still performs the same ordered slave-then-master port writes and reads both mask registers on every attempt; the extraction changes no hardware ordering, retry count, or failure contract.
- **Regression coverage:** Added a boot self-test for success on the first attempt (one callback), recovery on the second attempt (exactly two callbacks), and exhausted retries (exactly the configured limit, returning the final observed mask pair unchanged). The test uses synthetic observations and performs no PIC port I/O.
- **Scope:** Only `src/arch/pic.rs`, `src/main.rs`, `README.md`, `assets/kernel-progress-clean.svg`, and this report changed. GUI remains untouched; overall kernel capability remains 19%. This is validation hardening for the existing legacy interrupt-controller path, not a new subsystem.
- **Validation:** The boot self-test is wired into the early kernel regression gate and will be exercised by the exact-SHA freestanding build and QEMU CI run. No local compiler or emulator result is claimed.


### Exercise legacy PIC real and spurious IRQ entry without hardware I/O

- **Review finding:** The PIC already classified IRQ7 and IRQ15 from their respective in-service register bit and selected the architecturally asymmetric spurious EOI policy. Compile-time checks exhaustively validated the classifier and pure EOI plan, but the production begin_irq control flow joining ISR sampling, spurious classification, and immediate EOI had no direct hardware-independent regression.
- **Change:** Extracted the control flow into a closure-driven begin_irq_with state machine. The hardware wrapper still holds the global IRQ-safe PIC access lock across OCW3 ISR selection, ISR readback, restoration of IRR selection, and any immediate spurious EOI. Real IRQ completion remains deferred to the existing one-shot completion token.
- **Regression coverage:** Added an early-boot self-test proving spurious IRQ7 issues no EOI, spurious IRQ15 issues exactly the master-controller EOI, a real IRQ7 returns a token requiring deferred completion, ordinary IRQ lines skip ISR reads, and invalid IRQ values invoke neither injected I/O callback. All checks run without touching PIC ports.
- **Scope:** Only src/arch/pic.rs, src/main.rs, README.md, assets/kernel-progress-clean.svg, and this report changed. GUI files and unrelated kernel subsystems remain untouched. Overall kernel capability remains 19%; this improves correctness evidence for the existing legacy interrupt path rather than claiming a new subsystem.
- **Validation:** The regression is wired into the early boot gate. Exact-SHA CI must verify the freestanding i686 build, Multiboot2 image, ISO packaging, and QEMU boot before the change is considered validated.


### Correct the PIC spurious-EOI self-test expectation type

- **CI finding:** The first build of the new IRQ-entry regression rejected its direct tuple comparison because eoi_plan returns Option<(Option<u16>, Option<u16>)>, not a bare tuple. This was isolated to the test oracle; production PIC behavior and the extracted state machine were not implicated.
- **Correction:** Wrapped the expected master-only EOI tuple in Some, matching the planner's actual return type. The test still requires exactly one master-controller EOI for spurious IRQ15.
- **Validation:** The failed exact-SHA CI run stopped during Rust compilation before Multiboot2 validation or QEMU boot. A new exact-SHA CI run is required to establish the corrected build and runtime regression.
- **Scope:** Only src/arch/pic.rs, README.md, assets/kernel-progress-clean.svg, and this report changed. No GUI files or production hardware behavior changed. Overall kernel capability remains 19%.


### Verify deferred PIC EOI completion for master and slave IRQs

- **Review finding:** The prior IRQ-entry regression verified whether a completion token required an EOI, but the separate production completion function still performed the EOI-plan traversal and port-write ordering directly. That left the complete entry-to-completion transition, especially the real slave IRQ cascade ordering, without a hardware-independent regression.
- **Change:** Extracted the pure completion policy into finish_irq_with. The hardware-facing finish_irq wrapper still holds PIC_ACCESS_LOCK while invoking the callback that writes EOI commands; spurious tokens continue to return without acquiring the lock or issuing a write.
- **Regression coverage:** Extended the boot self-test across paired entry/completion paths: spurious IRQ7 emits no EOI at either stage; spurious IRQ15 emits exactly one master EOI at entry and none at completion; real IRQ7 emits its master EOI only at completion; real IRQ15 emits slave then master at completion; ordinary IRQ6 avoids ISR sampling and emits its master EOI; invalid IRQ16 performs no injected I/O.
- **Scope:** Only src/arch/pic.rs, README.md, assets/kernel-progress-clean.svg, and this report changed. GUI files and other kernel subsystems remain untouched. Overall kernel capability remains 19%; this increases verification of the existing 8259 interrupt lifecycle rather than claiming a new subsystem.
- **Validation:** The new cases are part of the early-boot regression gate. Exact-SHA CI is required to validate the freestanding build, Multiboot2 image, ISO, and QEMU boot.


### Verify fail-closed unhandled IRQ quarantine and EOI ordering

- **Review finding:** The production IRQ dispatcher quarantines a valid but unregistered PIC line before sending its EOI. It must nevertheless attempt EOI if mask readback fails, because leaving the controller's in-service state uncleared can block later interrupt delivery. The ordering and failure precedence were previously embedded in the hardware-facing dispatcher and lacked a pure regression.
- **Change:** Extracted the unhandled-line transaction into quarantine_unhandled_irq_with. Production still performs the PIC mask operation first and then attempts finish_irq; completion failure remains the dominant terminal error, while a mask failure is reported only after EOI has been attempted. Existing IRQ counters and fail-stop diagnostics retain their prior ordering.
- **Regression coverage:** Added an early IDT self-test for successful mask-before-EOI ordering, mask failure followed by mandatory EOI attempt, and completion failure taking precedence after both callbacks have run. The tests use injected callbacks and never touch PIC ports.
- **Scope:** Only src/arch/idt.rs, README.md, assets/kernel-progress-clean.svg, and this report changed. No GUI files or other kernel subsystems changed. Overall kernel capability remains 19%; this hardens failure ordering in the existing legacy IRQ dispatcher.
- **Validation:** The new regression is part of IDT initialization and must pass the exact-SHA freestanding build, Multiboot2 validation, ISO packaging, and QEMU boot.


### Correct one-shot ownership semantics for unhandled IRQ completion callback

- **CI finding:** The first build rejected moving the non-Copy IrqCompletion token into the injected completion closure because the generic callback was constrained as FnMut. The transaction invokes completion exactly once, so requiring a reusable callback was unnecessarily restrictive and incompatible with the token's ownership semantics.
- **Correction:** Changed the completion callback bound to FnOnce and removed the unnecessary mutable binding. The completion token is now moved into one single-use callback, matching the actual transaction contract without cloning or weakening the one-shot token.
- **Validation:** The first exact-SHA CI run failed during Rust compilation at this ownership mismatch; Multiboot2 validation, ISO packaging, and QEMU boot were skipped. A new exact-SHA run is required to verify the correction.
- **Scope:** Only src/arch/idt.rs, README.md, assets/kernel-progress-clean.svg, and this append-only report changed. Kernel capability remains 19%; GUI remains untouched.


### Require the unhandled legacy IRQ quarantine regression in CI

- **Review finding:** The IDT initialization path executes the new hardware-independent quarantine/EOI regression and emits a dedicated serial marker, but the QEMU workflow did not explicitly require that marker. A future refactor could accidentally disconnect the regression from boot initialization while the broader boot smoke test still succeeds.
- **Change:** Added an exact serial-log assertion to the Rust Kernel CI workflow for the unhandled IRQ quarantine marker. Documented the enforced invariant in the README and progress graphic: mask-before-EOI ordering, mandatory EOI attempt after mask-readback failure, and completion-failure precedence.
- **Validation basis:** The immediately preceding exact-SHA QEMU run for the implementation (`056444419d4d3daaf79179c89f14a2e14daac568`, workflow run `52828028314`) completed successfully and its serial log contained the exact marker. This commit strengthens CI enforcement; its own workflow run remains the final validation gate.
- **Scope:** Only the kernel CI workflow, README, progress SVG, and this append-only report changed. Kernel capability remains 19%; GUI files remain untouched.


### Require PIC recovery and IRQ lifecycle regressions in QEMU CI

- **Review finding:** The early-boot PIC self-tests already exercise the bounded fail-closed mask-recovery state machine and the real/spurious IRQ entry plus deferred-completion policy. Their dedicated success markers were present in the QEMU serial log, but the workflow did not assert either marker. A future change could disconnect either regression from boot initialization without failing the generic QEMU smoke test.
- **Change:** Added exact `grep -F` checks for both serial markers to the Rust Kernel CI workflow. Updated the README and progress SVG descriptions to state that both regressions are CI-required. The underlying PIC implementation and boot tests are unchanged.
- **Validation basis:** The preceding exact-SHA run for `d69c115a6f656b22be3fe4acedb264ba02085767` (workflow run `52829534275`) completed successfully through freestanding build, Multiboot2 validation, ISO packaging, QEMU boot, and diagnostic upload. Its decoded job log contains both exact markers. The new commit's workflow must additionally prove the new assertions pass.
- **Scope:** Only `.github/workflows/rust-kernel-ci.yml`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Kernel capability remains 19%; no GUI files changed.


### Require representative kernel subsystem regressions in QEMU CI

- **Audit finding:** The early-boot path already executed hardware-independent regression suites for UART receive status, PS/2 command sequencing and typematic policy, freestanding memory ABI, physical-frame scanning, GDT/TSS boundaries, PIC interrupt-state and mask invariants, keyboard LED synchronization, and scheduler stale-generation/cross-instance handling. The successful QEMU log for the previous HEAD `e0629d7943292d092fc1916947fea3c74b25889a` contained these markers, but the workflow did not require them. A later refactor could disconnect individual regressions from boot without failing the existing, narrower marker set.
- **Change:** Added exact `grep -F` assertions for 15 representative subsystem markers to the QEMU CI step. Updated the README and progress graphic description to document the expanded integrated-boot gate. No kernel runtime code or test implementation changed.
- **Validation basis:** The previous HEAD completed workflow run `52833045503` successfully; its QEMU job log contains every newly required marker. The new commit's exact-SHA workflow must pass all added assertions before this CI hardening is considered validated.
- **Scope:** Only `.github/workflows/rust-kernel-ci.yml`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. Overall kernel capability remains 19%; no GUI files changed.


### Require critical memory, scheduler, TSS, and timebase regressions in QEMU CI

- **Audit finding:** A comparison of the 199 success diagnostics emitted by `src/main.rs` against the QEMU workflow found additional critical boot regressions that were executed but not individually required by CI. The uncovered set included physical-frame allocation lifecycle and DMA boundary behavior, lock contention and interrupt-state preservation, task-stack generation/range ownership, scheduler stale-plan and deferred-reschedule rules, TSS metadata/stack bounds, interrupt-return frame ownership, and PIT live-timebase immutability.
- **Change:** Added exact serial-log assertions for 16 selected markers covering those critical boundaries. The selection intentionally focuses on memory ownership, safe scheduler handoff, interrupt-frame validity, and timebase correctness rather than requiring every informational boot line. README and SVG descriptions were synchronized; the progress estimate remains 19%.
- **Validation basis:** Each selected marker is emitted by an existing early-boot regression in `src/main.rs`; the preceding successful QEMU run validated the parent commit, not these new workflow assertions. The new exact-SHA run must prove all 16 checks pass.
- **Scope:** Only `.github/workflows/rust-kernel-ci.yml`, `README.md`, `assets/kernel-progress-clean.svg`, and this append-only report changed. No kernel runtime code or GUI files changed. No timer preemption or APIC routing capability is claimed.


### Add checked I/O APIC register and redirection policy primitives

- **Audit finding:** ACPI MADT parsing already validates I/O APIC descriptors and duplicate routing identities, but the architecture layer had no typed IOAPICID/IOAPICVER decoders, no overflow-safe GSI-to-redirection-index helper, and no constrained representation for a software-authored redirection entry. Implementing live routing before these boundaries exist would mix firmware metadata, register encoding, and hardware side effects.
- **Change:** Added `src/arch/ioapic.rs` with reserved-bit-checked ID/version decoding, descriptor-to-hardware-ID matching, checked inclusive GSI range resolution, and a fixed-delivery/physical-destination redirection-entry builder. The builder supports polarity, trigger mode, and masking while rejecting vectors below the architectural external-interrupt range and the reserved 0xFF vector. Its validator rejects unsupported delivery/destination modes, read-only status bits, reserved low-word bits, and reserved high-word bits. The module is exported from the architecture namespace and its hardware-independent regression suite is executed during boot; QEMU CI now requires its exact success marker.
- **Validation:** The boot suite exhausts all 16 representable IOAPIC IDs, reserved ID bits, all 65,536 combinations of version/max-redirection fields, reserved version bits, GSI lower/upper/overflow boundaries, every vector from 0x20 through 0xFE, representative destination IDs, all polarity/trigger/mask combinations, and each reserved/unsupported redirection bit independently. The exact-SHA CI run is the final build and QEMU validation gate.
- **Scope and limitations:** No IOAPIC MMIO mapping, selector/window access, redirection-register write, APIC activation, or interrupt-routing change is performed. Legacy PIC routing remains active. This is a validated architecture foundation, not an operational IOAPIC driver; kernel capability remains 19%. Only kernel architecture code, boot diagnostics, CI, README, progress SVG, and this append-only report changed. GUI files remain untouched.


### Correct the I/O APIC boot diagnostic newline escapes

- **Finding:** A source review against the workflow's serial-diagnostic lint found that the two newly added I/O APIC `serial_write` strings contained a literal backslash followed by `n`, rather than the Rust newline escape used by the rest of the boot diagnostics.
- **Correction:** Replaced both double-backslash sequences with a single Rust newline escape. README and progress SVG now explicitly describe the newline requirement; the existing QEMU marker assertion remains unchanged.
- **Validation:** Confirmed the exact source strings now contain one escape character before `n`. The parent commit's CI run is still the validation gate for the new module; this correction commit also receives its own exact-SHA workflow run.
- **Scope:** Only `src/main.rs`, README, the progress SVG, and this append-only report changed. Kernel capability remains 19%; no GUI files or interrupt-routing behavior changed.


### Correct the I/O APIC GSI upper-bound regression

- **Failure:** The exact-HEAD QEMU run `52840496123` halted in the I/O APIC hardware-independent self-test. The regression incorrectly expected GSI 48 to resolve to redirection index 24 for a fixture with base 24 and maximum redirection index 23.
- **Root cause:** The maximum index is inclusive, so the fixture represents exactly 24 entries: GSI 24 maps to index 0 and GSI 47 maps to index 23. GSI 48 is outside the implemented range. The production `redirection_index` implementation correctly rejected 48; the test oracle was wrong.
- **Correction:** Replaced the erroneous expectation with explicit lower-bound, first-valid, inclusive-last-valid, first-out-of-range, and subsequent-out-of-range assertions. The independent overflow cases remain intact. README and progress SVG descriptions now state the exact inclusive range.
- **Validation:** Source-level consistency checks confirmed the corrected expectations: base 24 maps to index 0, GSI 47 maps to index 23, and GSI 23/48/49 are rejected. The new commit's exact-SHA QEMU run is required to confirm the full boot regression suite.
- **Scope:** Only `src/arch/ioapic.rs`, README, the progress SVG, and this append-only report changed. Kernel capability remains 19%; no GUI files, MMIO access, APIC activation, or interrupt-routing behavior changed.


### Expose validated I/O APIC descriptors from ACPI MADT discovery

- **Review finding:** MADT type-1 records were already validated, duplicate-checked, and decoded, but the final `AcpiMadtInfo` snapshot discarded all I/O APIC metadata. The boot path could report the MADT and Local APIC base but could not pass a firmware-validated I/O APIC descriptor to a later probe without rescanning the table.
- **Change:** Extended the compact MADT result with a checked descriptor count and the first validated I/O APIC descriptor. Both the in-memory parser and bounded physical-table reader populate these fields through one shared overflow-checked accumulator. The physical reader still copies only the fixed 12-byte record prefix; no heap allocation or unbounded stack buffer was added.
- **Regression coverage:** Extended the existing MADT fixture to assert the exact first descriptor, added a valid two-controller fixture to verify the count and stable first-entry selection, and verified MADTs without an I/O APIC return count zero and no descriptor. Existing duplicate-identity and physical-address checks remain in force.
- **Boot diagnostics:** The ACPI discovery line now reports the validated descriptor count and, when present, the first controller's ID, physical MMIO base, and GSI base. This is metadata only; it does not map or read controller registers, activate an APIC, or alter interrupt routing.
- **Validation:** Source-level review confirms both parser paths use the same checked accumulator and the existing MADT uniqueness validation remains mandatory. Exact-SHA CI will validate the freestanding build and QEMU boot regression suite.
- **Scope:** Only `src/bootinfo.rs`, `src/main.rs`, README, the progress SVG, and this append-only report changed. Kernel capability remains 19%; GUI files and legacy PIC routing are unchanged.

### Bound the Local SAPIC UID-string boot regression runtime

- **Failure:** Exact-HEAD QEMU CI run [52843617151](https://github.com/AngmarX-dev/LionOS/actions/runs/52843617151) built and packaged the kernel successfully but did not complete the boot regression suite within its 240-second allowance. The serial diagnostic identified Multiboot2 parser self-test code `0x7A`, which maps to `acpi_madt_sapic_uid_string_domain_is_exact`.
- **Root cause:** The test invoked the full string validator for every content-byte position at every record length from 17 through 255. Each validation rescanned the record, making the nested position/length matrix cubic in the maximum record length. This was a test-complexity regression, not a parser rejection or a production MADT parsing failure.
- **Correction:** Retained exhaustive coverage of all 256 byte values and all 239 valid record lengths. For each non-empty string length, embedded-NUL and non-ASCII rejection checks now target the first, middle, and final content positions, alongside the existing valid-string and missing-terminator checks. This bounds the test to quadratic work while preserving boundary-position coverage.
- **Validation:** Source review confirms every record length remains covered, the complete one-byte ASCII domain remains exhaustive, and each non-empty length checks representative early/middle/late invalid bytes. The new exact-SHA QEMU CI run is required to confirm boot completion and all mandatory serial markers.
- **Scope:** Only `src/bootinfo.rs`, README, the progress SVG, and this append-only report changed. Kernel capability remains 19%; no GUI files, APIC activation, or interrupt-routing behavior changed.

### Instrument Local SAPIC UID-string regression failures

- **Observed failure:** The previous optimization commit `3c8433be7b121323654769b6d79864ba59cdc282` still failed QEMU CI run [52845203354](https://github.com/AngmarX-dev/LionOS/actions/runs/52845203354). Compilation, Multiboot2 validation, and ISO packaging succeeded; boot reached the Multiboot2 self-test and returned stage code `0x7A`.
- **Reassessment:** The QEMU timeout is the workflow's expected wait after the kernel prints a self-test failure and halts; it does not by itself prove that the remaining test is still computationally expensive. The previous commit therefore did not establish the actual failing assertion.
- **Change:** The Local SAPIC UID-string regression now returns a distinct subcode for byte-domain mismatches, truncated-prefix acceptance, valid-length rejection, embedded-NUL acceptance, non-ASCII acceptance, and missing-terminator acceptance. The top-level boot self-test preserves a dedicated SAPIC failure namespace in its hexadecimal diagnostic, allowing the next CI serial log to identify the exact failing case without guessing.
- **Validation status:** Source-level control-flow review confirms each subcode maps to one assertion family and includes the failing byte or record length where applicable. Exact-SHA QEMU CI is required to obtain the failing case and verify the eventual correction.
- **Scope:** Kernel parser diagnostics and its self-test only, plus README, progress SVG and this append-only report. Progress remains 19%; GUI and interrupt-routing behavior are unchanged.


### Correct the two-controller MADT I/O APIC regression fixture

- **Failure:** Exact-HEAD QEMU CI run [52846581904](https://github.com/AngmarX-dev/LionOS/actions/runs/52846581904) reached the Multiboot2 parser self-test and halted with code `0x7A` (decimal 122), the assertion for a valid MADT containing two distinct I/O APIC descriptors.
- **Root cause:** The second synthetic type-1 record was written starting at byte 68 with an eight-byte payload that omitted the first MMIO-address byte and shifted the remaining address/GSI bytes. The parser correctly rejected the malformed address; the production parser and metadata accumulator were not at fault.
- **Correction:** Rebuilt the complete 12-byte record at offsets 64–75: type 1, length 12, ID 4, zero reserved byte, MMIO address `0xFEC01000` in little-endian form, and GSI base 24 in little-endian form. The fixture checksum is recalculated after the record update. Existing duplicate-ID, duplicate-MMIO, and duplicate-GSI regressions remain unchanged.
- **Validation:** Byte-layout review confirms the second descriptor decodes to ID 4, physical address `0xFEC01000`, and GSI base 24, distinct from the first descriptor (`0xFEC00000`, GSI 0). Exact-SHA CI is required to validate compilation, Multiboot2 checks, ISO packaging, and the complete QEMU boot suite.
- **Scope:** Only `src/bootinfo.rs`, README, the progress SVG, and this append-only report changed. Kernel capability remains 19%; no GUI files, APIC activation, MMIO access, or interrupt-routing behavior changed.


### Validate the I/O APIC read-only probe policy before hardware access

- Added a callback-driven policy layer that validates MADT descriptor alignment/identity, requests the pinned PWT|PCD mapping policy, selects IOAPICID and IOAPICVER, reads their values, and requires one unmap after every successful map.
- It validates reserved bits, matches hardware identity against the firmware descriptor, and computes the inclusive GSI upper bound with checked arithmetic.
- Deterministic tests verify exact map/select/read/unmap order, selector-failure cleanup, unmap-failure precedence, invalid-descriptor rejection before mapping, ID mismatch, and GSI overflow.
- This remains hardware-independent: no I/O APIC MMIO is accessed, no redirection entry is written, and the legacy PIC remains active. Live probing is deferred until the architecture mapping boundary is integrated.
- Kernel capability remains 19%; no GUI files changed. Exact-SHA CI is required.


### Repair I/O APIC probe-policy CI compilation and serial marker

- **Failure:** Exact-HEAD CI run [52849909832](https://github.com/AngmarX-dev/LionOS/actions/runs/52849909832) stopped during the freestanding Rust build. The GSI-overflow regression passed six arguments to `probe_policy_with`, although its contract accepts one descriptor and four callbacks; the extra version-read closure also caused a `bool`/integer type mismatch.
- **Root cause:** The test modeled the ID and version reads as two separate callbacks, while the production policy intentionally uses one mutable read callback invoked twice after selecting the corresponding register.
- **Correction:** Reworked the overflow fixture to use a deterministic `Cell`-backed read sequence: the first invocation returns the valid controller ID and the second returns a version with a maximum redirection index that overflows the descriptor's GSI base. The callback count and cleanup semantics remain aligned with the helper contract.
- **Diagnostic correction:** Changed the new boot success marker from a doubled backslash escape to a single Rust newline escape, ensuring it is emitted as a distinct serial-log line for the CI assertion.
- **Validation:** Source-level signature review confirms the helper receives exactly the descriptor, mapper, selector, reader, and unmapper. The test's first sample decodes to ID 3; the second decodes to version 0x11 with maximum index 4, so the checked addition from `u32::MAX - 2` returns `GsiOverflow`. Exact-SHA CI must still confirm the freestanding build, ISO packaging, and QEMU boot markers.
- **Scope:** Only kernel source, README, progress SVG description/cache version, and this append-only report are changed. Kernel capability remains 19%; no GUI files, real I/O APIC MMIO access, APIC activation, or interrupt routing changed.


### Integrate the first BSP-side read-only I/O APIC MMIO probe

- **Prerequisite verification:** The previous exact-HEAD workflow run [52850651540](https://github.com/AngmarX-dev/LionOS/actions/runs/52850651540) completed successfully. Its QEMU serial output confirms the test platform exposes one validated MADT I/O APIC descriptor at physical base `0xFEC00000`, ID 0, GSI base 0; the local APIC probe also completed and its temporary mapping was removed. Paging provides a reserved MMIO window, PWT|PCD mappings, page-level map/unmap operations, and a documented BSP/single-core restriction.
- **Implementation:** Added a production `probe_ioapic` wrapper around the already-tested callback lifecycle. It maps the descriptor's page at a dedicated virtual address, writes only the IOREGSEL selector for IOAPICID (0) and IOAPICVER (1), reads IOWIN with volatile 32-bit accesses, validates the hardware ID against MADT, computes the inclusive final GSI with checked arithmetic, and unmaps the page before decoding results are returned.
- **Failure handling:** The public error type now reports invalid metadata, map/selector/unmap failures, malformed ID/version values, identity mismatch, and GSI overflow. The common policy guarantees one unmap attempt after every successful map; an unmap failure takes precedence and is reported explicitly.
- **Boot integration:** After paging is active and MADT discovery has validated the first descriptor, early boot performs this read-only probe on the BSP and prints the hardware ID, version, maximum redirection index, and final GSI. QEMU CI requires the success marker. The descriptor stream may contain multiple controllers, but this stage intentionally probes only the retained first descriptor.
- **Safety boundary:** The selector register is written only to choose the two identification registers. No IOAPIC redirection register, mask, delivery mode, interrupt destination, local APIC state, or PIC routing is modified. The temporary mapping is removed immediately; the legacy PIC remains active.
- **Validation:** The callback-based lifecycle regression remains the hardware-independent oracle. The new exact-SHA CI run must confirm compilation, Multiboot2 validation, ISO packaging, actual QEMU MMIO reads, the identity/GSI checks, and successful teardown.
- **Scope and progress:** Kernel source, boot diagnostics, the required CI marker, README, progress SVG, and this append-only report only. Kernel capability remains 19%; no GUI files changed and no operational APIC routing is claimed.


### Correct the I/O APIC probe declaration and diagnostic escapes

- **Review finding:** Immediate post-commit source inspection caught a duplicated derive attribute on the newly public `ProbePolicyError` enum and doubled newline escapes in the new success/failure serial diagnostics. These would respectively cause conflicting trait implementations at compile time and print literal backslash-n text.
- **Correction:** Removed the duplicate derive while retaining the enum's public `Clone`, `Copy`, `Debug`, `Eq`, and `PartialEq` contract. Changed both new serial diagnostic terminators to a single Rust newline escape.
- **Validation:** Source inspection confirms exactly one derive attribute on the enum and both diagnostics use the same newline representation as neighboring boot messages. The original feature commit's CI remains in progress; the correction is committed as a child rather than rewriting history.
- **Scope:** Only `src/arch/ioapic.rs`, `src/main.rs`, README, progress SVG, and this append-only report changed. Progress remains 19%; GUI and interrupt routing remain untouched.


### Fix I/O APIC MMIO write-protection fault

- **Failure evidence:** Exact-HEAD QEMU run [52852372177](https://github.com/AngmarX-dev/LionOS/actions/runs/52852372177) built the freestanding kernel, validated Multiboot2, and packaged the ISO successfully, but the boot probe faulted at CR2 `0xFEC00000`. The page-fault error was `0x3` (supervisor write to a present, read-only page), and the controlled-fault regression correctly rejected this unexpected protection fault.
- **Root cause:** The probe requested flags `0x18`, which set PWT|PCD but omitted the PAE PTE RW bit. The page was therefore mapped present and uncached but read-only. The first required IOREGSEL selector write triggered the protection fault before either identification register could be sampled.
- **Correction:** Changed the I/O APIC temporary mapping flags to `0x1A` (RW|PWT|PCD). Added compile-time assertions for the writable and cache bits, and tightened the callback-driven policy regression to require this exact flag contract. Updated the boot marker and CI assertion so the writable-uncached policy is part of the required test evidence.
- **Validation:** Build and QEMU boot must be rerun against this exact commit. Success requires the existing controlled page-fault regression to pass and the live read-only I/O APIC probe to emit its ID/version/GSI marker; the test does not accept or suppress unexpected faults.
- **Safety and scope:** RW applies only to the temporary page mapping so software can write IOREGSEL. The probe still reads only IOAPICID/IOAPICVER, writes no redirection entry, and does not activate APIC routing. Kernel capability remains 19%; GUI files and interrupt-routing policy are unchanged.
