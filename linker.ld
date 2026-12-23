OUTPUT_FORMAT(elf32-i386)
OUTPUT_ARCH(i386)
ENTRY(_start)

SECTIONS
{
    . = 1M;
    _kernel_start = .;

    .multiboot : ALIGN(8) { KEEP(*(.multiboot)) }
    .text : ALIGN(4K) { *(.text .text.*) }
    .rodata : ALIGN(4K) { *(.rodata .rodata.*) }
    .data : ALIGN(4K) { *(.data .data.*) *(.got .got.*) }
    .bss : ALIGN(4K) { *(COMMON) *(.bss .bss.*) }

    . = ALIGN(4K);
    _kernel_end = .;

    /DISCARD/ : { *(.eh_frame .eh_frame.*) *(.comment) *(.note .note.*) }
}

ASSERT(SIZEOF(.multiboot) >= 24, "Multiboot2 header is missing or truncated")
ASSERT(_kernel_end > _kernel_start, "Kernel image is empty")
ASSERT(_kernel_end <= 0x100000000, "Kernel image exceeds 32-bit physical address space")
