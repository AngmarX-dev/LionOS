BITS 32

; Keep the NASM IRQ stub/table geometry in one place. These values mirror
; LEGACY_PIC_VECTOR_BASE and LEGACY_PIC_IRQ_COUNT in arch::idt.
%define LEGACY_PIC_VECTOR_BASE 32
%define LEGACY_PIC_IRQ_COUNT 16

; Normalized ring-0 IRQ return-frame ABI mirrored by rust/src/arch/idt.rs.
; PUSHAD contributes eight dwords, each IRQ stub contributes vector/error,
; and the CPU contributes EIP/CS/EFLAGS for same-privilege interrupts.
%define IRQ_FRAME_WORD_BYTES 4
%define IRQ_REGISTER_SAVE_WORDS 8
%define IRQ_STUB_METADATA_WORDS 2
%define IRQ_CPU_RETURN_WORDS 3
%define IRQ_FRAME_EDI_OFFSET 0
%define IRQ_FRAME_ESI_OFFSET (1 * IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_EBP_OFFSET (2 * IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_SAVED_ESP_OFFSET (3 * IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_EBX_OFFSET (4 * IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_EDX_OFFSET (5 * IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_ECX_OFFSET (6 * IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_EAX_OFFSET (7 * IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_VECTOR_OFFSET (IRQ_REGISTER_SAVE_WORDS * IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_ERROR_CODE_OFFSET ((IRQ_REGISTER_SAVE_WORDS + 1) * IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_EIP_OFFSET ((IRQ_REGISTER_SAVE_WORDS + IRQ_STUB_METADATA_WORDS) * IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_CS_OFFSET (IRQ_FRAME_EIP_OFFSET + IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_EFLAGS_OFFSET (IRQ_FRAME_CS_OFFSET + IRQ_FRAME_WORD_BYTES)
%define IRQ_FRAME_BYTES ((IRQ_REGISTER_SAVE_WORDS + IRQ_STUB_METADATA_WORDS + IRQ_CPU_RETURN_WORDS) * IRQ_FRAME_WORD_BYTES)
; The IRQ restore epilogue consumes the frame from its EDI base: POPAD,
; discard vector/error, then IRETD from the CPU return image.
%define IRQ_RESTORE_POPAD_BYTES (IRQ_REGISTER_SAVE_WORDS * IRQ_FRAME_WORD_BYTES)
%define IRQ_RESTORE_METADATA_BYTES (IRQ_STUB_METADATA_WORDS * IRQ_FRAME_WORD_BYTES)
%define IRQ_RESTORE_EIP_OFFSET (IRQ_RESTORE_POPAD_BYTES + IRQ_RESTORE_METADATA_BYTES)

%if IRQ_FRAME_EDI_OFFSET != 0 || IRQ_FRAME_ESI_OFFSET != 4 || IRQ_FRAME_EBP_OFFSET != 8
    %error "IRQ PUSHAD leading register offsets changed"
%endif
%if IRQ_FRAME_SAVED_ESP_OFFSET != 12 || IRQ_FRAME_EBX_OFFSET != 16 || IRQ_FRAME_EDX_OFFSET != 20
    %error "IRQ PUSHAD middle register offsets changed"
%endif
%if IRQ_FRAME_ECX_OFFSET != 24 || IRQ_FRAME_EAX_OFFSET != 28
    %error "IRQ PUSHAD trailing register offsets changed"
%endif
%if IRQ_FRAME_VECTOR_OFFSET != 32 || IRQ_FRAME_ERROR_CODE_OFFSET != 36
    %error "IRQ stub vector/error offsets changed"
%endif
%if IRQ_FRAME_EIP_OFFSET != 40 || IRQ_FRAME_CS_OFFSET != 44 || IRQ_FRAME_EFLAGS_OFFSET != 48
    %error "IRQ CPU return-frame offsets changed"
%endif
%if IRQ_FRAME_BYTES != 52
    %error "normalized ring-0 IRQ frame must remain thirteen dwords"
%endif
%if IRQ_RESTORE_POPAD_BYTES != 32 || IRQ_RESTORE_METADATA_BYTES != 8
    %error "IRQ restore epilogue consumption changed"
%endif
%if IRQ_RESTORE_EIP_OFFSET != IRQ_FRAME_EIP_OFFSET || IRQ_RESTORE_EIP_OFFSET != 40
    %error "IRQ restore stack base no longer points to the EDI word"
%endif

%if LEGACY_PIC_IRQ_COUNT <= 0
    %error "legacy PIC must expose at least one IRQ"
%endif
%if LEGACY_PIC_VECTOR_BASE + LEGACY_PIC_IRQ_COUNT > 256
    %error "legacy PIC vectors exceed the 256-entry IDT"
%endif

; Mirror the six-dword InitialStackFrame and cdecl argument positions used by
; lionos_context_switch. Rust pins the matching struct layout with const checks.
%define CONTEXT_WORD_BYTES 4
%define INITIAL_CONTEXT_FRAME_WORDS 6
%define INITIAL_CONTEXT_FRAME_BYTES (INITIAL_CONTEXT_FRAME_WORDS * CONTEXT_WORD_BYTES)
%define CONTEXT_SWITCH_PUSHED_WORDS 5
%define CONTEXT_SWITCH_PUSH_BYTES (CONTEXT_SWITCH_PUSHED_WORDS * CONTEXT_WORD_BYTES)
%define CONTEXT_SWITCH_EFLAGS_ARG_OFFSET 12
%define CONTEXT_SWITCH_CURRENT_ESP_ARG_OFFSET (4 + CONTEXT_SWITCH_PUSH_BYTES)
%define CONTEXT_SWITCH_NEXT_ESP_ARG_OFFSET (8 + CONTEXT_SWITCH_PUSH_BYTES)

; The switch restores five saved registers/flags and RET consumes the
; sixth word (return address), leaving ESP exactly at the 16-byte-aligned
; stack_top prepared by arch::context. That is the i686 SysV pre-CALL alignment.
%define CONTEXT_SWITCH_RESTORE_WORDS (CONTEXT_SWITCH_PUSHED_WORDS + 1)
%define CONTEXT_SWITCH_RESTORE_BYTES (CONTEXT_SWITCH_RESTORE_WORDS * CONTEXT_WORD_BYTES)

%if CONTEXT_SWITCH_RESTORE_BYTES != INITIAL_CONTEXT_FRAME_BYTES
    %error "context restore must consume the complete initial stack frame"
%endif
%if (INITIAL_CONTEXT_FRAME_BYTES - 20) != 4
    %error "initial task return-address slot offset changed"
%endif

%if INITIAL_CONTEXT_FRAME_BYTES != 24
    %error "cooperative context frame must remain six 32-bit words"
%endif
%if CONTEXT_SWITCH_PUSH_BYTES != 20
    %error "context switch save sequence must remain five 32-bit words"
%endif
%if CONTEXT_SWITCH_CURRENT_ESP_ARG_OFFSET != 24
    %error "context switch current-ESP argument offset changed"
%endif
%if CONTEXT_SWITCH_NEXT_ESP_ARG_OFFSET != 28
    %error "context switch next-ESP argument offset changed"
%endif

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
global stack_bottom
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
extern lionos_idle_safe_point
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

    ; CPUID is not guaranteed on every early 32-bit x86 processor.
    ; Probe EFLAGS.ID first and restore the original flags before proceeding.
    pushfd
    pop eax
    mov ecx, eax
    xor eax, 0x00200000
    push eax
    popfd
    pushfd
    pop eax
    push ecx
    popfd
    xor eax, ecx
    test eax, (1 << 21)
    jz .halt

    ; Verify that the basic feature leaf exists before querying leaf 1.
    xor eax, eax
    cpuid
    cmp eax, 1
    jb .halt

    ; The paging and SIMD setup below requires both PAE and SSE2.
    mov eax, 1
    cpuid
    test edx, (1 << 6)
    jz .halt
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
    push dword [esp + CONTEXT_SWITCH_EFLAGS_ARG_OFFSET]
    push ebp
    push ebx
    push esi
    push edi
    mov edx, [esp + CONTEXT_SWITCH_NEXT_ESP_ARG_OFFSET]
    mov eax, [esp + CONTEXT_SWITCH_CURRENT_ESP_ARG_OFFSET]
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
    ; Restoring the six-word frame leaves ESP at the 16-byte-aligned stack_top.
    ; The CALL itself pushes the return slot, so Rust sees ESP + 4 aligned.
    call ebx
    cli
    call lionos_task_returned
.task_returned:
    cli
    hlt
    jmp .task_returned

; Dedicated idle context. Keep IRQs disabled while checking scheduler
; state, then use the architectural STI;HLT pair to close the lost-wakeup
; window between the idle safe point and sleeping.
align 16
lionos_idle_entry_trampoline:
.idle_loop:
    ; STI's interrupt shadow guarantees HLT executes before a pending IRQ.
    ; The IRQ returns here with IF restored, then CLI protects the safe point.
    sti
    hlt
    cli
    ; IRQ handlers only publish requests. Dispatch on the idle stack after
    ; IRETD, with interrupts disabled, never from inside the IRQ handler.
    call lionos_idle_safe_point
    jmp .idle_loop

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

IRQ_STUB 0, LEGACY_PIC_VECTOR_BASE + 0
IRQ_STUB 1, LEGACY_PIC_VECTOR_BASE + 1
IRQ_STUB 2, LEGACY_PIC_VECTOR_BASE + 2
IRQ_STUB 3, LEGACY_PIC_VECTOR_BASE + 3
IRQ_STUB 4, LEGACY_PIC_VECTOR_BASE + 4
IRQ_STUB 5, LEGACY_PIC_VECTOR_BASE + 5
IRQ_STUB 6, LEGACY_PIC_VECTOR_BASE + 6
IRQ_STUB 7, LEGACY_PIC_VECTOR_BASE + 7
IRQ_STUB 8, LEGACY_PIC_VECTOR_BASE + 8
IRQ_STUB 9, LEGACY_PIC_VECTOR_BASE + 9
IRQ_STUB 10, LEGACY_PIC_VECTOR_BASE + 10
IRQ_STUB 11, LEGACY_PIC_VECTOR_BASE + 11
IRQ_STUB 12, LEGACY_PIC_VECTOR_BASE + 12
IRQ_STUB 13, LEGACY_PIC_VECTOR_BASE + 13
IRQ_STUB 14, LEGACY_PIC_VECTOR_BASE + 14
IRQ_STUB 15, LEGACY_PIC_VECTOR_BASE + 15

align 4
global lionos_irq_stub_table
lionos_irq_stub_table:
%assign irq_vector 0
%rep LEGACY_PIC_IRQ_COUNT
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
