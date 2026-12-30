//! Early x86 architecture initialization for the freestanding Rust kernel.
pub mod context;
pub mod cpu;
pub mod apic;
pub mod ioapic;
pub mod gdt;
pub mod idt;
pub mod keyboard;
pub mod pic;
pub mod pit;
pub mod rtc;
pub mod tss;
pub mod uart;

/// Install the kernel descriptor tables while maskable interrupts remain disabled.
#[must_use = "GDT, TSS, IDT, and PIC initialization must succeed before interrupt delivery is enabled"]
pub(crate) unsafe fn early_init(stack_bottom: u32, stack_top: u32) -> bool {
    crate::serial_write("[TRACE] early_init: entering GDT setup\n");
    gdt::init();
    crate::serial_write("[TRACE] early_init: GDT setup returned\n");
    if !tss::init(stack_bottom, stack_top) {
        crate::serial_write("[FAIL] early_init: TSS rejected the bootstrap stack or I/O isolation policy\n");
        return false;
    }
    crate::serial_write("[TRACE] early_init: TSS setup returned\n");
    crate::serial_write("[ OK ] TSS I/O bitmap boundary denies ring-3 port access\n");
    idt::init();
    crate::serial_write("[TRACE] early_init: IDT setup returned\n");
    let pic_ready = pic::init();
    crate::serial_write("[TRACE] early_init: PIC setup returned\n");
    pic_ready
}
