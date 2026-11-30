#include <stdint.h>
#include "kernel_diag.h"
#include "console.h"
#include "debug.h"
#include "cpu.h"
#include "lapic.h"
#include "interrupt_stats.h"

#define KLOG_LEVELS 5u

static volatile uint32_t log_counts[KLOG_LEVELS];
static volatile uint32_t panic_active;

static const char *level_name(enum kernel_log_level level) {
    switch(level) {
        case KLOG_DEBUG: return "DEBUG";
        case KLOG_INFO: return "INFO";
        case KLOG_WARN: return "WARN";
        case KLOG_ERROR: return "ERROR";
        case KLOG_PANIC: return "PANIC";
        default: return "UNKNOWN";
    }
}

void kernel_log(enum kernel_log_level level, const char *message) {
    if ((uint32_t)level >= KLOG_LEVELS) level = KLOG_ERROR;
    __atomic_fetch_add(&log_counts[(uint32_t)level], 1u, __ATOMIC_RELAXED);
    kernel_log_ring_record(level, message);
    debug_write("LIONOS:LOG:");
    debug_write(level_name(level));
    debug_write(":");
    if (message) debug_write(message);
    debug_write("\n");
}

uint32_t kernel_diag_log_count(enum kernel_log_level level) {
    if ((uint32_t)level >= KLOG_LEVELS) return 0u;
    return __atomic_load_n(&log_counts[(uint32_t)level], __ATOMIC_RELAXED);
}

static void debug_hex32(uint32_t value) {
    static const char digits[] = "0123456789ABCDEF";
    debug_write("0x");
    for (int shift=28; shift>=0; shift-=4)
        debug_putc(digits[(value >> (uint32_t)shift) & 0xFu]);
}

static void panic_raw_write(const char *text) {
    volatile uint16_t *vga = (volatile uint16_t *)0xB8000u;
    static uint32_t cursor;
    while (*text) {
        char c = *text++;
        if (c == '\n') {
            cursor = ((cursor / 80u) + 1u) * 80u;
            continue;
        }
        if (cursor >= 80u * 25u) cursor = 0u;
        vga[cursor++] = (uint16_t)(0x4Fu << 8) | (uint8_t)c;
        debug_putc(c);
    }
}

static void panic_raw_hex(const char *label, uint32_t value) {
    static const char digits[] = "0123456789ABCDEF";
    panic_raw_write(label);
    for (int shift = 28; shift >= 0; shift -= 4)
        debug_putc(digits[(value >> (uint32_t)shift) & 0x0Fu]);
    {
        volatile uint16_t *vga = (volatile uint16_t *)0xB8000u;
        static uint32_t cursor;
        (void)vga;
        (void)cursor;
    }
}

void kernel_panic(uint32_t vector, uint32_t error, uint32_t eip, uint32_t cs, uint32_t eflags) {
    uint32_t expected = 0u;
    __asm__ volatile("cli" ::: "memory");
    if (!__atomic_compare_exchange_n(&panic_active, &expected, 1u, 0,
                                     __ATOMIC_ACQ_REL, __ATOMIC_RELAXED))
        for (;;) __asm__ volatile("hlt");

    /* Emergency path: do not call kernel_log(), console_write(), or debug_write().
       Any of those may be the code path that faulted or owns a lock. */
    panic_raw_write("\nLIONOS FATAL EXCEPTION\n");
    panic_raw_write("vector=");
    {
        static const char digits[] = "0123456789ABCDEF";
        uint32_t value = vector;
        for (int shift = 28; shift >= 0; shift -= 4)
            debug_putc(digits[(value >> (uint32_t)shift) & 0x0Fu]);
    }
    panic_raw_hex(" error=", error);
    panic_raw_hex(" eip=", eip);
    panic_raw_hex(" cs=", cs);
    panic_raw_hex(" eflags=", eflags);
    panic_raw_hex(" cpu=", cpu_current_index());
    panic_raw_write("\nSYSTEM HALTED\n");
    for (;;) __asm__ volatile("hlt");
}
void kernel_diag_print(void) {
    console_write("[ OK ] Kernel diagnostics: log levels DEBUG/INFO/WARN/ERROR/PANIC\n");
    console_write("       log counts: ");
    for (uint32_t i=0;i<KLOG_LEVELS;++i) {
        if (i) console_write(" / ");
        console_write(level_name((enum kernel_log_level)i));
        console_write("=");
        console_write_dec(kernel_diag_log_count((enum kernel_log_level)i));
    }
    console_write("\n");
    console_write("       interrupt counters: atomic per-CPU vector accounting; detailed sample after STI\n");
    console_write("       online CPUs=");
    uint32_t online=0u;
    for (uint32_t i=0;i<LIONOS_MAX_CPUS;++i) {
        const struct cpu_info *c=cpu_get(i);
        if (c && c->online) ++online;
    }
    console_write_dec(online);
    console_write("\n");
}
static void debug_dec32(uint32_t value) {
    char digits[10];
    uint32_t count = 0u;
    if (value == 0u) {
        debug_putc('0');
        return;
    }
    while (value != 0u && count < sizeof(digits)) {
        digits[count++] = (char)('0' + (value % 10u));
        value /= 10u;
    }
    while (count != 0u)
        debug_putc(digits[--count]);
}

static uint32_t debug_append_text(char *buffer, uint32_t offset,
                                   uint32_t capacity, const char *value) {
    if (!buffer || !value || capacity == 0u) return capacity;
    while (*value && offset < capacity - 1u)
        buffer[offset++] = *value++;
    return offset;
}

static uint32_t debug_append_dec32(char *buffer, uint32_t offset,
                                   uint32_t capacity, uint32_t value) {
    char digits[10];
    uint32_t count = 0u;
    do {
        digits[count++] = (char)('0' + (value % 10u));
        value /= 10u;
    } while (value != 0u && count < sizeof(digits));
    while (count != 0u && offset < capacity - 1u)
        buffer[offset++] = digits[--count];
    return offset;
}

void kernel_diag_print_interrupts(void) {
    uint32_t timer = kernel_diag_interrupt_count(0u,32u);
    uint32_t keyboard = kernel_diag_interrupt_count(0u,33u);
    uint32_t mouse = kernel_diag_interrupt_count(0u,44u);
    uint32_t lapic = kernel_diag_interrupt_count(0u,48u);

    console_write("[ OK ] Interrupt counters after IRQ enable (BSP): timer=");
    console_write_dec(timer);
    console_write(" keyboard=");
    console_write_dec(keyboard);
    console_write(" mouse=");
    console_write_dec(mouse);
    console_write(" LAPIC=");
    console_write_dec(lapic);
    console_write("\n");

    /* Preserve the post-STI sample even if the desktop redraws the console. */
    debug_write("LIONOS:IRQ-COUNTS timer=");
    debug_dec32(timer);
    debug_write(" keyboard=");
    debug_dec32(keyboard);
    debug_write(" mouse=");
    debug_dec32(mouse);
    debug_write(" lapic=");
    debug_dec32(lapic);
    debug_write("\n");

    /*
     * Each CPU's counters are sampled independently while interrupts remain
     * enabled. Emit each diagnostic record with one debug_write() call so
     * concurrent AP messages cannot splice fields into another CPU's line.
     */
    for (uint32_t cpu = 0u; cpu < LIONOS_MAX_CPUS; ++cpu) {
        const struct cpu_info *info = cpu_get(cpu);
        if (!info || !__atomic_load_n(&info->online, __ATOMIC_ACQUIRE))
            continue;

        uint32_t total = interrupt_stats_total(cpu);
        uint32_t timer_count = kernel_diag_interrupt_count(cpu, 32u);
        uint32_t keyboard_count = kernel_diag_interrupt_count(cpu, 33u);
        uint32_t mouse_count = kernel_diag_interrupt_count(cpu, 44u);
        uint32_t lapic_count = kernel_diag_interrupt_count(cpu, 48u);
        uint32_t reschedule = kernel_diag_interrupt_count(cpu, 50u);
        uint32_t tlb = kernel_diag_interrupt_count(cpu, 49u);

        console_write("[IRQ] CPU ");
        console_write_dec(cpu);
        console_write(" total=");
        console_write_dec(total);
        console_write(" timer=");
        console_write_dec(timer_count);
        console_write(" keyboard=");
        console_write_dec(keyboard_count);
        console_write(" mouse=");
        console_write_dec(mouse_count);
        console_write(" LAPIC=");
        console_write_dec(lapic_count);
        console_write(" resched=");
        console_write_dec(reschedule);
        console_write(" TLB=");
        console_write_dec(tlb);
        console_write("\n");

        char message[192];
        uint32_t position = 0u;
        position = debug_append_text(message, position, sizeof(message),
                                     "LIONOS:IRQ-CPU cpu=");
        position = debug_append_dec32(message, position, sizeof(message), cpu);
        position = debug_append_text(message, position, sizeof(message),
                                     " total=");
        position = debug_append_dec32(message, position, sizeof(message), total);
        position = debug_append_text(message, position, sizeof(message),
                                     " timer=");
        position = debug_append_dec32(message, position, sizeof(message),
                                      timer_count);
        position = debug_append_text(message, position, sizeof(message),
                                     " keyboard=");
        position = debug_append_dec32(message, position, sizeof(message),
                                      keyboard_count);
        position = debug_append_text(message, position, sizeof(message),
                                     " mouse=");
        position = debug_append_dec32(message, position, sizeof(message),
                                      mouse_count);
        position = debug_append_text(message, position, sizeof(message),
                                     " lapic=");
        position = debug_append_dec32(message, position, sizeof(message),
                                      lapic_count);
        position = debug_append_text(message, position, sizeof(message),
                                     " resched=");
        position = debug_append_dec32(message, position, sizeof(message),
                                      reschedule);
        position = debug_append_text(message, position, sizeof(message),
                                     " tlb=");
        position = debug_append_dec32(message, position, sizeof(message), tlb);
        if (position < sizeof(message) - 1u) {
            message[position++] = '\n';
            message[position] = '\0';
            debug_write(message);
        }
    }
}

void kernel_diag_record_interrupt(uint32_t cpu, uint32_t vector) {
    interrupt_stats_record(cpu, vector);
}
uint32_t kernel_diag_interrupt_count(uint32_t cpu, uint32_t vector) {
    return interrupt_stats_count(cpu, vector);
}


int kernel_diag_validate_timers(void) {
    if (!lapic_frame_timer_active()) {
        console_write("[WARN] Timer validation skipped: LAPIC frame clock unavailable\n");
        debug_write("LIONOS:TIMER-VALIDATION-SKIPPED\n");
        return -1;
    }

    const uint32_t start_frame = lapic_frame_ticks();
    const uint32_t start_pit = kernel_diag_interrupt_count(0u, 32u);
    const uint32_t start_lapic = kernel_diag_interrupt_count(0u, 48u);

    /* Use the calibrated 120 Hz LAPIC clock as the two-second reference. */
    /* PIT is also a watchdog: if LAPIC delivery stalls, do not hang boot. */
    while ((uint32_t)(lapic_frame_ticks() - start_frame) < 240u &&
           (uint32_t)(kernel_diag_interrupt_count(0u, 32u) - start_pit) < 300u)
        __asm__ volatile("hlt");

    const uint32_t frame_delta = (uint32_t)(lapic_frame_ticks() - start_frame);
    const uint32_t pit_delta =
        (uint32_t)(kernel_diag_interrupt_count(0u, 32u) - start_pit);
    const uint32_t lapic_delta =
        (uint32_t)(kernel_diag_interrupt_count(0u, 48u) - start_lapic);

    /* Broad +/-20% windows tolerate timer delivery jitter in virtual machines. */
    const int frame_ok = frame_delta >= 240u && frame_delta <= 264u;
    const int pit_ok = pit_delta >= 160u && pit_delta <= 240u;
    const int lapic_ok = lapic_delta >= 192u && lapic_delta <= 288u;

    console_write("[TIMER] 2-second sample: PIT=");
    console_write_dec(pit_delta);
    console_write("/200 LAPIC=");
    console_write_dec(lapic_delta);
    console_write("/240 FRAME=");
    console_write_dec(frame_delta);
    console_write("/240\n");

    debug_write("LIONOS:TIMER-SAMPLE pit=");
    debug_dec32(pit_delta);
    debug_write(" lapic=");
    debug_dec32(lapic_delta);
    debug_write(" frame=");
    debug_dec32(frame_delta);
    debug_write("\n");

    if (frame_ok && pit_ok && lapic_ok) {
        console_write("[ OK ] PIT/LAPIC timer delivery within tolerance\n");
        debug_write("LIONOS:TIMER-VALIDATION-PASS\n");
        return 0;
    }

    console_write("[WARN] Timer delivery outside expected tolerance\n");
    debug_write("LIONOS:TIMER-VALIDATION-WARN\n");
    return -1;
}
