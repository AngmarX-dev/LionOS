//! Bounded single-producer/single-consumer queue for legacy PS/2 keyboard scancodes.
//! Port I/O assembly intentionally retains its default memory effects so
//! controller transactions stay ordered with queue/lifecycle memory state.
//!
//! The queue has one active producer at a time: either the IRQ1 handler or the
//! bounded polling path while IRQ1 is masked. Switching modes must preserve that
//! invariant; the kernel remains the sole consumer. The queue does not decode
//! keymaps or initialize the controller; those are separate layers.
use core::arch::asm;
use core::sync::atomic::{AtomicU32, AtomicU8, Ordering};

pub const SCANCODE_QUEUE_CAPACITY: u8 = 64;
// The ring uses a bit mask for indexing and wrapping u8 counters for distance.
// Keep the capacity power-of-two and below half the counter range so occupancy
// remains unambiguous across counter wraparound.
const _: () = assert!(SCANCODE_QUEUE_CAPACITY.is_power_of_two());
const _: () = assert!(SCANCODE_QUEUE_CAPACITY < 128);
const QUEUE_MASK: u8 = SCANCODE_QUEUE_CAPACITY - 1;

/// Convert wrapping producer/consumer counters into a validated ring occupancy.
/// A distance larger than capacity cannot describe a valid queue snapshot.
const fn queue_occupancy(head: u8, tail: u8) -> Option<u8> {
    let pending = head.wrapping_sub(tail);
    if pending <= SCANCODE_QUEUE_CAPACITY {
        Some(pending)
    } else {
        None
    }
}

const _: [(); 1] = [(); matches!(queue_occupancy(0, 0), Some(0)) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(64, 0), Some(64)) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(3, 255), Some(4)) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(65, 0), None) as usize];
const _: [(); 1] = [(); matches!(queue_occupancy(0, 1), None) as usize];

static SCANCODES: [AtomicU8; SCANCODE_QUEUE_CAPACITY as usize] = [
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0),
    AtomicU8::new(0)
];
static HEAD: AtomicU8 = AtomicU8::new(0);
static TAIL: AtomicU8 = AtomicU8::new(0);
static DROPPED: AtomicU32 = AtomicU32::new(0);
// The consumer flushes queued bytes and resets decoder state after observing loss.
// One atomic lifecycle prevents contradictory "ready" and "prepared" flags.
const CONTROLLER_UNPREPARED: u8 = 0;
const CONTROLLER_PREPARED: u8 = 1;
const KEYBOARD_INITIALIZING: u8 = 2;
const KEYBOARD_READY: u8 = 3;
static KEYBOARD_LIFECYCLE: AtomicU8 = AtomicU8::new(CONTROLLER_UNPREPARED);

/// Enqueue one raw set-1-compatible scancode from the active input producer.
///
/// Returns false when the bounded queue is full. The oldest queued input is
/// never overwritten. This function is crate-visible for deterministic boot
/// self-tests and is shared by IRQ and polling paths. Those paths must never
/// produce concurrently; polling enforces the IRQ1-masked half of that invariant.
pub(crate) fn enqueue_scancode(scancode: u8) -> bool {
    let head = HEAD.load(Ordering::Relaxed);
    let tail = TAIL.load(Ordering::Acquire);
    if head.wrapping_sub(tail) >= SCANCODE_QUEUE_CAPACITY {
        DROPPED.fetch_add(1, Ordering::Release);
        return false;
    }
    SCANCODES[(head & QUEUE_MASK) as usize].store(scancode, Ordering::Relaxed);
    HEAD.store(head.wrapping_add(1), Ordering::Release);
    true
}

/// Remove the oldest queued scancode, if one is available.
pub fn try_pop_scancode() -> Option<u8> {
    let tail = TAIL.load(Ordering::Relaxed);
    let head = HEAD.load(Ordering::Acquire);
    if tail == head {
        return None;
    }
    let scancode = SCANCODES[(tail & QUEUE_MASK) as usize].load(Ordering::Relaxed);
    TAIL.store(tail.wrapping_add(1), Ordering::Release);
    Some(scancode)
}

/// Number of queued scancodes, from zero through queue capacity.
pub fn pending_scancodes() -> u8 {
    // The consumer can free slots while the producer refills them. A single
    // pair of loads can therefore combine an old tail with a newer head and
    // report an occupancy larger than the ring. Retry if the consumer index
    // changed around the head sample; with a stable tail, the producer's
    // capacity check guarantees the sampled distance is within the ring.
    loop {
        let tail_before = TAIL.load(Ordering::Acquire);
        let head = HEAD.load(Ordering::Acquire);
        let tail_after = TAIL.load(Ordering::Acquire);
        if tail_before == tail_after {
            if let Some(pending) = queue_occupancy(head, tail_after) {
                return pending;
            }
        }
        core::hint::spin_loop();
    }
}

/// Total scancodes rejected because the bounded queue was full.
pub fn dropped_scancodes() -> u32 {
    DROPPED.load(Ordering::Relaxed)
}

/// Whether the PS/2 keyboard completed its bounded device initialization.
pub fn keyboard_is_ready() -> bool {
    KEYBOARD_LIFECYCLE.load(Ordering::Acquire) == KEYBOARD_READY
}

/// Accept only a ready, non-auxiliary byte with no controller timeout/parity error.
pub const fn irq_status_accepts_scancode(status: u8) -> bool {
    matches!(classify_controller_output_status(status), ControllerOutputStatus::Keyboard)
}

/// Accept an IRQ byte only after the keyboard device completed initialization.
pub const fn irq_status_accepts_scancode_when_ready(status: u8, ready: bool) -> bool {
    ready && irq_status_accepts_scancode(status)
}

/// Capture one byte from the PS/2 data port when IRQ1 reports output data.
///
/// The controller is not enabled here; callers must initialize it and unmask
/// IRQ1 only after this handler and the IDT are ready.
pub fn handle_irq(irq: u8) {
    if irq != 1 {
        return;
    }
    let status: u8;
    unsafe {
        asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
            options(nostack, preserves_flags));
        if !irq_status_accepts_scancode_when_ready(status, keyboard_is_ready()) {
            // Drain any reported byte even when it is auxiliary or corrupt;
            // otherwise the controller may keep the output buffer asserted.
            if status & 0x01 != 0 {
                let _discarded: u8;
                asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                    options(nostack, preserves_flags));
            }
            return;
        }
    }

    let scancode: u8;
    unsafe {
        asm!("in al, dx", in("dx") DATA_PORT, out("al") scancode,
            options(nostack, preserves_flags));
    }
    let _ = enqueue_scancode(scancode);
}



/// Outcome of one non-blocking keyboard poll attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardPollResult {
    /// IRQ1 must remain masked so polling is the queue's only hardware producer.
    IrqNotMasked,
    /// The keyboard has not completed device initialization.
    NotInitialized,
    /// The controller output buffer is empty.
    NoData,
    /// One keyboard byte was queued for the stateful Set 1 decoder.
    ScancodeQueued,
    /// One auxiliary-port byte was consumed and discarded.
    AuxiliaryDiscarded,
    /// A timeout/parity error was reported by the controller; pending data was drained.
    ControllerError,
    /// A valid keyboard byte was consumed but the bounded queue was full.
    QueueFull,
}

/// Read at most one controller output byte without waiting.
///
/// This is the runtime polling counterpart to the IRQ handler. IRQ1 is checked
/// before touching the controller and must remain masked, preventing a second
/// producer from racing the SPSC queue. Callers must also serialize polling
/// against keyboard command transactions; this API is single-CPU only.
pub fn poll_keyboard() -> KeyboardPollResult {
    if unsafe { super::pic::is_masked(1) } != Some(true) {
        return KeyboardPollResult::IrqNotMasked;
    }
    if !keyboard_is_ready() {
        return KeyboardPollResult::NotInitialized;
    }

    let status: u8;
    unsafe {
        asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
            options(nostack, preserves_flags));
    }

    match classify_keyboard_poll_status(status) {
        KeyboardPollAction::NoData => KeyboardPollResult::NoData,
        KeyboardPollAction::ReadScancode => {
            let scancode: u8;
            unsafe {
                asm!("in al, dx", in("dx") DATA_PORT, out("al") scancode,
                    options(nostack, preserves_flags));
            }
            if enqueue_scancode(scancode) {
                KeyboardPollResult::ScancodeQueued
            } else {
                KeyboardPollResult::QueueFull
            }
        }
        KeyboardPollAction::DiscardAuxiliary => {
            let _discarded: u8;
            unsafe {
                asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                    options(nostack, preserves_flags));
            }
            KeyboardPollResult::AuxiliaryDiscarded
        }
        KeyboardPollAction::DiscardControllerError { output_pending } => {
            if output_pending {
                let _discarded: u8;
                unsafe {
                    asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                        options(nostack, preserves_flags));
                }
            }
            KeyboardPollResult::ControllerError
        }
    }
}

/// Whether a poll result permits draining already queued scancodes.
pub const fn poll_result_allows_queue_consumption(result: KeyboardPollResult) -> bool {
    !matches!(result, KeyboardPollResult::IrqNotMasked | KeyboardPollResult::NotInitialized)
}

// --- PS/2 controller preparation -------------------------------------------

const DATA_PORT: u16 = 0x60;
const STATUS_COMMAND_PORT: u16 = 0x64;
const IO_POLL_LIMIT: u32 = 100_000;
const OUTPUT_DRAIN_LIMIT: u8 = 32;

/// Stop draining when the output buffer is empty or the discard budget is spent.
/// The caller samples status once at the budget boundary, so exactly-limit
/// pending bytes can be distinguished from an over-limit backlog.
const fn output_drain_probe_is_terminal(drain_count: u8, output_pending: bool) -> bool {
    !output_pending || drain_count >= OUTPUT_DRAIN_LIMIT
}

const _: [(); 1] = [(); output_drain_probe_is_terminal(0, false) as usize];
const _: [(); 0] = [(); output_drain_probe_is_terminal(31, true) as usize];
const _: [(); 1] = [(); output_drain_probe_is_terminal(32, true) as usize];
const _: [(); 1] = [(); output_drain_probe_is_terminal(32, false) as usize];
const CONFIGURATION_CONTROLLED_BITS: u8 = 0x43;
// 8042 configuration bits 4/5 report the disabled state of ports 1/2.
const KEYBOARD_PORT_DISABLED_BIT: u8 = 1 << 4;
const AUXILIARY_PORT_DISABLED_BIT: u8 = 1 << 5;
const PORT_DISABLED_BITS: u8 = KEYBOARD_PORT_DISABLED_BIT | AUXILIARY_PORT_DISABLED_BIT;

/// Clear only the controller configuration bits owned by this initialization stage.
/// IRQ1, IRQ12 and translation are disabled; all unrelated bits are preserved.
pub(crate) const fn normalized_configuration(configuration: u8) -> u8 {
    configuration & !CONFIGURATION_CONTROLLED_BITS
}

/// True only while keyboard IRQ, auxiliary IRQ and translation remain disabled.
pub const fn keyboard_port_configuration_is_safe(configuration: u8) -> bool {
    configuration & CONFIGURATION_CONTROLLED_BITS == 0
}

/// Both 8042 ports report their clocks disabled (configuration bits 4 and 5).
pub const fn controller_ports_are_disabled(configuration: u8) -> bool {
    configuration & PORT_DISABLED_BITS == PORT_DISABLED_BITS
}

/// Port 1 is enabled while the auxiliary port remains disabled.
pub const fn keyboard_enabled_auxiliary_disabled(configuration: u8) -> bool {
    configuration & PORT_DISABLED_BITS == AUXILIARY_PORT_DISABLED_BIT
}

/// Classify the keyboard's post-reset Basic Assurance Test byte.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardBatResponse {
    Passed,
    Failed(u8),
    Other(u8),
}

pub const fn classify_keyboard_bat_response(response: u8) -> KeyboardBatResponse {
    match response {
        0xAA => KeyboardBatResponse::Passed,
        0xFC | 0xFD => KeyboardBatResponse::Failed(response),
        value => KeyboardBatResponse::Other(value),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControllerError {
    IrqNotMasked,
    InputBufferTimeout,
    OutputBufferTimeout,
    ControllerReportedError,
    UnexpectedAuxiliaryOutput,
    StatusClassificationInvariantFailed,
    ConfigurationReadbackMismatch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControllerOutputStatus {
    Empty,
    Keyboard,
    Auxiliary,
    Error { timeout: bool, parity: bool },
}

/// Action selected by the non-blocking PS/2 keyboard polling status decoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardPollAction {
    NoData,
    ReadScancode,
    DiscardAuxiliary,
    DiscardControllerError { output_pending: bool },
}

/// Classify one 8042 status byte for a bounded keyboard polling pass.
///
/// Controller timeout/parity errors take precedence over OBF and AUX bits.
/// When an errored byte is pending, the caller must drain it to unblock the
/// controller; an empty error status requires no data-port read.
pub const fn classify_keyboard_poll_status(status: u8) -> KeyboardPollAction {
    if status & 0xC0 != 0 {
        KeyboardPollAction::DiscardControllerError {
            output_pending: status & 0x01 != 0,
        }
    } else if status & 0x01 == 0 {
        KeyboardPollAction::NoData
    } else if status & 0x20 != 0 {
        KeyboardPollAction::DiscardAuxiliary
    } else {
        KeyboardPollAction::ReadScancode
    }
}

/// Decode the 8042 status register without consuming the output byte.
/// Bit 0 is OBF, bit 5 identifies the auxiliary port, bit 6 is timeout,
/// and bit 7 is parity error.
pub const fn classify_controller_output_status(status: u8) -> ControllerOutputStatus {
    let timeout = status & 0x40 != 0;
    let parity = status & 0x80 != 0;
    if timeout || parity {
        return ControllerOutputStatus::Error { timeout, parity };
    }
    if status & 0x01 == 0 {
        ControllerOutputStatus::Empty
    } else if status & 0x20 != 0 {
        ControllerOutputStatus::Auxiliary
    } else {
        ControllerOutputStatus::Keyboard
    }
}

/// Exhaustively verify that every status byte is classified consistently.
fn controller_status_classification_is_valid() -> bool {
    for raw in 0u16..=255 {
        let status = raw as u8;
        let classified = classify_controller_output_status(status);
        let has_error = status & 0xC0 != 0;
        if has_error {
            if classified != (ControllerOutputStatus::Error {
                timeout: status & 0x40 != 0,
                parity: status & 0x80 != 0,
            }) {
                return false;
            }
        } else if status & 0x01 == 0 {
            if classified != ControllerOutputStatus::Empty {
                return false;
            }
        } else if status & 0x20 != 0 {
            if classified != ControllerOutputStatus::Auxiliary {
                return false;
            }
        } else if classified != ControllerOutputStatus::Keyboard {
            return false;
        }
    }
    true
}

/// Minimal controller information gathered while both ports remain disabled.
/// This probe deliberately does not enable device IRQs or keyboard scanning.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControllerInfo {
    pub configuration: u8,
}

#[inline]
fn wait_input_empty() -> bool {
    for _ in 0..IO_POLL_LIMIT {
        let status: u8;
        unsafe {
            asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                options(nostack, preserves_flags));
        }
        if status & 0x02 == 0 { return true; }
        core::hint::spin_loop();
    }
    false
}

/// Consume the output byte when the controller reports OBF, including
/// timeout/parity-error cases. Leaving an errored byte pending can block all
/// subsequent controller transactions.
#[inline]
fn discard_output_byte_if_full(status: u8) {
    if status & 0x01 != 0 {
        let _discarded: u8;
        unsafe {
            asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                options(nostack, preserves_flags));
        }
    }
}

#[inline]
fn wait_output_full() -> Result<u8, ControllerError> {
    for _ in 0..IO_POLL_LIMIT {
        let status: u8;
        unsafe {
            asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                options(nostack, preserves_flags));
        }
        match classify_controller_output_status(status) {
            ControllerOutputStatus::Keyboard => return Ok(status),
            // The caller must consume an auxiliary byte before reporting it;
            // otherwise OBF remains set and every later controller read is wedged.
            ControllerOutputStatus::Auxiliary => return Ok(status),
            ControllerOutputStatus::Error { .. } => {
                discard_output_byte_if_full(status);
                return Err(ControllerError::ControllerReportedError);
            }
            ControllerOutputStatus::Empty => {}
        }
        core::hint::spin_loop();
    }
    Err(ControllerError::OutputBufferTimeout)
}

#[inline]
fn controller_command(command: u8) -> Result<(), ControllerError> {
    if !wait_input_empty() { return Err(ControllerError::InputBufferTimeout); }
    unsafe {
        asm!("out dx, al", in("dx") STATUS_COMMAND_PORT, in("al") command,
            options(nostack, preserves_flags));
    }
    Ok(())
}

#[inline]
fn read_controller_data() -> Result<u8, ControllerError> {
    let status = wait_output_full()?;
    match classify_controller_output_status(status) {
        ControllerOutputStatus::Keyboard => {
            let value: u8;
            unsafe {
                asm!("in al, dx", in("dx") DATA_PORT, out("al") value,
                    options(nostack, preserves_flags));
            }
            Ok(value)
        }
        ControllerOutputStatus::Auxiliary => {
            // This stage owns only the keyboard/controller command channel.
            // Consume but never reinterpret auxiliary-port data as a response.
            let _discarded: u8;
            unsafe {
                asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                    options(nostack, preserves_flags));
            }
            Err(ControllerError::UnexpectedAuxiliaryOutput)
        }
        ControllerOutputStatus::Error { .. } => {
            Err(ControllerError::ControllerReportedError)
        }
        ControllerOutputStatus::Empty => {
            Err(ControllerError::StatusClassificationInvariantFailed)
        }
    }
}

#[inline]
fn write_controller_data(value: u8) -> Result<(), ControllerError> {
    if !wait_input_empty() { return Err(ControllerError::InputBufferTimeout); }
    unsafe {
        asm!("out dx, al", in("dx") DATA_PORT, in("al") value,
            options(nostack, preserves_flags));
    }
    Ok(())
}

/// Failure while exchanging one command byte with the keyboard device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceCommandIoError {
    IrqNotMasked,
    Controller(ControllerError),
    ResponseTimeout,
    RetryLimitReached,
    ScancodeQueueFull,
}

const DEVICE_COMMAND_MAX_RESENDS: u8 = 3;

/// Send one keyboard-device command byte and wait for its ACK.
///
/// The keyboard interface must already be enabled, while IRQ1 remains masked.
/// This routine owns polling of the controller output buffer for the duration
/// of the exchange. Non-protocol keyboard bytes are preserved in the scancode
/// queue instead of being mistaken for command responses. Auxiliary-port
/// bytes are consumed and reported because this stage has no mouse queue yet.
pub fn send_keyboard_command_byte(command: u8) -> Result<(), DeviceCommandIoError> {
    // This routine is a queue producer during command exchanges. Refuse to
    // run unless IRQ1 is masked, so the IRQ handler cannot become a second
    // producer and violate the queue's SPSC contract.
    if unsafe { super::pic::is_masked(1) } != Some(true) {
        return Err(DeviceCommandIoError::IrqNotMasked);
    }
    let mut ack = CommandAckTracker::new(DEVICE_COMMAND_MAX_RESENDS);

    loop {
        write_controller_data(command).map_err(DeviceCommandIoError::Controller)?;
        let mut retry_command = false;

        for _ in 0..IO_POLL_LIMIT {
            let status: u8;
            unsafe {
                asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                    options(nostack, preserves_flags));
            }

            match classify_controller_output_status(status) {
                ControllerOutputStatus::Empty => {
                    core::hint::spin_loop();
                }
                ControllerOutputStatus::Error { .. } => {
                    discard_output_byte_if_full(status);
                    return Err(DeviceCommandIoError::Controller(
                        ControllerError::ControllerReportedError,
                    ));
                }
                ControllerOutputStatus::Auxiliary => {
                    let _discarded: u8;
                    unsafe {
                        asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                            options(nostack, preserves_flags));
                    }
                    return Err(DeviceCommandIoError::Controller(
                        ControllerError::UnexpectedAuxiliaryOutput,
                    ));
                }
                ControllerOutputStatus::Keyboard => {
                    let response: u8;
                    unsafe {
                        asm!("in al, dx", in("dx") DATA_PORT, out("al") response,
                            options(nostack, preserves_flags));
                    }

                    match ack.observe(response) {
                        AckProgress::Acknowledged => return Ok(()),
                        AckProgress::Retry => {
                            retry_command = true;
                            break;
                        }
                        AckProgress::RetryLimitReached => {
                            return Err(DeviceCommandIoError::RetryLimitReached);
                        }
                        AckProgress::UnexpectedData(scancode) => {
                            if !enqueue_scancode(scancode) {
                                return Err(DeviceCommandIoError::ScancodeQueueFull);
                            }
                        }
                    }
                }
            }
        }

        if retry_command {
            continue;
        }
        return Err(DeviceCommandIoError::ResponseTimeout);
    }
}

/// Failure while bringing the first PS/2 port and keyboard device online.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardInitError {
    IrqNotMasked,
    Controller(ControllerError),
    DeviceCommand(DeviceCommandIoError),
    Identification(KeyboardIdentifyError),
    Set1Configuration(KeyboardSet1ConfigureError),
    BatTimeout,
    BatFailed(u8),
    ScancodeQueueFull,
    ControllerNotPrepared,
}

/// Enable the first PS/2 interface for polled device communication.
///
/// The controller's IRQ1, IRQ12 and translation configuration bits must stay
/// clear. The PIC IRQ1 line is intentionally not unmasked by this function.
fn enable_keyboard_port() -> Result<(), KeyboardInitError> {
    if unsafe { super::pic::is_masked(1) } != Some(true) {
        return Err(KeyboardInitError::IrqNotMasked);
    }
    controller_command(0x20).map_err(KeyboardInitError::Controller)?;
    let before = read_controller_data().map_err(KeyboardInitError::Controller)?;
    if !keyboard_port_configuration_is_safe(before)
        || !controller_ports_are_disabled(before)
    {
        return Err(KeyboardInitError::Controller(
            ControllerError::ConfigurationReadbackMismatch,
        ));
    }

    controller_command(0xAE).map_err(KeyboardInitError::Controller)?;

    controller_command(0x20).map_err(KeyboardInitError::Controller)?;
    let after = read_controller_data().map_err(KeyboardInitError::Controller)?;
    if !keyboard_port_configuration_is_safe(after)
        || !keyboard_enabled_auxiliary_disabled(after)
    {
        return Err(KeyboardInitError::Controller(
            ControllerError::ConfigurationReadbackMismatch,
        ));
    }
    Ok(())
}

/// Wait for the keyboard's Basic Assurance Test result after a reset command.
/// Bytes other than the BAT success/failure codes are retained as scancodes.
fn wait_keyboard_bat() -> Result<(), KeyboardInitError> {
    for _ in 0..IO_POLL_LIMIT {
        let status: u8;
        unsafe {
            asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                options(nostack, preserves_flags));
        }
        match classify_controller_output_status(status) {
            ControllerOutputStatus::Empty => core::hint::spin_loop(),
            ControllerOutputStatus::Error { .. } => {
                discard_output_byte_if_full(status);
                return Err(KeyboardInitError::Controller(
                    ControllerError::ControllerReportedError,
                ));
            }
            ControllerOutputStatus::Auxiliary => {
                let _discarded: u8;
                unsafe {
                    asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                        options(nostack, preserves_flags));
                }
                return Err(KeyboardInitError::Controller(
                    ControllerError::UnexpectedAuxiliaryOutput,
                ));
            }
            ControllerOutputStatus::Keyboard => {
                let response: u8;
                unsafe {
                    asm!("in al, dx", in("dx") DATA_PORT, out("al") response,
                        options(nostack, preserves_flags));
                }
                match classify_keyboard_bat_response(response) {
                    KeyboardBatResponse::Passed => return Ok(()),
                    KeyboardBatResponse::Failed(code) => {
                        return Err(KeyboardInitError::BatFailed(code));
                    }
                    KeyboardBatResponse::Other(scancode) => {
                        if !enqueue_scancode(scancode) {
                            return Err(KeyboardInitError::ScancodeQueueFull);
                        }
                    }
                }
            }
        }
    }
    Err(KeyboardInitError::BatTimeout)
}

/// Select the hardware scan-code set consumed by the Set 1 decoder.
///
/// Scanning is stopped before changing the set. F4 is attempted even when
/// F5/F0/01 reports an error, because a lost ACK does not prove that the
/// keyboard rejected the command. Both the original failure and recovery
/// failure are retained when recovery also fails.
pub const KEYBOARD_SET1_INITIALIZATION_SEQUENCE: [u8; 4] = [0xF5, 0xF0, 0x01, 0xF4];
// Pin the device protocol ordering: disable scanning, select Set 1, then
// restart scanning. The configuration routine treats the final byte as the
// unconditional recovery command, so moving F4 earlier would be unsafe.
const _: [(); 4] = [(); KEYBOARD_SET1_INITIALIZATION_SEQUENCE.len()];
const _: [(); 0xF5] = [(); KEYBOARD_SET1_INITIALIZATION_SEQUENCE[0] as usize];
const _: [(); 0xF0] = [(); KEYBOARD_SET1_INITIALIZATION_SEQUENCE[1] as usize];
const _: [(); 0x01] = [(); KEYBOARD_SET1_INITIALIZATION_SEQUENCE[2] as usize];
const _: [(); 0xF4] = [(); KEYBOARD_SET1_INITIALIZATION_SEQUENCE[3] as usize];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardSet1ConfigureError {
    Command { command: u8, error: DeviceCommandIoError },
    Restart(DeviceCommandIoError),
    CommandAndRestart {
        command: u8,
        error: DeviceCommandIoError,
        restart: DeviceCommandIoError,
    },
}

/// Combine the Set 1 negotiation result with the mandatory scan-restart result.
pub(crate) fn finish_keyboard_set1_configuration(
    command_failure: Option<(u8, DeviceCommandIoError)>,
    restart: Result<(), DeviceCommandIoError>,
) -> Result<(), KeyboardSet1ConfigureError> {
    match (command_failure, restart) {
        (None, Ok(())) => Ok(()),
        (None, Err(restart)) => Err(KeyboardSet1ConfigureError::Restart(restart)),
        (Some((command, error)), Ok(())) => {
            Err(KeyboardSet1ConfigureError::Command { command, error })
        }
        (Some((command, error)), Err(restart)) => {
            Err(KeyboardSet1ConfigureError::CommandAndRestart {
                command, error, restart,
            })
        }
    }
}

pub fn configure_keyboard_set1() -> Result<(), KeyboardSet1ConfigureError> {
    let mut command_failure = None;
    // The final sequence byte restarts scanning and must be attempted even if
    // an earlier command fails. Keep the negotiated prefix sourced from the
    // public sequence constant so the documented protocol cannot drift from
    // the commands actually sent.
    for &command in KEYBOARD_SET1_INITIALIZATION_SEQUENCE
        .iter()
        .take(KEYBOARD_SET1_INITIALIZATION_SEQUENCE.len() - 1)
    {
        if let Err(error) = send_keyboard_command_byte(command) {
            command_failure = Some((command, error));
            break;
        }
    }

    let restart_command =
        KEYBOARD_SET1_INITIALIZATION_SEQUENCE[KEYBOARD_SET1_INITIALIZATION_SEQUENCE.len() - 1];
    let restart = send_keyboard_command_byte(restart_command);
    finish_keyboard_set1_configuration(command_failure, restart)
}

/// Two-byte identifier returned by a standard PS/2 keyboard after command F2.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyboardId {
    pub code: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardIdentifyFailure {
    Command(DeviceCommandIoError),
    Controller(ControllerError),
    ResponseTimeout,
    InvalidPrefix(u8),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardIdentifyError {
    PauseCommand(DeviceCommandIoError),
    Query(KeyboardIdentifyFailure),
    RestartCommand(DeviceCommandIoError),
    PauseAndRestartFailed {
        pause: DeviceCommandIoError,
        restart: DeviceCommandIoError,
    },
    QueryAndRestartFailed {
        query: KeyboardIdentifyFailure,
        restart: DeviceCommandIoError,
    },
}

/// Parse the standard two-byte keyboard ID response (AB, device code).
pub const fn parse_keyboard_identification(prefix: u8, code: u8) -> Option<KeyboardId> {
    if prefix == 0xAB { Some(KeyboardId { code }) } else { None }
}

/// Preserve both failures when a possibly accepted F5 pause must be recovered.
pub(crate) fn recover_keyboard_after_pause_failure(
    pause: DeviceCommandIoError,
    restart: Result<(), DeviceCommandIoError>,
) -> KeyboardIdentifyError {
    match restart {
        Ok(()) => KeyboardIdentifyError::PauseCommand(pause),
        Err(restart) => KeyboardIdentifyError::PauseAndRestartFailed { pause, restart },
    }
}

/// Preserve a query failure and any failure to restore keyboard scanning.
pub(crate) fn finish_keyboard_identification(
    query: Result<KeyboardId, KeyboardIdentifyFailure>,
    restart: Result<(), DeviceCommandIoError>,
) -> Result<KeyboardId, KeyboardIdentifyError> {
    match (query, restart) {
        (Ok(id), Ok(())) => Ok(id),
        (Ok(_), Err(restart)) => Err(KeyboardIdentifyError::RestartCommand(restart)),
        (Err(query), Ok(())) => Err(KeyboardIdentifyError::Query(query)),
        (Err(query), Err(restart)) => {
            Err(KeyboardIdentifyError::QueryAndRestartFailed { query, restart })
        }
    }
}

fn read_keyboard_id_byte() -> Result<u8, KeyboardIdentifyFailure> {
    for _ in 0..IO_POLL_LIMIT {
        let status: u8;
        unsafe {
            asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                options(nostack, preserves_flags));
        }
        match classify_controller_output_status(status) {
            ControllerOutputStatus::Empty => core::hint::spin_loop(),
            ControllerOutputStatus::Error { .. } => {
                discard_output_byte_if_full(status);
                return Err(KeyboardIdentifyFailure::Controller(