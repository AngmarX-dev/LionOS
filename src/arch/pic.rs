//! 8259 PIC setup, mask management, and interrupt acknowledgement.
use core::arch::asm;
use crate::sync::IrqSpinLock;

const MASTER_COMMAND: u16 = 0x20;
const MASTER_DATA: u16 = 0x21;
const SLAVE_COMMAND: u16 = 0xA0;
const SLAVE_DATA: u16 = 0xA1;
const MASTER_VECTOR_OFFSET: u8 = 0x20;
const SLAVE_VECTOR_OFFSET: u8 = 0x28;
const CASCADE_IRQ: u8 = 2;
const CASCADE_MASK: u8 = 1 << CASCADE_IRQ;

/// The 8259 pair exposes exactly sixteen addressable IRQ lines.
const fn legacy_irq_number_valid(irq: u8) -> bool { irq < 16 }

/// Exhaust the u8 input domain so invalid IRQ values can never alias a PIC line.
const fn legacy_irq_number_domain_is_exact() -> bool {
    let mut value = 0u16;
    while value <= u8::MAX as u16 {
        if legacy_irq_number_valid(value as u8) != (value < 16) { return false; }
        value += 1;
    }
    true
}

const _: [(); 1] = [(); legacy_irq_number_domain_is_exact() as usize];

// OCW3 read-register selection: bit 3 enables register selection, bit 1
// requests a read, and bit 0 selects ISR (1) or IRR (0).
const OCW3_READ_IRR: u8 = 0x0A;
const OCW3_READ_ISR: u8 = 0x0B;

// CLI excludes same-CPU reentrancy only. This lock serializes the shared
// legacy controller's mask, ISR-selection and EOI port transactions globally.
static PIC_ACCESS_LOCK: IrqSpinLock<()> = IrqSpinLock::new(());

const _: [(); 1] = [(); ((OCW3_READ_IRR & 0x0B) == 0x0A) as usize];
const _: [(); 1] = [(); ((OCW3_READ_ISR & 0x0B) == 0x0B) as usize];
const _: [(); 1] = [(); ((OCW3_READ_IRR ^ OCW3_READ_ISR) == 1) as usize];

// Port I/O is externally observable and must stay ordered with surrounding
// memory operations. In particular, device-handler state publication must not
// move past the PIC EOI that completes the interrupt. Deliberately omit
// options(nomem): the default asm memory effect is the compiler ordering fence.
#[inline]
unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nostack, preserves_flags));
}

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", in("dx") port, out("al") value, options(nostack, preserves_flags));
    value
}

#[inline]
unsafe fn io_wait() {
    // Port 0x80 is the conventional legacy ISA delay port.
    asm!("out 0x80, al", in("al") 0u8, options(nostack, preserves_flags));
}

/// Disable local maskable interrupts and return the previous EFLAGS value.
///
/// This protects local IRQ state. PIC register access itself is serialized
/// separately by `PIC_ACCESS_LOCK`; this helper alone is not an SMP lock.
#[inline]
pub(crate) unsafe fn irq_save_disable() -> u32 {
    let flags: u32;
    // CLI is an asynchronous-execution boundary: do not let ordinary memory
    // operations move across the point where local interrupt delivery stops.
    asm!("pushfd", "pop {0:e}", "cli", out(reg) flags);
    flags
}

#[inline]
pub(crate) unsafe fn irq_restore(flags: u32) {
    // This helper owns only IF. Restoring the complete EFLAGS snapshot with
    // POPFD could also restore unrelated status/control flags such as DF.
    // Keep interrupt delivery disabled unless it was enabled on entry.
    if flags & (1 << 9) != 0 {
        // Preserve the compiler ordering boundary while resuming IRQ delivery.
        asm!("sti");
    }
}


/// Force both legacy PICs into the all-masked state, closing slave sources
/// before the master cascade. Return the observed masks after ordered writes.
unsafe fn force_all_masked() -> (u8, u8) {
    outb(SLAVE_DATA, 0xFF);
    io_wait();
    outb(MASTER_DATA, 0xFF);
    io_wait();
    (inb(MASTER_DATA), inb(SLAVE_DATA))
}

const fn masks_fully_closed(master: u8, slave: u8) -> bool {
    master == 0xFF && slave == 0xFF
}

const _: [(); 1] = [(); masks_fully_closed(0xFF, 0xFF) as usize];
const _: [(); 0] = [(); masks_fully_closed(0xFE, 0xFF) as usize];
const _: [(); 0] = [(); masks_fully_closed(0xFF, 0xFE) as usize];

// A failed mask readback gets at most two ordered close-and-verify attempts.
// The final observed pair is returned so callers never treat an unchecked
// second write as proof that the controller reached the fail-closed state.
const PIC_FAIL_CLOSED_RETRY_LIMIT: u8 = 2;
const _: [(); 1] = [(); (PIC_FAIL_CLOSED_RETRY_LIMIT == 2) as usize];

fn force_all_masked_with_retry_using<F>(mut close_and_read: F) -> (u8, u8)
where
    F: FnMut() -> (u8, u8),
{
    let mut observed = (0, 0);
    let mut attempt = 0;
    while attempt < PIC_FAIL_CLOSED_RETRY_LIMIT {
        observed = close_and_read();
        if masks_fully_closed(observed.0, observed.1) {
            break;
        }
        attempt += 1;
    }
    observed
}

unsafe fn force_all_masked_with_retry() -> (u8, u8) {
    force_all_masked_with_retry_using(|| unsafe { force_all_masked() })
}

/// Verify the bounded recovery state machine without touching PIC hardware.
pub(crate) fn fail_closed_retry_self_test() -> bool {
    use core::cell::Cell;

    let calls = Cell::new(0u8);
    let immediate = force_all_masked_with_retry_using(|| {
        calls.set(calls.get() + 1);
        (0xFF, 0xFF)
    });
    if immediate != (0xFF, 0xFF) || calls.get() != 1 {
        return false;
    }

    calls.set(0);
    let recovered = force_all_masked_with_retry_using(|| {
        let attempt = calls.get();
        calls.set(attempt + 1);
        if attempt == 0 { (0xFE, 0xFF) } else { (0xFF, 0xFF) }
    });
    if recovered != (0xFF, 0xFF) || calls.get() != 2 {
        return false;
    }

    calls.set(0);
    let exhausted = force_all_masked_with_retry_using(|| {
        let attempt = calls.get();
        calls.set(attempt + 1);
        if attempt == 0 { (0xFE, 0xFF) } else { (0xFF, 0xFE) }
    });
    exhausted == (0xFF, 0xFE) && calls.get() == PIC_FAIL_CLOSED_RETRY_LIMIT
}

/// Exercise global PIC-port serialization without touching hardware.
pub(crate) fn access_lock_self_test() -> bool {
    let flags = unsafe { irq_save_disable() };
    let result = match PIC_ACCESS_LOCK.try_lock() {
        Some(guard) => {
            let contention_preserved = PIC_ACCESS_LOCK.is_locked()
                && PIC_ACCESS_LOCK.try_lock().is_none()
                && PIC_ACCESS_LOCK.is_locked();
            drop(guard);
            contention_preserved && !PIC_ACCESS_LOCK.is_locked()
        }
        None => false,
    };
    unsafe { irq_restore(flags); }
    result
}

/// Remap both 8259 PICs and mask all 16 IRQ lines.
///
/// Local maskable interrupts remain disabled on return. Reinitialization can
/// occur while an IRQ is pending; restoring a previously set IF here could
/// deliver that IRQ before the caller has completed the surrounding hardware
/// setup. The caller explicitly enables interrupts after all required devices
/// and handlers are ready.
#[must_use = "PIC remapping must be verified before enabling interrupt delivery"]
pub(crate) unsafe fn init() -> bool {
    let access_guard = PIC_ACCESS_LOCK.lock();

    outb(MASTER_COMMAND, 0x11);
    io_wait();
    outb(SLAVE_COMMAND, 0x11);
    io_wait();

    outb(MASTER_DATA, MASTER_VECTOR_OFFSET);
    io_wait();
    outb(SLAVE_DATA, SLAVE_VECTOR_OFFSET);
    io_wait();

    outb(MASTER_DATA, 0x04);
    io_wait();
    outb(SLAVE_DATA, 0x02);
    io_wait();

    outb(MASTER_DATA, 0x01);
    io_wait();
    outb(SLAVE_DATA, 0x01);
    io_wait();

    // Keep every legacy IRQ masked until the kernel explicitly enables a source.
    outb(MASTER_DATA, 0xFF);
    outb(SLAVE_DATA, 0xFF);

    let master = inb(MASTER_DATA);
    let slave = inb(SLAVE_DATA);
    let initially_closed = masks_fully_closed(master, slave);

    // A failed readback must not leave a partially open interrupt controller.
    // Close slave sources first, then the master cascade, and verify the
    // fail-closed state once more before reporting initialization failure.
    let retry_masks = if initially_closed {
        None
    } else {
        Some(force_all_masked_with_retry())
    };

    // Release the shared controller lock before potentially slow UART output.
    // Keep local maskable interrupts disabled until the caller finishes setup.
    let _ = unsafe { access_guard.unlock_keep_irqs_disabled() };

    crate::serial_write("[TRACE] PIC: begin remap\n");
    crate::serial_write("[TRACE] PIC: ICWs complete\n");
    crate::serial_write("[TRACE] PIC: masks written\n");
    crate::serial_write("[TRACE] PIC: mask readback master=");
    crate::serial_hex(master as u32);
    crate::serial_write(" slave=");
    crate::serial_hex(slave as u32);
    crate::serial_write("\n");

    match retry_masks {
        None => true,
        Some((retry_master, retry_slave)) => {
            crate::serial_write("[WARN] PIC: mask readback mismatch; retrying fail-closed masks\n");
            crate::serial_write("[TRACE] PIC: fail-closed readback master=");
            crate::serial_hex(retry_master as u32);
            crate::serial_write(" slave=");
            crate::serial_hex(retry_slave as u32);
            crate::serial_write("\n");
            false
        }
    }
}

/// Calculate a valid pair of PIC masks without performing hardware I/O.
///
/// Slave IRQs require master cascade IRQ2 to be unmasked. The cascade cannot
/// be masked while any slave IRQ remains enabled. Invalid IRQs and attempts
/// to violate this invariant return None.
pub const fn mask_transition(master: u8, slave: u8, irq: u8, masked: bool) -> Option<(u8, u8)> {
    // Refuse to propagate an already-invalid cascade configuration. Without
    // this guard, changing an unrelated IRQ could preserve a masked master
    // cascade while one or more slave IRQs remain unmasked.
    if !legacy_irq_number_valid(irq) || (master & CASCADE_MASK != 0 && slave != 0xFF) {
        return None;
    }
    if irq < 8 {
        if irq == CASCADE_IRQ && masked && slave != 0xFF { return None; }
        let bit = 1u8 << irq;
        let next_master = if masked { master | bit } else { master & !bit };
        Some((next_master, slave))
    } else {
        let bit = 1u8 << (irq - 8);
        let next_slave = if masked { slave | bit } else { slave & !bit };
        let next_master = if next_slave == 0xFF { master | CASCADE_MASK } else { master & !CASCADE_MASK };
        Some((next_master, next_slave))
    }
}

/// Set one IRQ mask bit while preserving the previous CPU interrupt state.
///
/// The global IRQ-safe access lock serializes this operation with every
/// other PIC transaction, including callers running on different CPUs. This
/// protects controller register state; it does not provide APIC routing or
/// make the legacy 8259 a complete SMP interrupt controller.
// Compile-time regression coverage for the cascade-aware mask transition.
const fn mask_transition_matches(
    master: u8,
    slave: u8,
    irq: u8,
    masked: bool,
    expected_master: u8,
    expected_slave: u8,
    expected_present: bool,
) -> bool {
    match mask_transition(master, slave, irq, masked) {
        Some((actual_master, actual_slave)) => {
            expected_present
                && actual_master == expected_master
                && actual_slave == expected_slave
        }
        None => !expected_present,
    }
}

// Enabling a slave IRQ must open the master cascade; disabling the last
// enabled slave IRQ must close it again. Directly masking IRQ2 is forbidden
// while any slave line remains enabled.
const _: [(); 1] = [(); mask_transition_matches(0xFF, 0xFF, 10, false, 0xFB, 0xFB, true) as usize];
const _: [(); 1] = [(); mask_transition_matches(0xFB, 0xFB, 10, true, 0xFF, 0xFF, true) as usize];
const _: [(); 1] = [(); mask_transition_matches(0xFB, 0xFE, 2, true, 0, 0, false) as usize];
const _: [(); 1] = [(); mask_transition_matches(0xFF, 0xFE, 0, false, 0, 0, false) as usize];
const _: [(); 1] = [(); mask_transition_matches(0xFF, 0xFF, 16, false, 0, 0, false) as usize];
const _: [(); 1] = [(); mask_transition_matches(0xFF, 0xFF, 0, false, 0xFE, 0xFF, true) as usize];

// Starting from the fully masked state, every individual IRQ must be
// unmaskable and maskable again without changing unrelated lines. This
// includes the cascade line itself when no slave IRQ is enabled.
const fn every_irq_round_trip_valid() -> bool {
    let mut irq = 0u8;
    while irq < 16 {
        let Some((unmasked_master, unmasked_slave)) =
            mask_transition(0xFF, 0xFF, irq, false)
        else {
            return false;
        };
        let expected_master = if irq >= 8 || irq == CASCADE_IRQ {
            0xFB
        } else {
            0xFF & !(1u8 << irq)
        };
        let expected_slave = if irq >= 8 {
            0xFF & !(1u8 << (irq - 8))
        } else {
            0xFF
        };
        if unmasked_master != expected_master || unmasked_slave != expected_slave {
            return false;
        }
        let Some((masked_master, masked_slave)) =
            mask_transition(unmasked_master, unmasked_slave, irq, true)
        else {
            return false;
        };
        if masked_master != 0xFF || masked_slave != 0xFF {
            return false;
        }
        irq += 1;
    }
    true
}

const _: [(); 1] = [(); every_irq_round_trip_valid() as usize];

/// Verify that a mask transition changes only its requested line and, when
/// required, the shared master cascade gate. All unrelated IRQ bits must stay
/// untouched even when the incoming mask pair already has other lines enabled.
const fn transition_preserves_unrelated_lines(
    master: u8,
    slave: u8,
    irq: u8,
    masked: bool,
) -> bool {
    let (next_master, next_slave) = match mask_transition(master, slave, irq, masked) {
        Some(next) => next,
        None => return false,
    };
    let mut line = 0u8;
    while line < 16 {
        if line != irq && line != CASCADE_IRQ {
            let unchanged = if line < 8 {
                (master ^ next_master) & (1u8 << line) == 0
            } else {
                (slave ^ next_slave) & (1u8 << (line - 8)) == 0
            };
            if !unchanged { return false; }
        }
        line += 1;
    }
    // A live slave line must never be stranded behind a masked cascade.
    next_slave == 0xFF || next_master & CASCADE_MASK == 0
}

const _: [(); 1] = [(); transition_preserves_unrelated_lines(0xFA, 0xFD, 0, true) as usize];
const _: [(); 1] = [(); transition_preserves_unrelated_lines(0xFB, 0xFD, 9, true) as usize];
const _: [(); 1] = [(); transition_preserves_unrelated_lines(0xFF, 0xFF, 10, false) as usize];
const _: [(); 1] = [(); transition_preserves_unrelated_lines(0xFB, 0xF9, 2, false) as usize];

/// Check the mask transition across representative valid controller states,
/// every IRQ line, and both requested mask directions. The sole rejected
/// operation is closing IRQ2 while a slave line remains enabled.
const fn mask_transition_matrix_valid() -> bool {
    let mut state = 0u8;
    while state < 4 {
        let (master, slave) = match state {
            0 => (0xFF, 0xFF),
            1 => (0xFB, 0xFD),
            2 => (0xFA, 0xA5),
            _ => (0xF3, 0x00),
        };
        let mut irq = 0u8;
        while irq < 16 {
            let mut direction = 0u8;
            while direction < 2 {
                let masked = direction != 0;
                match mask_transition(master, slave, irq, masked) {
                    Some(_) => {
                        if !transition_preserves_unrelated_lines(master, slave, irq, masked) {
                            return false;
                        }
                    }
                    None => {
                        if irq != CASCADE_IRQ || !masked || slave == 0xFF {
                            return false;
                        }
                    }
                }
                direction += 1;
            }
            irq += 1;
        }
        state += 1;
    }
    true
}

const _: [(); 1] = [(); mask_transition_matrix_valid() as usize];

/// Check one complete master-mask slice against all slave masks, IRQs, and
/// both transition directions. Separate const assertions keep each evaluation
/// below the compiler's long-running-constant-evaluation threshold while
/// preserving exhaustive coverage of the complete 16-bit controller state.
const fn mask_transition_master_slice_is_exact(master: u8) -> bool {
    let mut slave_value = 0u16;
    while slave_value <= u8::MAX as u16 {
        let slave = slave_value as u8;
        let incoming_valid = master & CASCADE_MASK == 0 || slave == 0xFF;
        let mut irq = 0u8;
        while irq < 16 {
            let mut direction = 0u8;
            while direction < 2 {
                let masked = direction != 0;
                let should_reject = !incoming_valid
                    || (irq == CASCADE_IRQ && masked && slave != 0xFF);
                if should_reject {
                    if mask_transition(master, slave, irq, masked).is_some() {
                        return false;
                    }
                } else {
                    let (expected_master, expected_slave) = if irq < 8 {
                        let bit = 1u8 << irq;
                        (
                            if masked { master | bit } else { master & !bit },
                            slave,
                        )
                    } else {
                        let bit = 1u8 << (irq - 8);
                        let next_slave = if masked { slave | bit } else { slave & !bit };
                        let next_master = if next_slave == 0xFF {
                            master | CASCADE_MASK
                        } else {
                            master & !CASCADE_MASK
                        };
                        (next_master, next_slave)
                    };
                    match mask_transition(master, slave, irq, masked) {
                        Some((actual_master, actual_slave))
                            if actual_master == expected_master
                                && actual_slave == expected_slave => {}
                        _ => return false,
                    }
                }
                direction += 1;
            }
            irq += 1;
        }
        slave_value += 1;
    }
    true
}

macro_rules! assert_pic_master_slice {
    ($master:expr) => {
        const _: [(); 1] = [(); mask_transition_master_slice_is_exact($master) as usize];
    };
}

assert_pic_master_slice!(0);
assert_pic_master_slice!(1);
assert_pic_master_slice!(2);
assert_pic_master_slice!(3);
assert_pic_master_slice!(4);
assert_pic_master_slice!(5);
assert_pic_master_slice!(6);
assert_pic_master_slice!(7);
assert_pic_master_slice!(8);
assert_pic_master_slice!(9);
assert_pic_master_slice!(10);
assert_pic_master_slice!(11);
assert_pic_master_slice!(12);
assert_pic_master_slice!(13);
assert_pic_master_slice!(14);
assert_pic_master_slice!(15);
assert_pic_master_slice!(16);
assert_pic_master_slice!(17);
assert_pic_master_slice!(18);
assert_pic_master_slice!(19);
assert_pic_master_slice!(20);
assert_pic_master_slice!(21);
assert_pic_master_slice!(22);
assert_pic_master_slice!(23);
assert_pic_master_slice!(24);
assert_pic_master_slice!(25);
assert_pic_master_slice!(26);
assert_pic_master_slice!(27);
assert_pic_master_slice!(28);
assert_pic_master_slice!(29);
assert_pic_master_slice!(30);
assert_pic_master_slice!(31);
assert_pic_master_slice!(32);
assert_pic_master_slice!(33);
assert_pic_master_slice!(34);
assert_pic_master_slice!(35);
assert_pic_master_slice!(36);
assert_pic_master_slice!(37);
assert_pic_master_slice!(38);
assert_pic_master_slice!(39);
assert_pic_master_slice!(40);
assert_pic_master_slice!(41);
assert_pic_master_slice!(42);
assert_pic_master_slice!(43);
assert_pic_master_slice!(44);
assert_pic_master_slice!(45);
assert_pic_master_slice!(46);
assert_pic_master_slice!(47);
assert_pic_master_slice!(48);
assert_pic_master_slice!(49);
assert_pic_master_slice!(50);
assert_pic_master_slice!(51);
assert_pic_master_slice!(52);
assert_pic_master_slice!(53);
assert_pic_master_slice!(54);
assert_pic_master_slice!(55);
assert_pic_master_slice!(56);
assert_pic_master_slice!(57);
assert_pic_master_slice!(58);
assert_pic_master_slice!(59);
assert_pic_master_slice!(60);
assert_pic_master_slice!(61);
assert_pic_master_slice!(62);
assert_pic_master_slice!(63);
assert_pic_master_slice!(64);
assert_pic_master_slice!(65);
assert_pic_master_slice!(66);
assert_pic_master_slice!(67);
assert_pic_master_slice!(68);
assert_pic_master_slice!(69);
assert_pic_master_slice!(70);
assert_pic_master_slice!(71);
assert_pic_master_slice!(72);
assert_pic_master_slice!(73);
assert_pic_master_slice!(74);
assert_pic_master_slice!(75);
assert_pic_master_slice!(76);
assert_pic_master_slice!(77);
assert_pic_master_slice!(78);
assert_pic_master_slice!(79);
assert_pic_master_slice!(80);
assert_pic_master_slice!(81);
assert_pic_master_slice!(82);
assert_pic_master_slice!(83);
assert_pic_master_slice!(84);
assert_pic_master_slice!(85);
assert_pic_master_slice!(86);
assert_pic_master_slice!(87);
assert_pic_master_slice!(88);
assert_pic_master_slice!(89);
assert_pic_master_slice!(90);
assert_pic_master_slice!(91);
assert_pic_master_slice!(92);
assert_pic_master_slice!(93);
assert_pic_master_slice!(94);
assert_pic_master_slice!(95);
assert_pic_master_slice!(96);
assert_pic_master_slice!(97);
assert_pic_master_slice!(98);
assert_pic_master_slice!(99);
assert_pic_master_slice!(100);
assert_pic_master_slice!(101);
assert_pic_master_slice!(102);
assert_pic_master_slice!(103);
assert_pic_master_slice!(104);
assert_pic_master_slice!(105);
assert_pic_master_slice!(106);
assert_pic_master_slice!(107);
assert_pic_master_slice!(108);
assert_pic_master_slice!(109);
assert_pic_master_slice!(110);
assert_pic_master_slice!(111);
assert_pic_master_slice!(112);
assert_pic_master_slice!(113);
assert_pic_master_slice!(114);
assert_pic_master_slice!(115);
assert_pic_master_slice!(116);
assert_pic_master_slice!(117);
assert_pic_master_slice!(118);
assert_pic_master_slice!(119);
assert_pic_master_slice!(120);
assert_pic_master_slice!(121);
assert_pic_master_slice!(122);
assert_pic_master_slice!(123);
assert_pic_master_slice!(124);
assert_pic_master_slice!(125);
assert_pic_master_slice!(126);
assert_pic_master_slice!(127);
assert_pic_master_slice!(128);
assert_pic_master_slice!(129);
assert_pic_master_slice!(130);
assert_pic_master_slice!(131);
assert_pic_master_slice!(132);
assert_pic_master_slice!(133);
assert_pic_master_slice!(134);
assert_pic_master_slice!(135);
assert_pic_master_slice!(136);
assert_pic_master_slice!(137);
assert_pic_master_slice!(138);
assert_pic_master_slice!(139);
assert_pic_master_slice!(140);
assert_pic_master_slice!(141);
assert_pic_master_slice!(142);
assert_pic_master_slice!(143);
assert_pic_master_slice!(144);
assert_pic_master_slice!(145);
assert_pic_master_slice!(146);
assert_pic_master_slice!(147);
assert_pic_master_slice!(148);
assert_pic_master_slice!(149);
assert_pic_master_slice!(150);
assert_pic_master_slice!(151);
assert_pic_master_slice!(152);
assert_pic_master_slice!(153);
assert_pic_master_slice!(154);
assert_pic_master_slice!(155);
assert_pic_master_slice!(156);
assert_pic_master_slice!(157);
assert_pic_master_slice!(158);
assert_pic_master_slice!(159);
assert_pic_master_slice!(160);
assert_pic_master_slice!(161);
assert_pic_master_slice!(162);
assert_pic_master_slice!(163);
assert_pic_master_slice!(164);
assert_pic_master_slice!(165);
assert_pic_master_slice!(166);
assert_pic_master_slice!(167);
assert_pic_master_slice!(168);
assert_pic_master_slice!(169);
assert_pic_master_slice!(170);
assert_pic_master_slice!(171);
assert_pic_master_slice!(172);
assert_pic_master_slice!(173);
assert_pic_master_slice!(174);
assert_pic_master_slice!(175);
assert_pic_master_slice!(176);
assert_pic_master_slice!(177);
assert_pic_master_slice!(178);
assert_pic_master_slice!(179);
assert_pic_master_slice!(180);
assert_pic_master_slice!(181);
assert_pic_master_slice!(182);
assert_pic_master_slice!(183);
assert_pic_master_slice!(184);
assert_pic_master_slice!(185);
assert_pic_master_slice!(186);
assert_pic_master_slice!(187);
assert_pic_master_slice!(188);
assert_pic_master_slice!(189);
assert_pic_master_slice!(190);
assert_pic_master_slice!(191);
assert_pic_master_slice!(192);
assert_pic_master_slice!(193);
assert_pic_master_slice!(194);
assert_pic_master_slice!(195);
assert_pic_master_slice!(196);
assert_pic_master_slice!(197);
assert_pic_master_slice!(198);
assert_pic_master_slice!(199);
assert_pic_master_slice!(200);
assert_pic_master_slice!(201);
assert_pic_master_slice!(202);
assert_pic_master_slice!(203);
assert_pic_master_slice!(204);
assert_pic_master_slice!(205);
assert_pic_master_slice!(206);
assert_pic_master_slice!(207);
assert_pic_master_slice!(208);
assert_pic_master_slice!(209);
assert_pic_master_slice!(210);
assert_pic_master_slice!(211);
assert_pic_master_slice!(212);
assert_pic_master_slice!(213);
assert_pic_master_slice!(214);
assert_pic_master_slice!(215);
assert_pic_master_slice!(216);
assert_pic_master_slice!(217);
assert_pic_master_slice!(218);
assert_pic_master_slice!(219);
assert_pic_master_slice!(220);
assert_pic_master_slice!(221);
assert_pic_master_slice!(222);
assert_pic_master_slice!(223);
assert_pic_master_slice!(224);
assert_pic_master_slice!(225);
assert_pic_master_slice!(226);
assert_pic_master_slice!(227);
assert_pic_master_slice!(228);
assert_pic_master_slice!(229);
assert_pic_master_slice!(230);
assert_pic_master_slice!(231);
assert_pic_master_slice!(232);
assert_pic_master_slice!(233);
assert_pic_master_slice!(234);
assert_pic_master_slice!(235);
assert_pic_master_slice!(236);
assert_pic_master_slice!(237);
assert_pic_master_slice!(238);
assert_pic_master_slice!(239);
assert_pic_master_slice!(240);
assert_pic_master_slice!(241);
assert_pic_master_slice!(242);
assert_pic_master_slice!(243);
assert_pic_master_slice!(244);
assert_pic_master_slice!(245);
assert_pic_master_slice!(246);
assert_pic_master_slice!(247);
assert_pic_master_slice!(248);
assert_pic_master_slice!(249);
assert_pic_master_slice!(250);
assert_pic_master_slice!(251);
assert_pic_master_slice!(252);
assert_pic_master_slice!(253);
assert_pic_master_slice!(254);
assert_pic_master_slice!(255);




// Keep the cascade open while any slave IRQ remains enabled, including when
// multiple slave lines are enabled and then masked in different orders.
const _: [(); 1] = [(); mask_transition_matches(0xFF, 0xFF, 9, false, 0xFB, 0xFD, true) as usize];
const _: [(); 1] = [(); mask_transition_matches(0xFB, 0xFD, 10, false, 0xFB, 0xF9, true) as usize];
const _: [(); 1] = [(); mask_transition_matches(0xFB, 0xF9, 9, true, 0xFB, 0xFB, true) as usize];
const _: [(); 1] = [(); mask_transition_matches(0xFB, 0xFB, 10, true, 0xFF, 0xFF, true) as usize];
// Masking an unrelated master IRQ must preserve an active slave cascade.
const _: [(); 1] = [(); mask_transition_matches(0xFA, 0xFD, 0, true, 0xFB, 0xFD, true) as usize];
// The cascade itself cannot be masked until every slave line is masked.
const _: [(); 1] = [(); mask_transition_matches(0xFB, 0xF9, 2, true, 0, 0, false) as usize];

/// Confirm that hardware accepted the exact master/slave mask pair.
pub const fn mask_pair_matches(expected_master: u8, expected_slave: u8, actual_master: u8, actual_slave: u8) -> bool {
    expected_master == actual_master && expected_slave == actual_slave
}

const _: [(); 1] = [(); mask_pair_matches(0xFB, 0xFD, 0xFB, 0xFD) as usize];
const _: [(); 1] = [(); (!mask_pair_matches(0xFB, 0xFD, 0xFF, 0xFD)) as usize];
const _: [(); 1] = [(); (!mask_pair_matches(0xFB, 0xFD, 0xFB, 0xFF)) as usize];

/// Update a legacy IRQ mask while preserving the PIC cascade invariant.
///
/// # Safety
/// The caller must execute with permission to access the PIC I/O ports, and
/// the PIC must already be initialized. A global IRQ-safe lock serializes all
/// register transactions across CPUs; invalid IRQ numbers are rejected before
/// any controller I/O occurs.
#[must_use = "the PIC mask transition must be checked before relying on IRQ delivery state"]
pub(crate) unsafe fn set_irq_mask(irq: u8, masked: bool) -> bool {
    // Reject malformed callers before touching either PIC data port.
    if !legacy_irq_number_valid(irq) { return false; }
    let _access_guard = PIC_ACCESS_LOCK.lock();
    let master = inb(MASTER_DATA);
    let slave = inb(SLAVE_DATA);
    let transition = mask_transition(master, slave, irq, masked);
    let result = if let Some((next_master, next_slave)) = transition {
        if irq >= 8 && !masked {
            if next_master != master { outb(MASTER_DATA, next_master); }
            if next_slave != slave { outb(SLAVE_DATA, next_slave); }
        } else if irq >= 8 {
            if next_slave != slave { outb(SLAVE_DATA, next_slave); }
            if next_master != master { outb(MASTER_DATA, next_master); }
        } else if next_master != master {
            outb(MASTER_DATA, next_master);
        }
        let actual_master = inb(MASTER_DATA);
        let actual_slave = inb(SLAVE_DATA);
        if !mask_pair_matches(next_master, next_slave, actual_master, actual_slave) {
            // Fail closed and verify the resulting controller state. If the
            // first closure attempt is not observed, retry the ordered writes
            // once more before returning failure to the caller.
            // Retry only while readback remains open, and verify the final
            // attempt before leaving the controller in a reported state.
            let _ = force_all_masked_with_retry();
            false
        } else {
            true
        }
    } else { false };
    result
}

/// Mask one legacy IRQ line.
///
/// # Safety
/// The caller must satisfy the hardware-access and initialization
/// requirements of [`set_irq_mask`]. Global controller serialization is
/// provided internally.
#[must_use = "the IRQ mask operation must be checked before relying on the resulting mask"]
pub(crate) unsafe fn mask_irq(irq: u8) -> bool { set_irq_mask(irq, true) }
/// Unmask one legacy IRQ line.
///
/// # Safety
/// The caller must satisfy the hardware-access and initialization
/// requirements of [`set_irq_mask`], and the corresponding handler/device
/// must be ready to receive the interrupt. Global serialization is internal.
#[must_use = "the IRQ unmask operation must be checked before relying on interrupt delivery"]
pub(crate) unsafe fn unmask_irq(irq: u8) -> bool { set_irq_mask(irq, false) }

/// Return whether a legacy IRQ is effectively masked by the 8259 pair.
///
/// A slave IRQ is blocked if either its own slave-mask bit is set or the
/// master's cascade IRQ2 is masked. Checking only the slave data port can
/// incorrectly report an enabled IRQ while the cascade prevents delivery.
pub const fn irq_is_masked(master: u8, slave: u8, irq: u8) -> Option<bool> {
    if irq >= 16 {
        None
    } else if irq < 8 {
        Some(master & (1u8 << irq) != 0)
    } else {
        Some(
            master & CASCADE_MASK != 0
                || slave & (1u8 << (irq - 8)) != 0,
        )
    }
}

const fn irq_mask_state_matches(
    master: u8,
    slave: u8,
    irq: u8,
    expected: Option<bool>,
) -> bool {
    match (irq_is_masked(master, slave, irq), expected) {
        (Some(actual), Some(wanted)) => actual == wanted,
        (None, None) => true,
        _ => false,
    }
}

// Slave-line state includes the master cascade gate, not just the slave bit.
const _: [(); 1] = [(); irq_mask_state_matches(0xFF, 0xFE, 9, Some(true)) as usize];
const _: [(); 1] = [(); irq_mask_state_matches(0xFB, 0xFC, 9, Some(false)) as usize];
const _: [(); 1] = [(); irq_mask_state_matches(0xFB, 0xFF, 9, Some(true)) as usize];
const _: [(); 1] = [(); irq_mask_state_matches(0xFE, 0xFF, 0, Some(false)) as usize];
const _: [(); 1] = [(); irq_mask_state_matches(0xFF, 0xFF, 16, None) as usize];
// Exercise both sides of the master/slave boundary and the final valid line.
const _: [(); 1] = [(); irq_mask_state_matches(0x7F, 0xFF, 7, Some(false)) as usize];
const _: [(); 1] = [(); irq_mask_state_matches(0xFF, 0xFE, 8, Some(true)) as usize];
const _: [(); 1] = [(); irq_mask_state_matches(0xFB, 0x7F, 15, Some(false)) as usize];
const _: [(); 1] = [(); irq_mask_state_matches(0xFB, 0xFF, 15, Some(true)) as usize];
const _: [(); 1] = [(); irq_mask_state_matches(0xFF, 0xFF, u8::MAX, None) as usize];

// Exhaustively verify the pure mask-state query over every possible PIC
// mask byte. Master IRQs depend only on the master byte; slave IRQs also
// depend on whether the master cascade gate is closed.
const fn irq_mask_truth_table_valid() -> bool {
    let mut irq = 0u8;
    while irq < 8 {
        let mut master = 0u16;
        while master <= u8::MAX as u16 {
            let expected = master as u8 & (1u8 << irq) != 0;
            match irq_is_masked(master as u8, 0xA5, irq) {
                Some(actual) if actual == expected => {}
                _ => return false,
            }
            master += 1;
        }
        irq += 1;
    }

    let mut slave_irq = 8u8;
    while slave_irq < 16 {
        let mut slave = 0u16;
        while slave <= u8::MAX as u16 {
            // Exercise both possible states of the master cascade gate.
            let mut cascade_state = 0u8;
            while cascade_state < 2 {
                let cascade_closed = cascade_state == 1;
                let master = if cascade_closed { 0xFF } else { 0xFB };
                let expected = cascade_closed
                    || slave as u8 & (1u8 << (slave_irq - 8)) != 0;
                match irq_is_masked(master, slave as u8, slave_irq) {
                    Some(actual) if actual == expected => {}
                    _ => return false,
                }
                cascade_state += 1;
            }
            slave += 1;
        }
        slave_irq += 1;
    }
    true
}

const _: [(); 1] = [(); irq_mask_truth_table_valid() as usize];

/// Read the effective mask state of a legacy IRQ line.
///
/// # Safety
/// The caller must have permission to access the PIC I/O ports. The global
/// access lock serializes this snapshot against every other PIC transaction.
pub(crate) unsafe fn is_masked(irq: u8) -> Option<bool> {
    if !legacy_irq_number_valid(irq) { return None; }
    let _access_guard = PIC_ACCESS_LOCK.lock();
    let master = inb(MASTER_DATA);
    let slave = if irq >= 8 { inb(SLAVE_DATA) } else { 0xFF };
    irq_is_masked(master, slave, irq)
}

/// Snapshot the master and slave PIC mask registers.
///
/// # Safety
/// The caller must have permission to access the PIC I/O ports. The global
/// IRQ-safe lock serializes this snapshot against concurrent PIC transactions.
pub(crate) unsafe fn masks() -> (u8, u8) {
    let _access_guard = PIC_ACCESS_LOCK.lock();
    (inb(MASTER_DATA), inb(SLAVE_DATA))
}

pub const fn eoi_ports(irq: u8) -> Option<(u16, Option<u16>)> {
    if irq < 8 { Some((MASTER_COMMAND, None)) }
    else if irq < 16 { Some((SLAVE_COMMAND, Some(MASTER_COMMAND))) }
    else { None }
}

/// EOI plan for a real or spurious legacy PIC interrupt.
pub const fn eoi_plan(irq: u8, spurious: bool) -> Option<(Option<u16>, Option<u16>)> {
    if !legacy_irq_number_valid(irq) { return None; }
    if spurious {
        if irq == 7 { Some((None, None)) }
        else if irq == 15 { Some((Some(MASTER_COMMAND), None)) }
        else { None }
    } else if irq < 8 {
        Some((Some(MASTER_COMMAND), None))
    } else {
        Some((Some(SLAVE_COMMAND), Some(MASTER_COMMAND)))
    }
}

/// Exhaustively verify real and spurious EOI plans over the entire u8 IRQ domain.
///
/// This guards both the 16 supported legacy lines and every out-of-range value,
/// so a future edit cannot accidentally wrap an invalid IRQ into a valid port.
const fn eoi_plan_domain_is_exact() -> bool {
    let mut value = 0u16;
    while value <= u8::MAX as u16 {
        let irq = value as u8;
        let real_ok = match (irq, eoi_plan(irq, false), eoi_ports(irq)) {
            (0..=7, Some((Some(MASTER_COMMAND), None)), Some((MASTER_COMMAND, None))) => true,
            (8..=15, Some((Some(SLAVE_COMMAND), Some(MASTER_COMMAND))), Some((SLAVE_COMMAND, Some(MASTER_COMMAND)))) => true,
            (16..=u8::MAX, None, None) => true,
            _ => false,
        };
        let spurious_ok = match (irq, eoi_plan(irq, true)) {
            (7, Some((None, None))) => true,
            (15, Some((Some(MASTER_COMMAND), None))) => true,
            (0..=6, None) | (8..=14, None) | (16..=u8::MAX, None) => true,
            _ => false,
        };
        if !real_ok || !spurious_ok { return false; }
        value += 1;
    }
    true
}

const _: [(); 1] = [(); eoi_plan_domain_is_exact() as usize];

/// Keep every public pure PIC IRQ query aligned on the same 16-line domain.
/// The independent oracle checks all 256 u8 values across mask-state, EOI-port,
/// EOI-plan, and mask-transition APIs so no boundary can drift independently.
const fn pic_irq_api_domain_is_consistent() -> bool {
    let mut value = 0u16;
    while value <= u8::MAX as u16 {
        let irq = value as u8;
        let valid = value < 16;

        if irq_is_masked(0xFF, 0xFF, irq).is_some() != valid {
            return false;
        }

        let ports_valid = match (irq, eoi_ports(irq)) {
            (0..=7, Some((MASTER_COMMAND, None))) => true,
            (8..=15, Some((SLAVE_COMMAND, Some(MASTER_COMMAND)))) => true,
            (16..=u8::MAX, None) => true,
            _ => false,
        };
        if ports_valid != true {
            return false;
        }

        if mask_transition(0xFF, 0xFF, irq, false).is_some() != valid {
            return false;
        }
        if eoi_plan(irq, false).is_some() != valid {
            return false;
        }
        value += 1;
    }
    true
}

const _: [(); 1] = [(); pic_irq_api_domain_is_consistent() as usize];


// Compare EOI plans with const-compatible scalar matches. Rust stable does not
// yet allow PartialEq for Option tuples in const expressions.
const fn eoi_plan_matches(
    irq: u8,
    spurious: bool,
    expected_first: Option<u16>,
    expected_second: Option<u16>,
    expected_present: bool,
) -> bool {
    match eoi_plan(irq, spurious) {
        Some((first, second)) => {
            if !expected_present { return false; }
            let first_matches = match (first, expected_first) {
                (Some(actual), Some(expected)) => actual == expected,
                (None, None) => true,
                _ => false,
            };
            let second_matches = match (second, expected_second) {
                (Some(actual), Some(expected)) => actual == expected,
                (None, None) => true,
                _ => false,
            };
            first_matches && second_matches
        }
        None => !expected_present,
    }
}

// Compile-time regression checks for the 8259's asymmetric spurious IRQ rules:
// spurious IRQ7 needs no EOI, while spurious IRQ15 acknowledges only the master.
const _: [(); 1] = [(); eoi_plan_matches(0, false, Some(MASTER_COMMAND), None, true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(1, false, Some(MASTER_COMMAND), None, true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(2, false, Some(MASTER_COMMAND), None, true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(3, false, Some(MASTER_COMMAND), None, true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(4, false, Some(MASTER_COMMAND), None, true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(5, false, Some(MASTER_COMMAND), None, true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(6, false, Some(MASTER_COMMAND), None, true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(7, false, Some(MASTER_COMMAND), None, true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(8, false, Some(SLAVE_COMMAND), Some(MASTER_COMMAND), true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(9, false, Some(SLAVE_COMMAND), Some(MASTER_COMMAND), true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(10, false, Some(SLAVE_COMMAND), Some(MASTER_COMMAND), true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(11, false, Some(SLAVE_COMMAND), Some(MASTER_COMMAND), true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(12, false, Some(SLAVE_COMMAND), Some(MASTER_COMMAND), true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(13, false, Some(SLAVE_COMMAND), Some(MASTER_COMMAND), true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(14, false, Some(SLAVE_COMMAND), Some(MASTER_COMMAND), true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(15, false, Some(SLAVE_COMMAND), Some(MASTER_COMMAND), true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(7, true, None, None, true) as usize];
const _: [(); 1] = [(); eoi_plan_matches(15, true, Some(MASTER_COMMAND), None, true) as usize];
// Every other in-range IRQ must reject the spurious-only EOI path.
const _: [(); 1] = [(); eoi_plan_matches(0, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(1, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(2, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(3, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(4, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(5, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(6, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(8, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(9, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(10, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(11, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(12, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(13, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(14, true, None, None, false) as usize];
const _: [(); 1] = [(); eoi_plan_matches(16, false, None, None, false) as usize];

/// A single-use capability for completing the exact IRQ accepted by begin_irq.
///
/// Its private fields prevent callers from acknowledging a different IRQ line
/// or issuing a normal EOI for a spurious IRQ. It is intentionally not Copy or
/// Clone: completion consumes the capability exactly once.
#[must_use = "a real IRQ must be completed after its device handler returns"]
pub(crate) struct IrqCompletion {
    irq: u8,
    needs_eoi: bool,
}

impl IrqCompletion {
    /// Whether this token represents a real interrupt requiring a normal EOI.
    pub(crate) const fn requires_eoi(&self) -> bool {
        self.needs_eoi
    }
}


/// Classify a spurious legacy PIC interrupt from the selected controller's ISR.
///
/// Only IRQ7 and IRQ15 have architecturally defined spurious-delivery rules.
/// The caller supplies the ISR byte read from the matching controller command
/// port; bit 7 clear means the corresponding interrupt was not in service.
const fn spurious_irq_from_isr(irq: u8, in_service: u8) -> Option<bool> {
    match irq {
        7 | 15 => Some(in_service & 0x80 == 0),
        _ => None,
    }
}

// Pin the asymmetric 8259 spurious rules to the ISR's in-service bit, not
// unrelated pending bits. Non-spurious-capable lines must not be classified.
const _: [(); 1] = [(); matches!(spurious_irq_from_isr(7, 0x00), Some(true)) as usize];
const _: [(); 1] = [(); matches!(spurious_irq_from_isr(7, 0x7F), Some(true)) as usize];
const _: [(); 1] = [(); matches!(spurious_irq_from_isr(7, 0x80), Some(false)) as usize];
const _: [(); 1] = [(); matches!(spurious_irq_from_isr(7, 0xFF), Some(false)) as usize];
const _: [(); 1] = [(); matches!(spurious_irq_from_isr(15, 0x00), Some(true)) as usize];
const _: [(); 1] = [(); matches!(spurious_irq_from_isr(15, 0x80), Some(false)) as usize];
const _: [(); 1] = [(); matches!(spurious_irq_from_isr(6, 0x00), None) as usize];
const _: [(); 1] = [(); matches!(spurious_irq_from_isr(8, 0x00), None) as usize];
const _: [(); 1] = [(); matches!(spurious_irq_from_isr(u8::MAX, 0x00), None) as usize];

// Exhaust the full ISR byte for both architecturally spurious-capable lines,
// then exhaust the IRQ byte domain to prove no other line can enter this path.
const fn spurious_irq_policy_domain_is_exact() -> bool {
    let mut isr = 0u16;
    while isr <= u8::MAX as u16 {
        let expected = isr & 0x80 == 0;
        match spurious_irq_from_isr(7, isr as u8) {
            Some(actual) if actual == expected => {}
            _ => return false,
        }
        match spurious_irq_from_isr(15, isr as u8) {
            Some(actual) if actual == expected => {}
            _ => return false,
        }
        isr += 1;
    }

    let mut irq = 0u16;
    while irq <= u8::MAX as u16 {
        match spurious_irq_from_isr(irq as u8, 0x00) {
            Some(_) if irq == 7 || irq == 15 => {}
            None if irq != 7 && irq != 15 => {}
            _ => return false,
        }
        irq += 1;
    }
    true
}

const _: [(); 1] = [(); spurious_irq_policy_domain_is_exact() as usize];

/// Run ISR classification and spurious-EOI policy with injected I/O.
///
/// This isolates the IRQ7/IRQ15 state transition for hardware-independent
/// testing. The production wrapper keeps all callbacks inside the PIC lock.
fn begin_irq_with<R, E>(irq: u8, mut read_isr: R, mut send_eoi: E) -> Option<IrqCompletion>
where
    R: FnMut(u8) -> u8,
    E: FnMut(u16),
{
    if irq >= 16 {
        return None;
    }

    let spurious = if irq == 7 || irq == 15 {
        spurious_irq_from_isr(irq, read_isr(irq))?
    } else {
        false
    };

    if spurious {
        let (first, second) = eoi_plan(irq, true)?;
        if let Some(port) = first {
            send_eoi(port);
        }
        if let Some(port) = second {
            send_eoi(port);
        }
    }

    Some(IrqCompletion { irq, needs_eoi: !spurious })
}

/// Finish an IRQ completion token with an injected EOI writer.
fn finish_irq_with<E>(completion: IrqCompletion, mut send_eoi: E) -> bool
where
    E: FnMut(u16),
{
    if !completion.needs_eoi {
        return true;
    }

    let (first, second) = match eoi_plan(completion.irq, false) {
        Some(plan) => plan,
        None => return false,
    };
    if let Some(port) = first {
        send_eoi(port);
    }
    if let Some(port) = second {
        send_eoi(port);
    }
    true
}

/// Verify IRQ entry and deferred completion policy without PIC port I/O.
pub(crate) fn begin_irq_state_machine_self_test() -> bool {
    let mut reads = 0usize;
    let mut eoi_ports = [0u16; 2];
    let mut eoi_count = 0usize;

    let irq7_spurious = begin_irq_with(
        7,
        |_| { reads += 1; 0x00 },
        |port| {
            if eoi_count < eoi_ports.len() { eoi_ports[eoi_count] = port; }
            eoi_count += 1;
        },
    );
    let irq7_spurious = match irq7_spurious {
        Some(token) => token,
        None => return false,
    };
    if irq7_spurious.requires_eoi() || reads != 1 || eoi_count != 0
        || !finish_irq_with(irq7_spurious, |_| { eoi_count += 1; })
        || eoi_count != 0
    {
        return false;
    }

    reads = 0;
    eoi_count = 0;
    eoi_ports = [0; 2];
    let irq15_spurious = begin_irq_with(
        15,
        |_| { reads += 1; 0x00 },
        |port| {
            if eoi_count < eoi_ports.len() { eoi_ports[eoi_count] = port; }
            eoi_count += 1;
        },
    );
    let irq15_spurious = match irq15_spurious {
        Some(token) => token,
        None => return false,
    };
    if irq15_spurious.requires_eoi()
        || reads != 1
        || eoi_count != 1
        || eoi_ports[0] != MASTER_COMMAND
        || !finish_irq_with(irq15_spurious, |port| {
            if eoi_count < eoi_ports.len() { eoi_ports[eoi_count] = port; }
            eoi_count += 1;
        })
        || eoi_count != 1
    {
        return false;
    }

    // A real IRQ7 defers its master EOI until the device handler completes.
    reads = 0;
    eoi_count = 0;
    let irq7_real = begin_irq_with(
        7,
        |_| { reads += 1; 0x80 },
        |_| { eoi_count += 1; },
    );
    let irq7_real = match irq7_real {
        Some(token) => token,
        None => return false,
    };
    if !irq7_real.requires_eoi() || reads != 1 || eoi_count != 0
        || !finish_irq_with(irq7_real, |port| {
            if eoi_count < eoi_ports.len() { eoi_ports[eoi_count] = port; }
            eoi_count += 1;
        })
        || eoi_count != 1
        || eoi_ports[0] != MASTER_COMMAND
    {
        return false;
    }

    // A real slave IRQ must complete slave-first, then cascade on the master.
    reads = 0;
    eoi_count = 0;
    eoi_ports = [0; 2];
    let irq15_real = begin_irq_with(
        15,
        |_| { reads += 1; 0x80 },
        |_| { eoi_count += 1; },
    );
    let irq15_real = match irq15_real {
        Some(token) => token,
        None => return false,
    };
    if !irq15_real.requires_eoi() || reads != 1 || eoi_count != 0
        || !finish_irq_with(irq15_real, |port| {
            if eoi_count < eoi_ports.len() { eoi_ports[eoi_count] = port; }
            eoi_count += 1;
        })
        || eoi_count != 2
        || eoi_ports != [SLAVE_COMMAND, MASTER_COMMAND]
    {
        return false;
    }

    // Ordinary lines need no ISR probe but still receive their master EOI.
    reads = 0;
    eoi_count = 0;
    let ordinary = begin_irq_with(
        6,
        |_| { reads += 1; 0xFF },
        |_| { eoi_count += 1; },
    );
    let ordinary = match ordinary {
        Some(token) => token,
        None => return false,
    };
    if !ordinary.requires_eoi() || reads != 0 || eoi_count != 0
        || !finish_irq_with(ordinary, |port| {
            if eoi_count < eoi_ports.len() { eoi_ports[eoi_count] = port; }
            eoi_count += 1;
        })
        || eoi_count != 1
        || eoi_ports[0] != MASTER_COMMAND
    {
        return false;
    }

    reads = 0;
    eoi_count = 0;
    begin_irq_with(
        16,
        |_| { reads += 1; 0xFF },
        |_| { eoi_count += 1; },
    ).is_none() && reads == 0 && eoi_count == 0
}
/// Classify a pending legacy IRQ before running its device handler.
///
/// # Safety
/// Call only from the legacy PIC interrupt path (or equivalent controller
/// context), with I/O-port access permitted and the PIC initialized. The
/// caller must complete the returned token after the device handler.
pub(crate) unsafe fn begin_irq(irq: u8) -> Option<IrqCompletion> {
    if irq >= 16 {
        return None;
    }
    // Keep ISR selection/readback and any spurious-IRQ EOI in one global
    // transaction. The lock preserves the caller's IF state and serializes
    // command-register access across CPUs.
    let _access_guard = PIC_ACCESS_LOCK.lock();
    begin_irq_with(
        irq,
        |irq| {
            let command = if irq == 7 { MASTER_COMMAND } else { SLAVE_COMMAND };
            outb(command, OCW3_READ_ISR);
            let in_service = inb(command);
            outb(command, OCW3_READ_IRR);
            in_service
        },
        |port| outb(port, 0x20),
    )
}

/// Consume the completion token and send the normal EOI sequence, if needed.
///
/// # Safety
/// The caller must have I/O-port access and complete the token for the
/// corresponding legacy IRQ. The global IRQ-safe lock serializes the EOI I/O.
#[must_use = "a real IRQ must be acknowledged before returning from its handler"]
pub(crate) unsafe fn finish_irq(completion: IrqCompletion) -> bool {
    if !completion.needs_eoi {
        return true;
    }
    let _access_guard = PIC_ACCESS_LOCK.lock();
    finish_irq_with(completion, |port| outb(port, 0x20))
}

/// Complete an IRQ immediately for callers without a separate handler phase.
///
/// # Safety
/// The caller must satisfy the hardware-access requirements of [`begin_irq`]
/// and may use this only when immediate completion is valid
/// for the device's interrupt handling protocol.
pub(crate) unsafe fn acknowledge_irq(irq: u8) -> Option<bool> {
    let completion = begin_irq(irq)?;
    let was_real = completion.requires_eoi();
    if finish_irq(completion) { Some(was_real) } else { None }
}

/// Acknowledge a known legacy IRQ using the same spurious-IRQ checks.
///
/// # Safety
/// The caller must satisfy the hardware-access and serialization requirements
/// of [`acknowledge_irq`], and the IRQ must be the one being completed.
#[must_use = "the IRQ acknowledgement result must be checked before continuing"]
pub(crate) unsafe fn send_eoi(irq: u8) -> bool {
    matches!(acknowledge_irq(irq), Some(true))
}

