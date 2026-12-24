OUTPUT_FORMAT(elf32-i386)
OUTPUT_ARCH(i386)
ENTRY(_start)

SECTIONS
{
    . = 1M;
    _kernel_start = .;

    .multiboot : ALIGN(4K) {
        _multiboot_start = .;
        KEEP(*(.multiboot))
        . = ALIGN(4K);
        _multiboot_end = .;
    }
    .text : ALIGN(4K) {
        _text_start = .;
        *(.text .text.*)
        . = ALIGN(4K);
        _text_end = .;
    }
    .rodata : ALIGN(4K) {
        _rodata_start = .;
        *(.rodata .rodata.*)
        . = ALIGN(4K);
        _rodata_end = .;
    }
    .data : ALIGN(4K) {
        _data_start = .;
        *(.data .data.*) *(.got .got.*)
        . = ALIGN(4K);
        _data_end = .;
    }
    .bss : ALIGN(4K) {
        _bss_start = .;
        *(COMMON) *(.bss .bss.*)
        . = ALIGN(4K);
        _bss_end = .;
    }

    . = ALIGN(4K);
    _kernel_end = .;

    /DISCARD/ : { *(.eh_frame .eh_frame.*) *(.comment) *(.note .note.*) }
}

ASSERT(SIZEOF(.multiboot) >= 24, "Multiboot2 header is missing or truncated")
ASSERT(_kernel_end > _kernel_start, "Kernel image is empty")
ASSERT(_kernel_end <= 0x100000000, "Kernel image exceeds 32-bit physical address space")
