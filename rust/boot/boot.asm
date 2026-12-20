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
extern lionos_irq_handler

_start:
    cli
    mov esp, stack_top
    xor ebp, ebp
    cld
    ; Preserve Multiboot2 arguments before CPUID clobbers EAX/EBX.
    sub esp, 8
    push ebx
    push eax

    ; The i686 Rust ABI may emit SSE2 instructions. Enable OS support
    ; before entering compiler-generated Rust code.
    mov eax, 1
    cpuid
    test edx, (1 << 26)             ; SSE2
    jz .halt

    mov eax, cr0
    and eax, ~(1 << 2)              ; CR0.EM = 0
    and eax, ~(1 << 3)              ; CR0.TS = 0
    or eax, (1 << 1)                ; CR0.MP = 1
    mov cr0, eax

    mov eax, cr4
    or eax, (1 << 9)                ; CR4.OSFXSR
    or eax, (1 << 10)               ; CR4.OSXMMEXCPT
    mov cr4, eax

    fninit                          ; reset x87 state
    sub esp, 4
    mov dword [esp], 0x1F80         ; default MXCSR
    ldmxcsr [esp]
    add esp, 4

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

; i686 C ABI context switch primitive.
; Arguments: [esp+4] = pointer to current saved-ESP slot,
;            [esp+8] = next saved ESP.
; The saved stack layout at ESP is: EDI, ESI, EBX, EBP, return address.
; A fresh task stack must be built in exactly that order. This routine
; preserves all C-ABI callee-saved registers and resumes via RET.
align 16
global lionos_context_switch
lionos_context_switch:
    push ebp
    push ebx
    push esi
    push edi

    mov edx, [esp + 24]             ; next saved ESP
    mov eax, [esp + 20]             ; current saved-ESP pointer
    mov [eax], esp
    mov esp, edx

    pop edi
    pop esi
    pop ebx
    pop ebp
    ret

section .note.GNU-stack noalloc noexec nowrite progbits

section .text

; Normalize CPU exceptions to vector, error_code, eip, cs, eflags.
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

; Hardware IRQs 0..15 map to vectors 0x20..0x2F.
; IRQ gates are interrupt gates and IF remains clear until explicitly enabled.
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
    ; Keep the normalized frame pointer in callee-saved EBP while aligning
    ; the temporary call stack for the Rust i686 C ABI.
    mov ebp, esp
    and esp, 0xFFFFFFF0
    sub esp, 12
    push ebp
    call lionos_irq_handler
    mov esp, ebp
    popad
    add esp, 8
    iretd
