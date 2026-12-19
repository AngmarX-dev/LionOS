//! 8259 PIC setup and interrupt acknowledgement.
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
    outb(MASTER_COMMAND, 0x11); io_wait();
    outb(SLAVE_COMMAND, 0x11); io_wait();

    outb(MASTER_DATA, MASTER_VECTOR_OFFSET); io_wait();
    outb(SLAVE_DATA, SLAVE_VECTOR_OFFSET); io_wait();

    outb(MASTER_DATA, 0x04); io_wait();
    outb(SLAVE_DATA, 0x02); io_wait();

    outb(MASTER_DATA, 0x01); io_wait();
    outb(SLAVE_DATA, 0x01); io_wait();

    // Keep every legacy IRQ masked until the kernel explicitly enables a source.
    outb(MASTER_DATA, 0xFF);
    outb(SLAVE_DATA, 0xFF);

    inb(MASTER_DATA) == 0xFF && inb(SLAVE_DATA) == 0xFF
}

/// Return the required EOI port order without performing hardware I/O.
pub const fn eoi_ports(irq: u8) -> Option<(u16, Option<u16>)> {
    if irq < 8 {
        Some((MASTER_COMMAND, None))
    } else if irq < 16 {
        Some((SLAVE_COMMAND, Some(MASTER_COMMAND)))
    } else {
        None
    }
}

/// Acknowledge an in-service legacy IRQ. Slave IRQs must be acknowledged first.
pub unsafe fn send_eoi(irq: u8) -> bool {
    match eoi_ports(irq) {
        Some((first, second)) => {
            outb(first, 0x20);
            if let Some(port) = second {
                outb(port, 0x20);
            }
            true
        }
        None => false,
    }
}

/// Read back the current master/slave masks for diagnostics.
pub unsafe fn masks() -> (u8, u8) {
    (inb(MASTER_DATA), inb(SLAVE_DATA))
}
