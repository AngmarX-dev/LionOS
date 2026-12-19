//! 8259 PIC setup, mask management, and interrupt acknowledgement.
use core::arch::asm;

const MASTER_COMMAND: u16 = 0x20;
const MASTER_DATA: u16 = 0x21;
const SLAVE_COMMAND: u16 = 0xA0;
const SLAVE_DATA: u16 = 0xA1;
const MASTER_VECTOR_OFFSET: u8 = 0x20;
const SLAVE_VECTOR_OFFSET: u8 = 0x28;
const CASCADE_IRQ: u8 = 2;
const CASCADE_MASK: u8 = 1 << CASCADE_IRQ;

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

/// Disable local maskable interrupts and return the previous EFLAGS value.
///
/// This protects PIC mask read/modify/write sequences from local IRQ
/// reentrancy. It is not an SMP lock; callers must not use this API for
/// concurrent access from multiple CPUs until a global PIC lock exists.
#[inline]
unsafe fn irq_save_disable() -> u32 {
    let flags: u32;
    asm!("pushfd", "pop {0:e}", "cli", out(reg) flags, options(nomem));
    flags
}

#[inline]
unsafe fn irq_restore(flags: u32) {
    asm!("push {0:e}", "popfd", in(reg) flags, options(nomem));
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

/// Calculate a valid pair of PIC masks without performing hardware I/O.
///
/// Slave IRQs require master cascade IRQ2 to be unmasked. The cascade cannot
/// be masked while any slave IRQ remains enabled. Invalid IRQs and attempts
/// to violate this invariant return None.
pub const fn mask_transition(
    master: u8,
    slave: u8,
    irq: u8,
    masked: bool,
) -> Option<(u8, u8)> {
    if irq >= 16 {
        return None;
    }

    if irq < 8 {
        if irq == CASCADE_IRQ && masked && slave != 0xFF {
            return None;
        }
        let bit = 1u8 << irq;
        let next_master = if masked { master | bit } else { master & !bit };
        Some((next_master, slave))
    } else {
        let bit = 1u8 << (irq - 8);
        let next_slave = if masked { slave | bit } else { slave & !bit };
        let next_master = if next_slave == 0xFF {
            master | CASCADE_MASK
        } else {
            master & !CASCADE_MASK
        };
        Some((next_master, next_slave))
    }
}

/// Set one IRQ mask bit while preserving the previous CPU interrupt state.
///
/// This is safe against local interrupt reentrancy on the bootstrap CPU. It
/// is intentionally not advertised as SMP-safe; AP startup and a global PIC
/// synchronization primitive must precede multi-CPU use.
pub unsafe fn set_irq_mask(irq: u8, masked: bool) -> bool {
    let flags = irq_save_disable();
    let master = inb(MASTER_DATA);
    let slave = inb(SLAVE_DATA);
    let transition = mask_transition(master, slave, irq, masked);

    let result = if let Some((next_master, next_slave)) = transition {
        if irq >= 8 && !masked {
            // Open the cascade before allowing a slave interrupt through.
            if next_master != master {
                outb(MASTER_DATA, next_master);
            }
            if next_slave != slave {
                outb(SLAVE_DATA, next_slave);
            }
        } else if irq >= 8 {
            // Block the slave source before possibly closing the cascade.
            if next_slave != slave {
                outb(SLAVE_DATA, next_slave);
            }
            if next_master != master {
                outb(MASTER_DATA, next_master);
            }
        } else if next_master != master {
            outb(MASTER_DATA, next_master);
        }
        true
    } else {
        false
    };

    irq_restore(flags);
    result
}

/// Mask one legacy IRQ. Returns false for an invalid IRQ or unsafe cascade change.
pub unsafe fn mask_irq(irq: u8) -> bool {
    set_irq_mask(irq, true)
}

/// Unmask one legacy IRQ. Slave IRQs automatically open master cascade IRQ2.
pub unsafe fn unmask_irq(irq: u8) -> bool {
    set_irq_mask(irq, false)
}

/// Return whether an IRQ is masked, or None for an invalid IRQ number.
pub unsafe fn is_masked(irq: u8) -> Option<bool> {
    if irq >= 16 {
        return None;
    }
    let flags = irq_save_disable();
    let value = if irq < 8 {
        inb(MASTER_DATA) & (1u8 << irq) != 0
    } else {
        inb(SLAVE_DATA) & (1u8 << (irq - 8)) != 0
    };
    irq_restore(flags);
    Some(value)
}

/// Read back the current master/slave masks for diagnostics.
pub unsafe fn masks() -> (u8, u8) {
    let flags = irq_save_disable();
    let result = (inb(MASTER_DATA), inb(SLAVE_DATA));
    irq_restore(flags);
    result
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
