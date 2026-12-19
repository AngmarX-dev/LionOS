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
