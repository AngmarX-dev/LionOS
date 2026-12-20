//! Early x86 architecture initialization for the freestanding Rust kernel.
pub mod context;
pub mod cpu;
pub mod gdt;
pub mod idt;
pub mod pic;
pub mod pit;
pub mod tss;

/// Install the kernel descriptor tables while maskable interrupts remain disabled.
pub unsafe fn early_init(kernel_stack_top: u32) -> bool {
    gdt::init();
    tss::init(kernel_stack_top);
    idt::init();
    pic::init()
}
