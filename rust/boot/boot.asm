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
    resb 16384
global stack_top
stack_top:

section .text
global _start
global lionos_fatal_interrupt
extern rust_kernel_main
extern lionos_exception_handler

_start:
    cli
    mov esp, stack_top
    xor ebp, ebp
    cld
    sub esp, 8
    push ebx
    push eax
    call rust_kernel_main

.halt:
    cli
    hlt
    jmp .halt

; Early IDT fallback: no IRET because exception vectors may push error codes.
lionos_fatal_interrupt:
    cli
.fatal_halt:
    hlt
    jmp .fatal_halt

section .note.GNU-stack noalloc noexec nowrite progbits


section .text

; Normalize all architectural exception frames to:
; vector, error_code, eip, cs, eflags.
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
    mov eax, esp
    and esp, 0xFFFFFFF0
    sub esp, 12
    push eax
    call lionos_exception_handler
lionos_exception_halt_loop:
    cli
    hlt
    jmp lionos_exception_halt_loop
