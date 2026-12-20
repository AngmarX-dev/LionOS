BITS 32

section .multiboot
align 8
mb2_header:
    dd 0xE85250D6
    dd 0
    dd mb2_header_end - mb2_header
    dd -(0xE85250D6 + (mb2_header_end - mb2_header))
    dw 0
    dw 0
    dd 8
mb2_header_end:

section .bss
align 16
stack_bottom:
    ; rust_kernel_main currently runs extensive scheduler metadata self-tests.
    ; Keep the bootstrap stack large enough for its aggregate compiler frame.
    resb 65536
global stack_top
stack_top:

section .text
global _start
global lionos_fatal_interrupt
global lionos_load_gdt
global lionos_load_idt
extern rust_kernel_main
extern lionos_task_returned
extern lionos_exception_handler
extern lionos_irq_handler

_start:
    cli
    mov esp, stack_top
    xor ebp, ebp
    cld
    sub esp, 8
    push ebx
    push eax

    mov eax, 1
    cpuid
    test edx, (1 << 26)
    jz .halt

    mov eax, cr0
    and eax, ~(1 << 2)
    and eax, ~(1 << 3)
    or eax, (1 << 1)
    mov cr0, eax

    mov eax, cr4
    or eax, (1 << 9)
    or eax, (1 << 10)
    mov cr4, eax

    fninit
    sub esp, 4
    mov dword [esp], 0x1F80
    ldmxcsr [esp]
    add esp, 4

    call rust_kernel_main

.halt:
    cli
    hlt
    jmp .halt

; Keep descriptor-table reload and its far control transfer in one NASM routine.
; This avoids relying on compiler-generated inline-assembly stack assumptions.
lionos_load_gdt:
    mov eax, [esp + 4]
    lgdt [eax]
    jmp 0x08:.gdt_reload_cs
.gdt_reload_cs:
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov fs, ax
    mov gs, ax
    mov ss, ax
    ret

; Load the packed 6-byte 32-bit IDTR through a stable cdecl assembly boundary.
lionos_load_idt:
    mov eax, [esp + 4]
    lidt [eax]
    ret

lionos_fatal_interrupt:
    cli
.fatal_halt:
    hlt
    jmp .fatal_halt

; C-ABI cooperative switch. Saved frame: EDI, ESI, EBX, EBP, EFLAGS, return EIP.
align 16
global lionos_context_switch
lionos_context_switch:
    ; The third cdecl argument is the task's pre-critical-section EFLAGS snapshot.
    ; Push it explicitly instead of sampling flags after scheduler code may CLI.
    push dword [esp + 12]
    push ebp
    push ebx
    push esi
    push edi
    mov edx, [esp + 28]
    mov eax, [esp + 24]
    mov [eax], esp
    mov esp, edx
    pop edi
    pop esi
    pop ebx
    pop ebp
    popfd
    ret

; First-run task frame restores EFLAGS with interrupts disabled, places its
; entry point in EBX and this trampoline in the return-address slot. A normal
; task return enters the non-returning Rust scheduler exit handler.
align 16
global lionos_task_entry_trampoline
global lionos_idle_entry_trampoline
lionos_task_entry_trampoline:
    call ebx
    cli
    call lionos_task_returned
.task_returned:
    cli
    hlt
    jmp .task_returned

; Dedicated idle context: interrupts remain enabled so HLT wakes on IRQs.
align 16
lionos_idle_entry_trampoline:
    sti
.idle_halt:
    hlt
    jmp .idle_halt

section .note.GNU-stack noalloc noexec nowrite progbits

section .text

%macro ISR_NO_ERROR 1
global lionos_isr_%1
lionos_isr_%1:
    push dword 0
    push dword %1
    jmp lionos_exception_common
%endmacro

%macro ISR_ERROR 1
global lionos_isr_%1
lionos_isr_%1:
    push dword %1
    jmp lionos_exception_common
%endmacro

ISR_NO_ERROR 0
ISR_NO_ERROR 1
ISR_NO_ERROR 2
ISR_NO_ERROR 3
ISR_NO_ERROR 4
ISR_NO_ERROR 5
ISR_NO_ERROR 6
ISR_NO_ERROR 7
ISR_ERROR    8
ISR_NO_ERROR 9
ISR_ERROR    10
ISR_ERROR    11
ISR_ERROR    12
ISR_ERROR    13
ISR_ERROR    14
ISR_NO_ERROR 15
ISR_NO_ERROR 16
ISR_ERROR    17
ISR_NO_ERROR 18
ISR_NO_ERROR 19
ISR_NO_ERROR 20
ISR_ERROR    21
ISR_NO_ERROR 22
ISR_NO_ERROR 23
ISR_NO_ERROR 24
ISR_NO_ERROR 25
ISR_NO_ERROR 26
ISR_NO_ERROR 27
ISR_NO_ERROR 28
ISR_ERROR    29
ISR_ERROR    30
ISR_NO_ERROR 31

align 4
global lionos_exception_stub_table
lionos_exception_stub_table:
%assign vector 0
%rep 32
    dd lionos_isr_%+vector
%assign vector vector + 1
%endrep

lionos_exception_common:
    pushad
    ; Rust exception handlers require DF=0; IRET restores the interrupted EFLAGS.
    cld ; Rust exception ABI: clear direction flag before entering Rust.
    mov eax, esp
    and esp, 0xFFFFFFF0
    sub esp, 12
    push eax
    call lionos_exception_handler
lionos_exception_halt_loop:
    cli
    hlt
    jmp lionos_exception_halt_loop

%macro IRQ_STUB 2
global lionos_irq_%1
lionos_irq_%1:
    push dword 0
    push dword %2
    jmp lionos_irq_common
%endmacro

IRQ_STUB 0, 32
IRQ_STUB 1, 33
IRQ_STUB 2, 34
IRQ_STUB 3, 35
IRQ_STUB 4, 36
IRQ_STUB 5, 37
IRQ_STUB 6, 38
IRQ_STUB 7, 39
IRQ_STUB 8, 40
IRQ_STUB 9, 41
IRQ_STUB 10, 42
IRQ_STUB 11, 43
IRQ_STUB 12, 44
IRQ_STUB 13, 45
IRQ_STUB 14, 46
IRQ_STUB 15, 47

align 4
global lionos_irq_stub_table
lionos_irq_stub_table:
%assign irq_vector 0
%rep 16
    dd lionos_irq_%+irq_vector
%assign irq_vector irq_vector + 1
%endrep

lionos_irq_common:
    pushad
    ; Rust IRQ handlers require DF=0; IRETD restores the interrupted EFLAGS.
    cld ; Rust IRQ ABI: clear direction flag before entering Rust.
    mov ebp, esp
    and esp, 0xFFFFFFF0
    sub esp, 12
    push ebp
    call lionos_irq_handler
    mov esp, ebp
    popad
    add esp, 8
    iretd
