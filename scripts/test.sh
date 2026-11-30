#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

# Keep the full boot and expanded userland integration suite observable in CI.
TIMEOUT_SECONDS="${LIONOS_TEST_TIMEOUT:-60}"
QEMU_MEMORY="${LIONOS_TEST_MEMORY:-128M}"

GUI_QEMU_PID=0
GUI_MONITOR_SOCKET=""

cleanup_gui() {
    if [ "$GUI_QEMU_PID" -ne 0 ] && kill -0 "$GUI_QEMU_PID" 2>/dev/null; then
        kill "$GUI_QEMU_PID" 2>/dev/null || true
        wait "$GUI_QEMU_PID" 2>/dev/null || true
    fi
    GUI_QEMU_PID=0

    if [ -n "$GUI_MONITOR_SOCKET" ]; then
        rm -f "$GUI_MONITOR_SOCKET"
    fi
    GUI_MONITOR_SOCKET=""
}

trap cleanup_gui EXIT

run_qemu() {
    local log_file="$1"
    local cpu_model="${2:-}"
    local cpu_count="${3:-2}"
    local timeout_seconds="${4:-$TIMEOUT_SECONDS}"
    local -a cpu_args=()
    local trace_flags="${QEMU_TRACE_FLAGS:-cpu_reset,guest_errors}"
    if [ -n "$cpu_model" ]; then cpu_args=(-cpu "$cpu_model"); fi
    set +e
    rm -f "$log_file"
    timeout "${timeout_seconds}s" qemu-system-i386 -no-reboot "${cpu_args[@]}" \
        -smp "$cpu_count" \
        -cdrom build/lionos.iso \
        -drive file=build/lionos-disk.img,format=raw,if=ide,index=0 \
        -drive file=build/ext2-slave-test.img,format=raw,if=ide,index=1,snapshot=on \
        -m "$QEMU_MEMORY" \
        -display none \
        -serial none \
        -debugcon "file:$log_file" \
        -global isa-debugcon.iobase=0xE9 \
        -d "$trace_flags" -D "$log_file.qemu"
    local status=$?
    set -e

    if [ -f "$log_file.qemu" ]; then
        echo "QEMU CPU/exception trace (last 120 lines):"
        tail -n 120 "$log_file.qemu" || true

        # A triple fault can make QEMU exit with status 0. Resolve the last
        # kernel-mode page-fault instruction while the unstripped ELF exists.
        fault_eip=$(sed -nE \
            's/.*v=0e .* cpl=0 .* pc=([[:xdigit:]]+).*/\1/p' \
            "$log_file.qemu" | tail -n 1)
        if [ -n "$fault_eip" ]; then
            echo "QEMU kernel page-fault instruction: 0x$fault_eip"
            addr2line -f -C -e build/lionos.bin "0x$fault_eip" || true
        fi
    fi
    if [ -f "$log_file" ]; then
        cat "$log_file"
        if grep -q 'LIONOS:RUNQUEUE-FAULT' "$log_file"; then
            echo "scheduler run-queue invariant failure detected: $log_file" >&2
            return 1
        fi
        if grep -q 'LIONOS:SMP-EXECUTION-CURRENT-STATE-FAIL' "$log_file"; then
            echo "scheduler current-context state/owner invariant failure detected: $log_file" >&2
            return 1
        fi
        if grep -q 'LIONOS:SMP-WORK-STEAL-MULTI-PROCESS-FAIL' "$log_file"; then
            echo "multi-process scheduler migration regression failed: $log_file" >&2
            return 1
        fi
        if grep -q 'LIONOS:SMP-AP-USER-FORK-WAITPID-FAIL' "$log_file"; then
            echo "AP-local user-process fork/waitpid regression failed: $log_file" >&2
            return 1
        fi
        if grep -q 'LIONOS:PANIC' "$log_file"; then
            panic_eip=$(sed -nE 's/.*LIONOS:PANIC.*eip=(0x[[:xdigit:]]+).*/\1/p' "$log_file" | head -n 1)
            if [ -n "$panic_eip" ]; then
                echo "LionOS panic symbol:"
                addr2line -f -C -e build/lionos.bin "$panic_eip" || true
            fi
        fi
    fi
    if [ "$status" -ne 124 ]; then
        echo "LionOS test: QEMU exited unexpectedly with status $status" >&2
        return 1
    fi
    if ! grep -q "LIONOS:SMP-LOCK-STRESS-OK" "$log_file"; then
        echo "SMP lock contention stress test did not pass: $log_file" >&2
        return 1
    fi
    if grep -q 'LIONOS:SMP-AP-TIMER-UNAVAILABLE' "$log_file"; then
        echo "an AP failed Local APIC timer calibration: $log_file" >&2
        return 1
    fi
    if [ "$cpu_count" -gt 1 ]; then
        expected_timer_aps=$((cpu_count - 1))
        actual_timer_aps=$(grep -c '^LIONOS:SMP-AP-TIMER-IRQ cpu=' "$log_file" || true)
        if [ "$actual_timer_aps" -ne "$expected_timer_aps" ]; then
            echo "expected $expected_timer_aps distinct AP timer IRQ markers, observed $actual_timer_aps: $log_file" >&2
            return 1
        fi
        for cpu in $(seq 1 $((cpu_count - 1))); do
            printf -v cpu_hex '%08X' "$cpu"
            if ! grep -qx "LIONOS:SMP-AP-TIMER-IRQ cpu=$cpu_hex" "$log_file"; then
                echo "missing first Local APIC timer interrupt from AP index $cpu: $log_file" >&2
                return 1
            fi
            if ! grep -Fq -- "LIONOS:SMP-AP-SCHEDULE-ENTER cpu=$cpu_hex" "$log_file"; then
                echo "AP index $cpu did not enter the production process scheduler: $log_file" >&2
                return 1
            fi
        done
        if ! grep -Fq -- "LIONOS:SMP-AP-SCHEDULE-LOCK-CONTENDED cpu=" "$log_file"; then
            echo "no AP exercised the process_lock try-lock contention path: $log_file" >&2
            return 1
        fi
        grep -q 'LIONOS:SMP-WORK-STEAL-BATCH-ATOMICITY-OK' "$log_file"
        grep -q 'LIONOS:SMP-WORK-STEAL-SINGLE-REPUBLICATION-OK' "$log_file"
        for cpu in $(seq 0 $((cpu_count - 1))); do
            irq_line=$(grep -F "LIONOS:IRQ-CPU cpu=$cpu " "$log_file" | tail -n 1 || true)
            if [ -z "$irq_line" ]; then
                echo "per-CPU interrupt statistics missing for online CPU $cpu: $log_file" >&2
                return 1
            fi
            irq_total=$(printf '%s\n' "$irq_line" | sed -n 's/.* total=\([0-9][0-9]*\) .*/\1/p')
            irq_lapic=$(printf '%s\n' "$irq_line" | sed -n 's/.* lapic=\([0-9][0-9]*\) .*/\1/p')
            if [ -z "$irq_total" ] || [ "$irq_total" -le 0 ]; then
                echo "online CPU $cpu reported no counted interrupts: $irq_line" >&2
                return 1
            fi
            if [ "$cpu" -gt 0 ] &&
               { [ -z "$irq_lapic" ] || [ "$irq_lapic" -le 0 ]; }; then
                echo "AP $cpu reported no locally-accounted LAPIC timer interrupts: $irq_line" >&2
                return 1
            fi
        done
        grep -q "LIONOS:SMP-AP-IDLE-CONTEXTS-READY" "$log_file"
        grep -q "LIONOS:SMP-AP-IDLE-ALL-ENTERED" "$log_file"
        grep -q "LIONOS:SMP-AP-RUNQUEUE-LIFECYCLE-OK" "$log_file"
        grep -q "LIONOS:SMP-AP-RUNQUEUE-WAKEUP-OK" "$log_file"
        grep -q "LIONOS:SMP-AP-RUNQUEUE-TIMEOUT-OK" "$log_file"
        grep -q "LIONOS:SMP-AP-RUNQUEUE-STOP-CONT-OK" "$log_file"
        grep -q "LIONOS:SMP-AP-RUNQUEUE-TRANSITION-FAILURE-ATOMIC-OK" "$log_file"
        grep -q "LIONOS:SMP-AP-RUNQUEUE-PRIORITY-REQUEUE-OK" "$log_file"
        grep -q "LIONOS:SMP-AP-RUNQUEUE-REAP-VALIDATION-OK" "$log_file"
        grep -q "LIONOS:SMP-EXECUTION-EXCLUSION-OK" "$log_file"
        grep -q "LIONOS:SMP-WORK-STEAL-MULTI-PROCESS-OK" "$log_file"
        grep -q "LIONOS:SMP-BUSY-CANDIDATE-ELF-READY size=" "$log_file"
        if grep -q "LIONOS:SMP-BUSY-BALANCE-ACCEPTANCE-FAIL" "$log_file"; then
            echo "production busy-destination balancing regression failed: $log_file" >&2
            return 1
        fi
        grep -q "LIONOS:SMP-BUSY-BALANCE-ACCEPTANCE-OK" "$log_file"
        busy_balance_rounds=$(grep -c '^LIONOS:SMP-BUSY-BALANCE-ROUND-OK round=' "$log_file" || true)
        if [ "$busy_balance_rounds" -ne 5 ]; then
            echo "expected 5 production busy-balance rounds, observed $busy_balance_rounds: $log_file" >&2
            return 1
        fi
        busy_balance_round_sequence=$(sed -n \
            's/^LIONOS:SMP-BUSY-BALANCE-ROUND-OK round=\([0-9A-Fa-f]*\).*/\1/p' \
            "$log_file")
        expected_busy_balance_round_sequence=$(printf '00000000\n00000001\n00000002\n00000003\n00000004')
        if [ "$busy_balance_round_sequence" != "$expected_busy_balance_round_sequence" ]; then
            echo "production busy-balance rounds were missing, duplicated, or out of order: $log_file" >&2
            return 1
        fi
        grep -q "LIONOS:SMP-BUSY-BALANCE-SUSTAINED-OK rounds=00000005" "$log_file"
        grep -q "LIONOS:SMP-BUSY-WORKERS-REAPED" "$log_file"
        grep -q "LIONOS:SMP-BUSY-DESTINATION-COVERAGE-OK" "$log_file"
        busy_destination_spread_rounds=$(grep -c '^LIONOS:SMP-BUSY-ROUND-DESTINATION-SPREAD-OK round=' "$log_file" || true)
        if [ "$busy_destination_spread_rounds" -ne 5 ]; then
            echo "expected 5 busy-destination spread markers, observed $busy_destination_spread_rounds: $log_file" >&2
            return 1
        fi
        busy_destination_spread_sequence=$(sed -n \
            's/^LIONOS:SMP-BUSY-ROUND-DESTINATION-SPREAD-OK round=\([0-9A-Fa-f]*\).*/\1/p' \
            "$log_file")
        expected_busy_destination_spread_sequence=$(printf '00000000\n00000001\n00000002\n00000003\n00000004')
        if [ "$busy_destination_spread_sequence" != "$expected_busy_destination_spread_sequence" ]; then
            echo "busy-destination spread markers were missing, duplicated, or out of order: $log_file" >&2
            return 1
        fi
        expected_busy_destinations=1
        if [ "$cpu_count" -ge 3 ]; then
            expected_busy_destinations=2
        fi
        busy_destination_spread_values=$(sed -n \
            's/^LIONOS:SMP-BUSY-ROUND-DESTINATION-SPREAD-OK round=[0-9A-Fa-f]* destinations=\([0-9A-Fa-f]*\) required=\([0-9A-Fa-f]*\)$/\1 \2/p' \
            "$log_file")
        busy_destination_spread_value_count=$(printf '%s\n' "$busy_destination_spread_values" | grep -c . || true)
        if [ "$busy_destination_spread_value_count" -ne 5 ]; then
            echo "expected five complete busy-destination spread values, observed $busy_destination_spread_value_count: $log_file" >&2
            return 1
        fi
        while read -r destinations required; do
            if [ -z "$destinations" ] || [ -z "$required" ] ||
               [ "$required" != "0000000$expected_busy_destinations" ] ||
               (( 16#$destinations < 16#$required )); then
                echo "busy-destination spread threshold was not met: destinations=$destinations required=$required expected=$expected_busy_destinations: $log_file" >&2
                return 1
            fi
        done <<< "$busy_destination_spread_values"
        migration_rounds=$(grep -c '^LIONOS:SMP-WORK-STEAL-ROUND-OK round=' "$log_file" || true)
        if [ "$migration_rounds" -ne 3 ]; then
            echo "expected 3 completed SMP migration stress rounds, observed $migration_rounds: $log_file" >&2
            return 1
        fi
        if [ "$cpu_count" -ge 3 ]; then
            grep -q "LIONOS:SMP-MULTI-STEALER-OK" "$log_file"
        fi
    fi
    if grep -q "LIONOS:SMP-AP-RUNQUEUE-LIFECYCLE-FAIL" "$log_file"; then
        echo "AP run-queue task execution self-test failed: $log_file" >&2
        return 1
    fi
}

run_gui_smoke() {
    local log_file="$1"
    GUI_MONITOR_SOCKET="build/gui-monitor.sock"
    rm -f "$log_file" "$GUI_MONITOR_SOCKET"

    qemu-system-i386 \
        -smp 2 \
        -cdrom build/lionos.iso \
        -drive file=build/lionos-disk.img,format=raw,if=ide,index=0 \
        -drive file=build/ext2-slave-test.img,format=raw,if=ide,index=1,snapshot=on \
        -m "$QEMU_MEMORY" \
        -display none \
        -serial none \
        -debugcon "file:$log_file" \
        -global isa-debugcon.iobase=0xE9 \
        -monitor "unix:$GUI_MONITOR_SOCKET,server=on,wait=off" \
        >/dev/null 2>&1 &
    GUI_QEMU_PID=$!

    # The kernel deliberately holds the hardware report for ten seconds
    # before entering the desktop. Allow that pause plus slow CI startup.
    for _ in $(seq 1 250); do
        if [ -f "$log_file" ] && grep -q 'LIONOS:GUI-READY' "$log_file"; then
            break
        fi
        sleep 0.1
    done

    grep -q 'LIONOS:READY' "$log_file"
    grep -q 'LIONOS:IOAPIC-ISA-ROUTES-ACTIVE' "$log_file"
    grep -q 'LIONOS:SMP-LOCK-STRESS-OK' "$log_file"
    grep -q 'LIONOS:SMP-AP-IDLE-CONTEXTS-READY' "$log_file"
    grep -q 'LIONOS:SMP-AP-IDLE-ALL-ENTERED' "$log_file"
    grep -q 'LIONOS:SMP-AP-RUNQUEUE-LIFECYCLE-OK' "$log_file"
    grep -q 'LIONOS:SMP-AP-RUNQUEUE-WAKEUP-OK' "$log_file"
    grep -q 'LIONOS:SMP-AP-RUNQUEUE-TIMEOUT-OK' "$log_file"
    grep -q 'LIONOS:SMP-AP-RUNQUEUE-STOP-CONT-OK' "$log_file"
    grep -q 'LIONOS:SMP-AP-RUNQUEUE-TRANSITION-FAILURE-ATOMIC-OK' "$log_file"
    grep -q 'LIONOS:SMP-AP-RUNQUEUE-PRIORITY-REQUEUE-OK' "$log_file"
    grep -q 'LIONOS:SMP-AP-RUNQUEUE-REAP-VALIDATION-OK' "$log_file"
    grep -q 'LIONOS:GUI-ENTER' "$log_file"
    grep -q 'LIONOS:GUI-READY' "$log_file"
    grep -q 'LIONOS:FRAMEBUFFER-ARGB-SELFTEST-OK' "$log_file"
    grep -q 'LIONOS:GFX-CPU-SELFTEST-OK' "$log_file"
    grep -q 'LIONOS:GPU-COMMAND-BUFFER-SELFTEST-OK' "$log_file"
    grep -q 'LIONOS:GPU-FENCE-SELFTEST-OK' "$log_file"
    grep -q 'LIONOS:GPU-SUBMISSION-SELFTEST-OK' "$log_file"
    grep -q 'LIONOS:INTEL-GGTT-OWNERSHIP-REPORT-SELFTEST-OK' "$log_file"
    # The generic CPU surface can bind only when the firmware exposes
    # the compositor backbuffer as XRGB8888. Other framebuffer formats use
    # the existing packed-pixel compositor path and must not fail GUI smoke.
    grep -Eq 'LIONOS:GFX-DESKTOP-XRGB8888-(READY|UNAVAILABLE)' "$log_file"

    python3 - "$GUI_MONITOR_SOCKET" <<'PY'
import socket
import sys
import time

path = sys.argv[1]
for _ in range(100):
    try:
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        sock.connect(path)
        sock.settimeout(1.0)
        try:
            sock.recv(4096)
        except socket.timeout:
            pass
        # The first key can race the final GUI initialization tick on a
        # slow CI VM. Send Escape more than once so the smoke test validates
        # the actual keyboard path rather than a single timing window.
        for _ in range(3):
            sock.sendall(b"sendkey esc\n")
            time.sleep(0.15)
        sock.close()
        break
    except (FileNotFoundError, ConnectionRefusedError):
        time.sleep(0.05)
else:
    raise SystemExit("unable to connect to QEMU monitor")
PY

    for _ in $(seq 1 150); do
        if grep -q 'LIONOS:GUI-EXIT' "$log_file"; then
            break
        fi
        sleep 0.1
    done

    cat "$log_file"
    if grep -q 'LIONOS:RUNQUEUE-FAULT' "$log_file"; then
        echo "scheduler run-queue invariant failure detected: $log_file" >&2
        return 1
    fi
    # The runtime bootstrap owns the desktop loop; the keyboard smoke test
    # therefore verifies that the injected key reached the kernel input path.
    # GUI-EXIT is intentionally not required here.
    grep -q 'LIONOS:KEYBOARD-INPUT' "$log_file"
    grep -q 'LIONOS:READY' "$log_file"
}

echo "== LionOS stability + VFS integration + Phase 26 GUI smoke test =="
echo "[1/6] Building kernel, userspace, ISO, and persistent disk"
make clean
make
make userland
make iso
make disk
make ext2-disk

echo "[2/6] Validating every userspace ELF"
for elf in build/*.elf; do
    size=$(stat -c%s "$elf")
    if [ ! -s "$elf" ]; then
        echo "ELF validation failed: empty file: $elf" >&2
        exit 1
    fi
    if [ "$size" -gt 16384 ]; then
        echo "ELF validation failed: $elf is $size bytes (limit: 16384)" >&2
        exit 1
    fi
    if ! readelf -h "$elf" | grep -q 'Class:[[:space:]]*ELF32'; then
        echo "ELF validation failed: wrong ELF class: $elf" >&2
        exit 1
    fi
    if ! readelf -h "$elf" | grep -q 'Machine:[[:space:]]*Intel 80386'; then
        echo "ELF validation failed: wrong machine: $elf" >&2
        exit 1
    fi
    if ! readelf -l "$elf" | grep -q 'LOAD'; then
        echo "ELF validation failed: no LOAD segment: $elf" >&2
        exit 1
    fi
done

echo "[2b/6] Single-CPU scheduler and run-queue regression"
run_qemu build/qemu-smp-1cpu.log "" 1
grep -q 'LIONOS:SMP-CPU-COUNT-1' build/qemu-smp-1cpu.log
if grep -q 'LIONOS:SMP-CPU-ONLINE' build/qemu-smp-1cpu.log; then
    echo "single-CPU regression: an application processor was unexpectedly marked online" >&2
    exit 1
fi
if grep -Eq 'LIONOS:SMP-AP-(IDLE-CONTEXTS-READY|IDLE-ALL-ENTERED|RUNQUEUE-LIFECYCLE-OK|RUNQUEUE-LIFECYCLE-FAIL|RUNQUEUE-WAKEUP-OK|RUNQUEUE-TIMEOUT-OK|RUNQUEUE-STOP-CONT-OK|RUNQUEUE-PRIORITY-REQUEUE-OK|RUNQUEUE-REAP-VALIDATION-OK|USER-FORK-WAITPID-OK|USER-FORK-WAITPID-FAIL|TIMER-CALIBRATED|TIMER-IRQ)' build/qemu-smp-1cpu.log; then
    echo "single-CPU regression: AP-only scheduler lifecycle marker appeared" >&2
    exit 1
fi
grep -q 'LIONOS:SMP-AP-USER-FORK-SKIP' build/qemu-smp-1cpu.log

echo "[3/6] First SMP boot / filesystem initialization"
echo "SMP AP entry symbol:"
nm -n build/lionos.bin | grep -E " smp_ap_main$| page_root$|kernel_pd|identity_pt| _kernel_end$" || true
objdump -d --disassemble=smp_ap_main build/lionos.bin | head -n 24
# The five-wave busy-destination acceptance runs during this boot. Its bounded
# CPU-bound workers need a larger window on slower or contended CI runners.
run_qemu build/qemu-first.log "" 4 120
first_boot_online_aps=$(grep -c 'LIONOS:SMP-CPU-ONLINE' build/qemu-first.log || true)
if [ "$first_boot_online_aps" -ne 3 ]; then
    echo "SMP integration: expected 3 online APs during the four-CPU system boot, observed $first_boot_online_aps" >&2
    exit 1
fi
if grep -Eq 'LIONOS:SMP-AP-MEMTYPE-|LIONOS:SMP-AP-TIMEOUT' build/qemu-first.log; then
    echo "SMP integration: AP memory-type validation or startup failure detected during the full system boot" >&2
    exit 1
fi
grep -q 'LIONOS:READY' build/qemu-first.log
grep -q 'LIONOS:IOAPIC-ISA-ROUTES-PREPARED-MASKED' build/qemu-first.log
grep -q 'LIONOS:IOAPIC-ISA-ROUTES-ACTIVE' build/qemu-first.log
grep -q 'LIONOS:GFX-PCI-CLASSIFY-SELFTEST-OK' build/qemu-first.log
grep -q 'LIONOS:GFX-PCI-DISCOVERY-OK' build/qemu-first.log
grep -q 'LIONOS:INTEL-BAR0-VALIDATION-SELFTEST-OK' build/qemu-first.log
grep -q 'LIONOS:INTEL-MMIO-PAT-SELFTEST-OK' build/qemu-first.log
grep -q 'LIONOS:KERNEL-MMIO-RANGE-SELFTEST-OK' build/qemu-first.log
grep -q 'LIONOS:FRAMEBUFFER-ARGB-SELFTEST-OK' build/qemu-first.log
grep -Eq 'LIONOS:GUI-FRAME-TIMER-120HZ|LIONOS:GUI-FRAME-TIMER-PIT-FALLBACK' build/qemu-first.log
grep -q 'LIONOS:PERSIST-LOG-READY' build/qemu-first.log
grep -q 'LIONOS:PERSIST-LOG-DISK-READY' build/qemu-first.log
if grep -q 'LIONOS:PERSIST-LOG-WRITE-FAILED' build/qemu-first.log; then
    echo "persistent log write failed during first boot" >&2
    exit 1
fi
grep -Eq 'LIONOS:PERSIST-(INIT|OK)' build/qemu-first.log
python3 scripts/check_disk_log.py build/lionos-disk.img --require-complete
grep -q 'LIONOS:VFS-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:VFS-USER-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:USER-EXT2-SYMLINK-SYSCALL-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:COW-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:USERLAND-UTILITY-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:PIPE-LIFECYCLE-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:PROCESS-WAITPID-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:LONG-DURATION-SCHEDULER-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:SMP-AP-USER-FORK-WAITPID-OK' build/qemu-first.log
grep -q 'LIONOS:SMP-WORK-STEAL-USER-PROCESS-OK' build/qemu-first.log
grep -q 'LIONOS:SMP-WORK-STEAL-MULTI-PROCESS-OK' build/qemu-first.log
grep -q 'LIONOS:SIGNAL-CONTROL-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:SIGINT-DEFAULT-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:SIGNAL-HANDLER-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:TTY-JOB-CONTROL-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-READ-ONLY-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-DIRECTORY-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-TRIPLE-INDIRECT-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-API-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-EDGE-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-DEPTH-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-ABSOLUTE-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-DANGLING-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-INLINE60-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-SLOW61-TEST-OK' build/qemu-first.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-PARENT-TEST-OK' build/qemu-first.log
grep -Eq 'LIONOS:SMP-CPU-ONLINE|LIONOS:SMP-CPU-COUNT-1|LIONOS:SMP-DISABLED' build/qemu-first.log

echo "[4/6] High-memory allocator + cross-CPU TLB shootdown"
QEMU_MEMORY=512M run_qemu build/qemu-highmem.log

echo "[4b/6] Eight-CPU SMP AP bring-up scalability regression"
# Eight online CPUs make the migration workload more timing-sensitive; retain every
# success marker and allow the same bounded two-minute window as the 16-CPU case.
QEMU_TRACE_FLAGS="int,cpu_reset,guest_errors" run_qemu build/qemu-smp-8cpu.log "" 8 240
online_aps=$(grep -c 'LIONOS:SMP-CPU-ONLINE' build/qemu-smp-8cpu.log || true)
if [ "$online_aps" -ne 7 ]; then
    echo "SMP regression: expected 7 online APs with -smp 8, observed $online_aps" >&2
    exit 1
fi
if grep -Eq 'LIONOS:SMP-AP-MEMTYPE-|LIONOS:SMP-AP-TIMEOUT' build/qemu-smp-8cpu.log; then
    echo "SMP regression: AP memory-type validation or startup failure detected" >&2
    exit 1
fi
grep -q 'LIONOS:SMP-WORK-STEAL-USER-PROCESS-OK' build/qemu-smp-8cpu.log
grep -q 'LIONOS:SMP-WORK-STEAL-MULTI-PROCESS-OK' build/qemu-smp-8cpu.log
grep -q 'LIONOS:SMP-AP-USER-FORK-WAITPID-OK' build/qemu-smp-8cpu.log

echo "[4c/6] Maximum-supported 16-CPU SMP AP bring-up regression"
# The 16-CPU boot must also schedule, wake, time out, and reap one probe task
# per AP. Keep the normal timeout for all other boots; give this scalability
# case a bounded extra minute rather than weakening any required marker.
QEMU_TRACE_FLAGS="int,cpu_reset,guest_errors" run_qemu build/qemu-smp-16cpu.log "" 16 240
online_aps_16=$(grep -c 'LIONOS:SMP-CPU-ONLINE' build/qemu-smp-16cpu.log || true)
if [ "$online_aps_16" -ne 15 ]; then
    echo "SMP regression: expected 15 online APs with -smp 16, observed $online_aps_16" >&2
    exit 1
fi
if grep -Eq 'LIONOS:SMP-AP-MEMTYPE-|LIONOS:SMP-AP-TIMEOUT|LIONOS:SMP-STACK-FAIL|LIONOS:SMP-BAD-APIC-ID' build/qemu-smp-16cpu.log; then
    echo "SMP regression: AP validation, stack allocation, APIC identity, or startup failure detected" >&2
    exit 1
fi
grep -q 'LIONOS:SMP-WORK-STEAL-USER-PROCESS-OK' build/qemu-smp-16cpu.log
grep -q 'LIONOS:SMP-WORK-STEAL-MULTI-PROCESS-OK' build/qemu-smp-16cpu.log
grep -q 'LIONOS:SMP-AP-USER-FORK-WAITPID-OK' build/qemu-smp-16cpu.log

echo "[4d/6] Two-CPU scheduler and AP lifecycle regression"
run_qemu build/qemu-smp-2cpu.log "" 2 120
online_aps_2=$(grep -c 'LIONOS:SMP-CPU-ONLINE' build/qemu-smp-2cpu.log || true)
if [ "$online_aps_2" -ne 1 ]; then
    echo "SMP regression: expected 1 online AP with -smp 2, observed $online_aps_2" >&2
    exit 1
fi
if grep -Eq 'LIONOS:SMP-AP-MEMTYPE-|LIONOS:SMP-AP-TIMEOUT|LIONOS:SMP-STACK-FAIL|LIONOS:SMP-BAD-APIC-ID' build/qemu-smp-2cpu.log; then
    echo "SMP regression: AP validation, stack allocation, APIC identity, or startup failure detected in the two-CPU run" >&2
    exit 1
fi
# With one AP, validate the full AP-owned process lifecycle without
# requiring two simultaneous steals from the same destination CPU.
grep -q 'LIONOS:SMP-AP-USER-FORK-WAITPID-OK' build/qemu-smp-2cpu.log
grep -q 'LIONOS:SMP-WORK-STEAL-MULTI-PROCESS-OK' build/qemu-smp-2cpu.log
grep -q 'LIONOS:SMP-WORK-STEAL-USER-PROCESS-OK' build/qemu-smp-2cpu.log

# The 512 MiB boot must exercise real High-RAM user paging, COW, and
# process-fork rollback. Require explicit markers so resource skips cannot
# silently satisfy the Phase B validation gate.
grep -q 'LIONOS:HIGH-USER-PAGING-SELFTEST-OK' build/qemu-highmem.log
grep -q 'LIONOS:HIGH-USER-COW-SELFTEST-OK' build/qemu-highmem.log
grep -q 'LIONOS:FORK-ROLLBACK-SELFTEST-OK' build/qemu-highmem.log
grep -q 'LIONOS:HIGH-MEMORY-TEST-OK' build/qemu-highmem.log
grep -q 'LIONOS:TLB-SHOOTDOWN-ACKED' build/qemu-highmem.log
grep -q 'LIONOS:SMP-CPU-ONLINE' build/qemu-highmem.log

echo "[5/6] Second SMP boot / persistence verification"
run_qemu build/qemu-second.log
grep -q 'LIONOS:READY' build/qemu-second.log
grep -q 'LIONOS:PERSIST-OK' build/qemu-second.log
grep -q 'LIONOS:PERSIST-LOG-OK' build/qemu-second.log
python3 scripts/check_disk_log.py build/lionos-disk.img
if grep -q 'LIONOS:PERSIST-LOG-WRITE-FAILED' build/qemu-second.log; then
    echo "persistent log write failed during second boot" >&2
    exit 1
fi
grep -q 'LIONOS:VFS-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:VFS-USER-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:USER-EXT2-SYMLINK-SYSCALL-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:COW-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:USERLAND-UTILITY-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:PIPE-LIFECYCLE-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:PROCESS-WAITPID-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:SIGNAL-CONTROL-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:SIGINT-DEFAULT-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:SIGNAL-HANDLER-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:TTY-JOB-CONTROL-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-READ-ONLY-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-DIRECTORY-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-TRIPLE-INDIRECT-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-API-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-EDGE-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-DEPTH-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-ABSOLUTE-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-DANGLING-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-INLINE60-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-SLOW61-TEST-OK' build/qemu-second.log
grep -q 'LIONOS:EXT2-VFS-SYMLINK-PARENT-TEST-OK' build/qemu-second.log
grep -Eq 'LIONOS:SMP-CPU-ONLINE|LIONOS:SMP-CPU-COUNT-1|LIONOS:SMP-DISABLED' build/qemu-second.log

echo "[6/7] NX hardware enforcement / Ring-3 stack execution test"
run_qemu build/qemu-nx.log "max,+nx,+pae"
grep -q "LIONOS:NX-ENABLED" build/qemu-nx.log
grep -q "LIONOS:USER-INSTRUCTION-FETCH-FAULT" build/qemu-nx.log
grep -q "LIONOS:NX-RUNTIME-TEST-OK" build/qemu-nx.log

echo "[7/7] Graphical desktop / keyboard escape smoke test"
run_gui_smoke build/qemu-gui.log
echo "LionOS stability + VFS integration + NX + Phase 26 GUI test: PASS"
