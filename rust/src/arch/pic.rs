//! 8259 Programmable Interrupt Controller setup.
//! The PIC is remapped and fully masked. IRQ handlers/EOI are not enabled yet.
use core::arch::asm;

const MASTER_COMMAND: u16 = 0x20;
const MASTER_DATA: u16 = 0x21;
const SLAVE_COMMAND: u16 = 0xA0;
const SLAVE_DATA: u16 = 0xA1;
const MASTER_VECTOR_OFFSET: u8 = 0x20;
const SLAVE_VECTOR_OFFSET: u8 = 0x28;

#[inline]
unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
}

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags));
    value
}

#[inline]
unsafe fn io_wait() {
    // Port 0x80 is the conventional legacy ISA delay port.
    asm!("out 0x80, al", in("al") 0u8, options(nomem, nostack, preserves_flags));
}

/// Remap both 8259 PICs and mask all 16 IRQ lines. Does not execute STI.
pub unsafe fn init() -> bool {
    // Start initialization sequence (cascade mode, ICW4 required).
    outb(MASTER_COMMAND, 0x11); io_wait();
    outb(SLAVE_COMMAND, 0x11); io_wait();

    // New vector offsets: master 0x20-0x27, slave 0x28-0x2F.
    outb(MASTER_DATA, MASTER_VECTOR_OFFSET); io_wait();
    outb(SLAVE_DATA, SLAVE_VECTOR_OFFSET); io_wait();

    // Tell master a slave is connected to IRQ2; tell slave its cascade identity.
    outb(MASTER_DATA, 0x04); io_wait();
    outb(SLAVE_DATA, 0x02); io_wait();

    // 8086/88 mode.
    outb(MASTER_DATA, 0x01); io_wait();
    outb(SLAVE_DATA, 0x01); io_wait();

    // Keep every legacy IRQ masked until IDT stubs and EOI handling are ready.
    outb(MASTER_DATA, 0xFF);
    outb(SLAVE_DATA, 0xFF);

    inb(MASTER_DATA) == 0xFF && inb(SLAVE_DATA) == 0xFF
}

/// Read back the current master/slave masks for diagnostics.
pub unsafe fn masks() -> (u8, u8) {
    (inb(MASTER_DATA), inb(SLAVE_DATA))
}
