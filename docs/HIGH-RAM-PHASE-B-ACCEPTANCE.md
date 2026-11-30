# High-RAM Phase B: Process and SMP Acceptance Gates

This document records the remaining validation gates for High-RAM support. It is a test plan, not a claim that these capabilities are implemented.

## Current implementation boundary

- High-page process fork/COW integration is BSP-only.
- AP-side high-page COW and cross-CPU TLB shootdown are not enabled.
- Process page-directory/page-table storage remains allocated from the low identity-mapped region.
- A dedicated end-to-end process-level High-RAM fork/COW regression is still outstanding.
- Physical hardware validation remains deferred.

Keep these restrictions visible until the corresponding acceptance tests pass.

## Low-page runtime reservation concurrency regression

The host allocator suite races two pthread workers performing repeated page retain/release operations against a runtime reservation of the same low physical page. The test runs after an earlier case has already reserved the first low page, so it deliberately uses the next available page. The acceptance condition is independent of lock acquisition order: the newly reserved page must end with zero references, remain unavailable to subsequent allocation, and leave the exact free-page inventory unchanged from the expected one-page reservation delta. After verifying the race, the test rebuilds the standard fixture and reapplies the earlier first-page reservation, restoring the exact allocator state expected by subsequent regressions. The initial version incorrectly assumed the first page was still free and failed its own fixture check; this is corrected.

The test covers the allocator's serialized ownership transition; it does not claim lock-free operation or replace physical-hardware testing. Intel's System Programming Guide documents the paging structures and physical page-frame model used by the kernel's memory-management path.

Official reference: Intel, *Intel 64 and IA-32 Architectures Software Developer's Manual*, Volume 3A, memory management and paging structures. https://www.intel.com/content/www/us/en/developer/articles/technical/intel-sdm.html

## Dedicated process-level High-RAM fork/COW test

- [ ] Start a user process with at least two user pages backed by physical frames above 4 GiB.
- [ ] Fork it and verify that parent and child mappings refer to the expected shared high frames.
- [ ] Verify both address spaces have the expected read-only/COW PTE state.
- [ ] Write to a child page and verify the child receives a private frame while the parent mapping and contents remain unchanged.
- [ ] Repeat from the parent and verify symmetric isolation.
- [ ] Exercise partial fork failure and verify rollback restores parent permissions and releases every child pin exactly once.
- [ ] Exit and reap both processes; verify high-frame ownership and allocator accounting return to baseline.

A paging-level PTE self-test or a host usercopy test does not satisfy this process-level acceptance gate.

### Fork rollback primitive regression (implemented; not process-level acceptance)

The boot-time `process_fork_rollback_selftest` creates two high-backed user mappings, marks only the first parent PTE COW to model a mid-loop fork failure, invokes the same rollback helper used by `process_fork_current`, and verifies that the changed mapping returns to writable/non-COW while the untouched mapping remains writable. It also checks that both physical frames remain owned until address-space teardown and that the high-page free count returns exactly to baseline. This validates the rollback primitive and partial-mutation bookkeeping; it does not yet inject a failure through the complete VFS/pipe/process-slot fork lifecycle.

### Paging-level multi-page regression (implemented; not process-level acceptance)

The boot-time `paging_high_user_cow_selftest` now maps two independently allocated high physical pages into separate parent/child address spaces. It checks read-only COW state for both mappings, resolves both child pages, checks private backing and contents, resolves both parent pages, verifies symmetric isolation, and requires high-memory free-page accounting to return to its initial value after address-space teardown. This strengthens the paging-level regression but does not satisfy the process-level checklist above: it does not call `process_fork_current`, exercise process-slot creation/reaping, or force a partial process-fork failure.

### Fork bookkeeping transaction

`process_fork_current` derives each child mapping from the authoritative parent PTE. It must not rewrite the parent's `user_high_pages` bookkeeping while the child address space is still being assembled: a later mapping, COW-publication, VFS, pipe, or READY-publication failure can abort the fork. The parent metadata is updated by the actual COW fault path when a high-backed page is resolved; fork setup therefore leaves it untouched. Child high-page ownership remains recorded on the child process after slot creation, while PTE pins remain the source of truth for address-space teardown.

### AP probe interruptible-wait validation

The AP lifecycle probe treats each `sti; hlt` as an interruptible wait, not as proof that its target event occurred. Intel's instruction reference specifies that an enabled interrupt resumes execution after HLT. The probe therefore rechecks the protected wait metadata after every wake and continues waiting until the intended channel wake is published; its timeout stage similarly loops until the timeout result is consumed. This prevents unrelated reschedule/TLB IPIs from being mistaken for the probe wake or timer expiry.

Official reference: Intel, *Intel 64 and IA-32 Architectures Software Developer's Manual*, Volume 2, HLT instruction. https://cdrdv2-public.intel.com/874240/325462-090-sdm-vol-1-2abcd-3abcd-4.pdf

### AP probe stop ownership validation

The AP-local lifecycle probe stops itself only while its context is current and `PROCESS_RUNNING`. Because kernel probe threads are excluded from work stealing, the executing CPU is authoritative for ownership. Under `process_lock`, the stop helper rejects duplicate installation on another CPU, repairs stale `cpu_owner` metadata, and checks the `RUNNING -> STOPPED` transition result before publishing reschedule state. This keeps the test from reporting a false lifecycle failure due to stale owner bookkeeping while preserving the single-CPU execution invariant.

## AP-side COW and TLB shootdown

Intel SDM Volume 3A, section 5.10.5, explains that paging-structure changes may leave translations cached on logical processors other than the one changing the entry. It identifies memory-based synchronization and/or interprocessor interrupts (IPIs) as mechanisms for propagating invalidations.

Before enabling AP-side COW:

- [ ] Define address-space CPU membership and a race-safe snapshot/coordination protocol.
- [ ] Publish PTE changes with the required memory ordering before remote invalidation requests.
- [ ] Notify every logical processor that may retain translations derived from the modified paging structures.
- [ ] Require each target CPU to perform the appropriate invalidation and acknowledge completion.
- [ ] Do not release or reuse the old physical frame until all required acknowledgements have completed.
- [ ] Define behavior for CPUs entering or leaving an address space while a shootdown is in flight.
- [ ] Add deterministic SMP tests for simultaneous write faults, stale translations, delayed acknowledgements, and CPU-membership races.
- [ ] Keep the feature BSP-only if any of these guarantees are missing.

## Source audit: existing kernel TLB shootdown is not user-address-space shootdown

The current `src/paging.c` implementation has a kernel-mapping shootdown transaction with one shared address, page count, and acknowledgement counter. Its callers are kernel mapping operations, and the mapping API is BSP-restricted and serialized by the kernel mapping lock. The IPI handler invalidates the supplied virtual range and increments the shared acknowledgement count.

This is useful for the kernel-wide MMIO mapping path, but it is not yet a general process-address-space shootdown protocol:

- It does not track which CPUs currently use a particular process address space.
- It does not snapshot or synchronize per-address-space CPU membership during a fork/COW transition.
- Its single shared transaction state must not be treated as a queue for overlapping independent address-space shootdowns.
- The current process high-page fork/COW path remains BSP-only; the existing kernel mapping IPI path does not remove that restriction.

Required follow-up before reusing or generalizing this mechanism:

- [ ] Introduce explicit per-address-space active-CPU membership with race-safe entry/exit and CR3-switch ordering.
- [ ] Define a serialized or uniquely identified shootdown request so acknowledgements cannot be attributed to a different request.
- [ ] Make target selection cover every CPU that could retain translations, including CPUs whose APIC IDs are not representable by the current xAPIC-only path, or reject unsupported configurations explicitly.
- [ ] Add deterministic tests for concurrent requests, delayed IPI handling, address-space switches during shootdown, and acknowledgement accounting.
- [ ] Keep process high-page COW restricted to the BSP until these tests and the frame-reuse ordering checks pass.

This audit does not claim the existing kernel mapping shootdown is broken; it distinguishes its current kernel-wide use from the stronger process-scoped protocol required for SMP COW.

## High-memory page-table backing

- [ ] Specify how page-table pages above 4 GiB are mapped for kernel access.
- [ ] Define ownership, pinning, teardown, and rollback for each paging-structure level.
- [ ] Ensure all page-table walkers handle the full physical-address width without truncation.
- [ ] Prove temporary mappings cannot alias or outlive the owning address space.
- [ ] Add allocation-failure, concurrent-walker, and address-space teardown tests before enabling high-backed page tables.

## Source audit: process fork integration

The current `process_fork_current` path queries each parent user mapping through the 64-bit physical lookup, uses the high-page mapping API for high frames, marks writable mappings COW, and records which parent mappings were changed so the failure path can restore their original flags. The rollback helper is also called after post-slot VFS cloning, pipe cloning, and READY-publication failures, but only after the child is reaped and its address-space pins are released. Child address-space destruction is responsible for releasing installed high-page mapping pins. The normal userland `cow_test.elf` exercises fork, write isolation, nested fork, wait/reap, and allocation pressure, but its user pages are not deliberately provisioned from high physical memory. Therefore it is not evidence for the dedicated High-RAM process acceptance test above.

The missing test needs a kernel-controlled fixture or test-only provisioning path that installs multiple high-backed pages into a real user process without adding a general-purpose user syscall. It must also be able to force a failure after at least one child high mapping is installed, so rollback and pin accounting are observed rather than inferred from code inspection.

## CI enforcement

The dedicated 512 MiB QEMU boot is the required High-RAM validation environment.
The test runner must require all of these markers from that exact boot:
- `HIGH-USER-PAGING-SELFTEST-OK`
- `HIGH-USER-COW-SELFTEST-OK`
- `FORK-ROLLBACK-SELFTEST-OK`

A generic High-Memory marker is not a substitute for these gates. Explicit
checks ensure a low-memory `SKIP-NO-RAM` boot cannot satisfy Phase B validation.

The High-User-COW resolver tolerates processor-managed Accessed/Dirty flag
updates while retaining compare-and-exchange protection against concurrent
software PTE changes. Intel SDM Volume 3, section 4.8, specifies that processors
set these flags during translation and writes. The implementation change was
validated on commit `2645147a09666c2757186cff9eddd683b78c40a7`; its dedicated
512 MiB QEMU boot emitted all three markers above. The broader process-level
High-RAM fork/COW acceptance gate remains open.

## Validation status

- [x] Existing paging-level high-page COW and ownership tests are documented in the project README.
- [x] Boot paging-level COW regression covers two distinct high-backed user pages, bidirectional data isolation, repeated-fault rejection, and exact allocator accounting.
- [x] Boot process rollback-primitive regression covers partial parent COW mutation, selective restoration, and exact high-page allocator accounting.
- [x] Existing host usercopy tests cover high-backed single-page and cross-page validation/COW cases.
- [ ] Host pthread regression for concurrent low-page reference updates and runtime reservation (fixture corrected; exact-commit CI pending).\n- [ ] Dedicated process-level High-RAM fork/COW regression.
- [ ] AP-side TLB shootdown implementation and SMP regression suite.
- [ ] High-memory page-table backing and lifecycle tests.
- [ ] Physical hardware validation.

## Official reference

Intel, *Intel 64 and IA-32 Architectures Software Developer's Manual*, Volume 3A, section 5.10.5, “Propagation of Paging-Structure Changes to Multiple Processors.” The section describes the need to account for cached translations on other logical processors and outlines synchronization/IPI-based shootdown approaches.

- Manual landing page: https://www.intel.com/content/www/us/en/developer/articles/technical/intel-sdm.html
- Volume 3A PDF: https://cdrdv2-public.intel.com/843856/253668-sdm-vol-3a-dec-24.pdf

No Ubuntu or other operating-system implementation code is imported by this document.


### CI resource classification

The high-RAM user-PTE and COW boot self-tests distinguish unavailable high RAM (return code 1) from failure to allocate the required low-memory PAE address-space structures (return code 2). The latter is reported as an explicit resource skip, not as a passing test. The corresponding Phase B acceptance items remain unchecked until the tests execute successfully on a configuration with sufficient low paging-structure memory.


### AP run-queue lifecycle failure diagnostics

The AP lifecycle probe now records the first failure site in an atomic reason field and emits `LIONOS:SMP-AP-PROBE-FAULT-REASON` before the lifecycle failure marker. This distinguishes worker-side wake/timeout/ownership failures from BSP-side STOP/CONTINUE, queue-validation, and probe-reaping failures in the multi-vCPU QEMU matrix. The reason is diagnostic metadata only; it does not relax acceptance criteria. Exact-commit CI is required to identify and validate the next corrective change.
