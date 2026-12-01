#include "gui.h"
#include "shell.h"
#include "lapic.h"
#include "pit.h"
#include "idt.h"
#include "debug.h"

static void lionos_gui_or_shell_loop(void);
void lionos_kernel_idle(void);
static void lionos_gui_bootstrap(void);

#define gui_run lionos_gui_bootstrap
#define shell_run lionos_gui_or_shell_loop
#include "kernel.c"
#undef shell_run
#undef gui_run

static void lionos_gui_bootstrap(void){
    debug_write("LIONOS:GUI-BOOTSTRAP-ENTER\n");
    gui_start();
    if(gui_is_active())
        debug_write("LIONOS:GUI-BOOTSTRAP-READY\n");
    else
        debug_write("LIONOS:GUI-BOOTSTRAP-INACTIVE\n");
    lionos_user_integration_step();
}

static void lionos_gui_or_shell_loop(void){
    if(!gui_is_active()){
        debug_write("LIONOS:GUI-INACTIVE-SHELL-FALLBACK\n");
        shell_run();
        return;
    }

    /*
     * Do not make desktop progress depend on a single timer source.
     * Some firmware/APIC configurations can report the LAPIC timer as
     * configured even when its interrupt does not advance the frame counter.
     * Poll both counters with a bounded spin, then render/input-poll again.
     * This prevents a permanent HLT wait after the boot report.
     */
    uint32_t last_lapic=lapic_frame_ticks();
    uint32_t last_pit=interrupt_timer_ticks();
    uint32_t lapic_stalled=0u;
    uint32_t fallback_reported=0u;
    debug_write("LIONOS:GUI-LOOP-ENTER\n");

    for(;;){
        if(!gui_is_active()){
            debug_write("LIONOS:GUI-EXIT-SHELL-FALLBACK\n");
            shell_run();
            return;
        }

        uint32_t lapic_now=lapic_frame_ticks();
        uint32_t pit_now=interrupt_timer_ticks();
        uint32_t frame_ready=0u;

        if(lapic_frame_timer_active() && lapic_now!=last_lapic){
            last_lapic=lapic_now;
            last_pit=pit_now;
            lapic_stalled=0u;
            frame_ready=1u;
        }else if(pit_now!=last_pit){
            last_pit=pit_now;
            last_lapic=lapic_now;
            lapic_stalled=0u;
            frame_ready=1u;
        }else if(++lapic_stalled>=100000u){
            /* Bounded fallback: keep input polling alive even if both clocks
               stop advancing; never enter an unbounded HLT wait here. */
            lapic_stalled=0u;
            frame_ready=1u;
            if(!fallback_reported){
                fallback_reported=1u;
                debug_write("LIONOS:GUI-TIMER-POLL-FALLBACK\n");
            }
        }

        if(frame_ready){
            gui_step();
            lionos_user_integration_step();
        }else{
            __asm__ volatile("sti; pause" ::: "memory");
        }
    }
}

void lionos_kernel_idle(void){
    lionos_gui_or_shell_loop();
}
