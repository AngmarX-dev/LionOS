//! Bounded single-producer/single-consumer queue for legacy PS/2 keyboard scancodes.
//!
//! The queue has one active producer at a time: either the IRQ1 handler or the
//! bounded polling path while IRQ1 is masked. Switching modes must preserve that
//! invariant; the kernel remains the sole consumer. The queue does not decode
//! keymaps or initialize the controller; those are separate layers.
use core::arch::asm;
use core::sync::atomic::{AtomicU8, AtomicU32, Ordering};

pub const SCANCODE_QUEUE_CAPACITY: u8 = 64;
const QUEUE_MASK: u8 = SCANCODE_QUEUE_CAPACITY - 1;

static SCANCODES: [AtomicU8; 64] = [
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
        DROPPED.fetch_add(1, Ordering::Relaxed);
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
    HEAD.load(Ordering::Acquire).wrapping_sub(TAIL.load(Ordering::Acquire))
}

/// Total scancodes rejected because the bounded queue was full.
pub fn dropped_scancodes() -> u32 {
    DROPPED.load(Ordering::Relaxed)
}

/// Accept only a ready, non-auxiliary byte with no controller timeout/parity error.
pub const fn irq_status_accepts_scancode(status: u8) -> bool {
    matches!(classify_controller_output_status(status), ControllerOutputStatus::Keyboard)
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
            options(nomem, nostack, preserves_flags));
        if !irq_status_accepts_scancode(status) {
            // Drain any reported byte even when it is auxiliary or corrupt;
            // otherwise the controller may keep the output buffer asserted.
            if status & 0x01 != 0 {
                let _discarded: u8;
                asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                    options(nomem, nostack, preserves_flags));
            }
            return;
        }
    }

    let scancode: u8;
    unsafe {
        asm!("in al, dx", in("dx") DATA_PORT, out("al") scancode,
            options(nomem, nostack, preserves_flags));
    }
    let _ = enqueue_scancode(scancode);
}



/// Outcome of one non-blocking keyboard poll attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyboardPollResult {
    /// IRQ1 must remain masked so polling is the queue's only hardware producer.
    IrqNotMasked,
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

    let status: u8;
    unsafe {
        asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
            options(nomem, nostack, preserves_flags));
    }

    match classify_keyboard_poll_status(status) {
        KeyboardPollAction::NoData => KeyboardPollResult::NoData,
        KeyboardPollAction::ReadScancode => {
            let scancode: u8;
            unsafe {
                asm!("in al, dx", in("dx") DATA_PORT, out("al") scancode,
                    options(nomem, nostack, preserves_flags));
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
                    options(nomem, nostack, preserves_flags));
            }
            KeyboardPollResult::AuxiliaryDiscarded
        }
        KeyboardPollAction::DiscardControllerError { output_pending } => {
            if output_pending {
                let _discarded: u8;
                unsafe {
                    asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                        options(nomem, nostack, preserves_flags));
                }
            }
            KeyboardPollResult::ControllerError
        }
    }
}

// --- PS/2 controller preparation -------------------------------------------

const DATA_PORT: u16 = 0x60;
const STATUS_COMMAND_PORT: u16 = 0x64;
const IO_POLL_LIMIT: u32 = 100_000;
const OUTPUT_DRAIN_LIMIT: u8 = 32;
const CONFIGURATION_CONTROLLED_BITS: u8 = 0x43;

/// Clear only the controller configuration bits owned by this initialization stage.
/// IRQ1, IRQ12 and translation are disabled; all unrelated bits are preserved.
pub(crate) const fn normalized_configuration(configuration: u8) -> u8 {
    configuration & !CONFIGURATION_CONTROLLED_BITS
}

/// True only while keyboard IRQ, auxiliary IRQ and translation remain disabled.
pub const fn keyboard_port_configuration_is_safe(configuration: u8) -> bool {
    configuration & CONFIGURATION_CONTROLLED_BITS == 0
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
                options(nomem, nostack, preserves_flags));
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
                options(nomem, nostack, preserves_flags));
        }
    }
}

#[inline]
fn wait_output_full() -> Result<u8, ControllerError> {
    for _ in 0..IO_POLL_LIMIT {
        let status: u8;
        unsafe {
            asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                options(nomem, nostack, preserves_flags));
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
            options(nomem, nostack, preserves_flags));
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
                    options(nomem, nostack, preserves_flags));
            }
            Ok(value)
        }
        ControllerOutputStatus::Auxiliary => {
            // This stage owns only the keyboard/controller command channel.
            // Consume but never reinterpret auxiliary-port data as a response.
            let _discarded: u8;
            unsafe {
                asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                    options(nomem, nostack, preserves_flags));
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
            options(nomem, nostack, preserves_flags));
    }
    Ok(())
}

/// Failure while exchanging one command byte with the keyboard device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceCommandIoError {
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
    let mut ack = CommandAckTracker::new(DEVICE_COMMAND_MAX_RESENDS);

    loop {
        write_controller_data(command).map_err(DeviceCommandIoError::Controller)?;
        let mut retry_command = false;

        for _ in 0..IO_POLL_LIMIT {
            let status: u8;
            unsafe {
                asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                    options(nomem, nostack, preserves_flags));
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
                            options(nomem, nostack, preserves_flags));
                    }
                    return Err(DeviceCommandIoError::Controller(
                        ControllerError::UnexpectedAuxiliaryOutput,
                    ));
                }
                ControllerOutputStatus::Keyboard => {
                    let response: u8;
                    unsafe {
                        asm!("in al, dx", in("dx") DATA_PORT, out("al") response,
                            options(nomem, nostack, preserves_flags));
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
    Controller(ControllerError),
    DeviceCommand(DeviceCommandIoError),
    Identification(KeyboardIdentifyError),
    Set1Configuration(KeyboardSet1ConfigureError),
    BatTimeout,
    BatFailed(u8),
    ScancodeQueueFull,
}

/// Enable the first PS/2 interface for polled device communication.
///
/// The controller's IRQ1, IRQ12 and translation configuration bits must stay
/// clear. The PIC IRQ1 line is intentionally not unmasked by this function.
pub fn enable_keyboard_port() -> Result<(), KeyboardInitError> {
    controller_command(0x20).map_err(KeyboardInitError::Controller)?;
    let before = read_controller_data().map_err(KeyboardInitError::Controller)?;
    if !keyboard_port_configuration_is_safe(before) {
        return Err(KeyboardInitError::Controller(
            ControllerError::ConfigurationReadbackMismatch,
        ));
    }

    controller_command(0xAE).map_err(KeyboardInitError::Controller)?;

    controller_command(0x20).map_err(KeyboardInitError::Controller)?;
    let after = read_controller_data().map_err(KeyboardInitError::Controller)?;
    if !keyboard_port_configuration_is_safe(after) {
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
                options(nomem, nostack, preserves_flags));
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
                        options(nomem, nostack, preserves_flags));
                }
                return Err(KeyboardInitError::Controller(
                    ControllerError::UnexpectedAuxiliaryOutput,
                ));
            }
            ControllerOutputStatus::Keyboard => {
                let response: u8;
                unsafe {
                    asm!("in al, dx", in("dx") DATA_PORT, out("al") response,
                        options(nomem, nostack, preserves_flags));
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
    for command in [0xF5, 0xF0, 0x01] {
        if let Err(error) = send_keyboard_command_byte(command) {
            command_failure = Some((command, error));
            break;
        }
    }

    // Always try to restore scanning, including when F5 may have succeeded
    // but its ACK was lost, or when scan-set selection failed part-way through.
    let restart = send_keyboard_command_byte(0xF4);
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
                options(nomem, nostack, preserves_flags));
        }
        match classify_controller_output_status(status) {
            ControllerOutputStatus::Empty => core::hint::spin_loop(),
            ControllerOutputStatus::Error { .. } => {
                discard_output_byte_if_full(status);
                return Err(KeyboardIdentifyFailure::Controller(
                    ControllerError::ControllerReportedError,
                ));
            }
            ControllerOutputStatus::Auxiliary => {
                let _discarded: u8;
                unsafe {
                    asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                        options(nomem, nostack, preserves_flags));
                }
                return Err(KeyboardIdentifyFailure::Controller(
                    ControllerError::UnexpectedAuxiliaryOutput,
                ));
            }
            ControllerOutputStatus::Keyboard => {
                let response: u8;
                unsafe {
                    asm!("in al, dx", in("dx") DATA_PORT, out("al") response,
                        options(nomem, nostack, preserves_flags));
                }
                return Ok(response);
            }
        }
    }
    Err(KeyboardIdentifyFailure::ResponseTimeout)
}

/// Identify the keyboard while scanning is paused.
///
/// The F4 restart is attempted even if the query or response parsing fails.
/// IRQ1 remains masked; this routine uses bounded polling only.
pub fn identify_keyboard() -> Result<KeyboardId, KeyboardIdentifyError> {
    // A timeout does not prove that F5 was rejected: the device may have
    // accepted it while its ACK was lost. Always attempt F4 recovery.
    if let Err(pause) = send_keyboard_command_byte(0xF5) {
        let restart = send_keyboard_command_byte(0xF4);
        return Err(recover_keyboard_after_pause_failure(pause, restart));
    }

    let identification = (|| -> Result<KeyboardId, KeyboardIdentifyFailure> {
        send_keyboard_command_byte(0xF2).map_err(KeyboardIdentifyFailure::Command)?;
        let prefix = read_keyboard_id_byte()?;
        let code = read_keyboard_id_byte()?;
        parse_keyboard_identification(prefix, code)
            .ok_or(KeyboardIdentifyFailure::InvalidPrefix(prefix))
    })();

    let restart = send_keyboard_command_byte(0xF4);
    finish_keyboard_identification(identification, restart)
}

/// Enable the keyboard port, reset it, validate BAT and identify the device,
/// then select the Set 1 scan-code set.
///
/// The controller must have passed `prepare_controller` first. IRQ1 remains
/// masked throughout; this routine performs bounded polling only. The
/// returned identifier lets callers distinguish supported keyboard classes
/// before a later, separately controlled IRQ activation stage.
pub fn initialize_keyboard_device() -> Result<KeyboardId, KeyboardInitError> {
    enable_keyboard_port()?;
    send_keyboard_command_byte(0xFF).map_err(KeyboardInitError::DeviceCommand)?;
    wait_keyboard_bat()?;

    let identification =
        identify_keyboard().map_err(KeyboardInitError::Identification)?;
    configure_keyboard_set1().map_err(KeyboardInitError::Set1Configuration)?;
    Ok(identification)
}

/// Put the legacy controller into a quiescent, inspectable state.
///
/// Both ports are disabled before pending output is drained. The controller
/// configuration byte is read for diagnostics, but not rewritten here: IRQ1
/// stays masked and keyboard scanning stays untouched until a later stage
/// explicitly validates device presence and command/response handling.
pub fn prepare_controller() -> Result<ControllerInfo, ControllerError> {
    if !controller_status_classification_is_valid() {
        return Err(ControllerError::StatusClassificationInvariantFailed);
    }
    controller_command(0xAD)?;
    controller_command(0xA7)?;

    let mut drained = false;
    for _ in 0..OUTPUT_DRAIN_LIMIT {
        let status: u8;
        unsafe {
            asm!("in al, dx", in("dx") STATUS_COMMAND_PORT, out("al") status,
                options(nomem, nostack, preserves_flags));
        }
        match classify_controller_output_status(status) {
            ControllerOutputStatus::Error { .. } => {
                discard_output_byte_if_full(status);
                return Err(ControllerError::ControllerReportedError);
            }
            ControllerOutputStatus::Empty => {
                drained = true;
                break;
            }
            ControllerOutputStatus::Keyboard | ControllerOutputStatus::Auxiliary => {}
        }
        let _discarded: u8;
        unsafe {
            asm!("in al, dx", in("dx") DATA_PORT, out("al") _discarded,
                options(nomem, nostack, preserves_flags));
        }
    }

    if !drained { return Err(ControllerError::OutputBufferTimeout); }

    controller_command(0x20)?;
    let initial_configuration = read_controller_data()?;
    let safe_configuration = normalized_configuration(initial_configuration);
    controller_command(0x60)?;
    write_controller_data(safe_configuration)?;

    controller_command(0x20)?;
    let configuration = read_controller_data()?;
    if configuration & CONFIGURATION_CONTROLLED_BITS != 0 {
        return Err(ControllerError::ConfigurationReadbackMismatch);
    }
    Ok(ControllerInfo { configuration })
}

// --- Set 1 scancode decoding ------------------------------------------------

pub const MOD_SHIFT: u8 = 1 << 0;
pub const MOD_CTRL: u8 = 1 << 1;
pub const MOD_ALT: u8 = 1 << 2;
pub const MOD_CAPS_LOCK: u8 = 1 << 3;

/// Modifier state attached to each decoded key transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyModifiers(u8);

impl KeyModifiers {
    pub const fn bits(self) -> u8 { self.0 }
    pub const fn contains(self, modifier: u8) -> bool { self.0 & modifier == modifier }
}

/// Normalized Set 1 transition; scancode is the seven-bit key code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyEvent {
    pub scancode: u8,
    pub extended: bool,
    pub pressed: bool,
    pub modifiers: KeyModifiers,
}

/// Translate a pressed Set 1 key event through the kernel's US ASCII keymap.
///
/// Releases, extended keys, and Ctrl/Alt combinations are intentionally not
/// translated. Caps Lock affects letters only; Shift selects punctuation and
/// number-row symbols independently.
pub fn key_event_to_ascii(event: KeyEvent) -> Option<u8> {
    if !event.pressed || event.extended
        || event.modifiers.contains(MOD_CTRL)
        || event.modifiers.contains(MOD_ALT)
    {
        return None;
    }

    let shift = event.modifiers.contains(MOD_SHIFT);
    let caps = event.modifiers.contains(MOD_CAPS_LOCK);
    let letter = match event.scancode {
        0x10 => Some(113), 0x11 => Some(119), 0x12 => Some(101),
        0x13 => Some(114), 0x14 => Some(116), 0x15 => Some(121),
        0x16 => Some(117), 0x17 => Some(105), 0x18 => Some(111),
        0x19 => Some(112), 0x1E => Some(97), 0x1F => Some(115),
        0x20 => Some(100), 0x21 => Some(102), 0x22 => Some(103),
        0x23 => Some(104), 0x24 => Some(106), 0x25 => Some(107),
        0x26 => Some(108), 0x2C => Some(122), 0x2D => Some(120),
        0x2E => Some(99), 0x2F => Some(118), 0x30 => Some(98),
        0x31 => Some(110), 0x32 => Some(109),
        _ => None,
    };
    if let Some(lower) = letter {
        return Some(if shift ^ caps { lower - 32 } else { lower });
    }

    let pair = match event.scancode {
        0x02 => (49, 33), 0x03 => (50, 64), 0x04 => (51, 35),
        0x05 => (52, 36), 0x06 => (53, 37), 0x07 => (54, 94),
        0x08 => (55, 38), 0x09 => (56, 42), 0x0A => (57, 40),
        0x0B => (48, 41), 0x0C => (45, 95), 0x0D => (61, 43),
        0x1A => (91, 123), 0x1B => (93, 125),
        0x27 => (59, 58), 0x28 => (39, 34), 0x29 => (96, 126),
        0x2B => (92, 124), 0x33 => (44, 60), 0x34 => (46, 62),
        0x35 => (47, 63),
        _ => return match event.scancode {
            0x01 => Some(27), 0x0E => Some(8), 0x0F => Some(9),
            0x1C => Some(10), 0x39 => Some(32), _ => None,
        },
    };
    Some(if shift { pair.1 } else { pair.0 })
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ScancodeDecoder {
    extended_pending: bool,
    pause_bytes_remaining: u8,
    left_shift: bool,
    right_shift: bool,
    left_ctrl: bool,
    right_ctrl: bool,
    left_alt: bool,
    right_alt: bool,
    caps_down: bool,
    caps_lock: bool,
}

impl ScancodeDecoder {
    pub const fn new() -> Self {
        Self {
            extended_pending: false, pause_bytes_remaining: 0,
            left_shift: false, right_shift: false,
            left_ctrl: false, right_ctrl: false,
            left_alt: false, right_alt: false,
            caps_down: false, caps_lock: false,
        }
    }

    pub const fn modifiers(&self) -> KeyModifiers {
        let mut bits = 0;
        if self.left_shift || self.right_shift { bits |= MOD_SHIFT; }
        if self.left_ctrl || self.right_ctrl { bits |= MOD_CTRL; }
        if self.left_alt || self.right_alt { bits |= MOD_ALT; }
        if self.caps_lock { bits |= MOD_CAPS_LOCK; }
        KeyModifiers(bits)
    }

    /// Prefixes and the five trailing Pause bytes do not emit events.
    /// E0 applies to exactly the next non-prefix byte.
    pub fn feed(&mut self, byte: u8) -> Option<KeyEvent> {
        if self.pause_bytes_remaining != 0 {
            self.pause_bytes_remaining -= 1;
            return None;
        }
        if byte == 0xE1 {
            self.extended_pending = false;
            self.pause_bytes_remaining = 5;
            return None;
        }
        if byte == 0xE0 {
            self.extended_pending = true;
            return None;
        }

        let extended = core::mem::replace(&mut self.extended_pending, false);
        let pressed = byte & 0x80 == 0;
        let scancode = byte & 0x7F;
        match (extended, scancode) {
            (false, 0x2A) => self.left_shift = pressed,
            (false, 0x36) => self.right_shift = pressed,
            (false, 0x1D) => self.left_ctrl = pressed,
            (true, 0x1D) => self.right_ctrl = pressed,
            (false, 0x38) => self.left_alt = pressed,
            (true, 0x38) => self.right_alt = pressed,
            (false, 0x3A) => {
                if pressed && !self.caps_down { self.caps_lock = !self.caps_lock; }
                self.caps_down = pressed;
            }
            _ => {}
        }
        Some(KeyEvent { scancode, extended, pressed, modifiers: self.modifiers() })
    }
}

/// Pop and decode the next available key event from the keyboard input queue.
///
/// Prefix bytes and the Pause sequence are consumed internally; this returns
/// None when the queue has no complete key transition. The caller owns the
/// decoder state, so this API has an explicit single-consumer state lifetime.
pub fn try_pop_key_event(decoder: &mut ScancodeDecoder) -> Option<KeyEvent> {
    while let Some(byte) = try_pop_scancode() {
        if let Some(event) = decoder.feed(byte) {
            return Some(event);
        }
    }
    None
}

/// Combined result of one bounded controller poll and one decoded input event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyboardInputPoll {
    /// Outcome of the hardware poll. `IrqNotMasked` means no queue data was consumed.
    pub controller: KeyboardPollResult,
    /// At most one decoded key transition from the shared input queue.
    pub event: Option<KeyEvent>,
}

/// Poll the initialized keyboard once, then return at most one decoded event.
///
/// Call only after keyboard device initialization and outside controller/device
/// command transactions. IRQ1 must remain masked for the polling producer; if
/// it is not masked this function leaves the consumer queue untouched. The
/// decoder remains caller-owned so modifier and prefix state has one lifetime.
pub fn poll_next_key_event(decoder: &mut ScancodeDecoder) -> KeyboardInputPoll {
    let controller = poll_keyboard();
    let event = if controller == KeyboardPollResult::IrqNotMasked {
        None
    } else {
        try_pop_key_event(decoder)
    };
    KeyboardInputPoll { controller, event }
}

// --- PS/2 device command response handling ---------------------------------

/// Result of classifying the first byte returned for a device command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceCommandResponse {
    /// Device accepted the command byte.
    Ack,
    /// Device asks the host to resend the command byte.
    Resend,
    /// A non-protocol byte; caller must preserve it as device data.
    Data(u8),
}

pub const fn classify_device_command_response(byte: u8) -> DeviceCommandResponse {
    match byte {
        0xFA => DeviceCommandResponse::Ack,
        0xFE => DeviceCommandResponse::Resend,
        value => DeviceCommandResponse::Data(value),
    }
}

/// State of a single command-byte ACK exchange.
///
/// The tracker does not perform I/O. It bounds RESEND retries and leaves
/// retransmission, timeout handling, and controller routing to the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AckProgress {
    Acknowledged,
    Retry,
    RetryLimitReached,
    UnexpectedData(u8),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommandAckTracker {
    resend_count: u8,
    max_resends: u8,
    acknowledged: bool,
    failed: bool,
}

impl CommandAckTracker {
    pub const fn new(max_resends: u8) -> Self {
        Self { resend_count: 0, max_resends, acknowledged: false, failed: false }
    }

    pub const fn resend_count(&self) -> u8 { self.resend_count }
    pub const fn is_acknowledged(&self) -> bool { self.acknowledged }
    pub const fn is_failed(&self) -> bool { self.failed }

    /// Consume one response byte. A Retry result means the caller may resend
    /// the exact command byte; RetryLimitReached is terminal and latched.
    pub fn observe(&mut self, byte: u8) -> AckProgress {
        if self.failed {
            return AckProgress::RetryLimitReached;
        }
        match classify_device_command_response(byte) {
            DeviceCommandResponse::Ack => {
                self.acknowledged = true;
                AckProgress::Acknowledged
            }
            DeviceCommandResponse::Resend if self.acknowledged => {
                self.failed = true;
                AckProgress::RetryLimitReached
            }
            DeviceCommandResponse::Resend if self.resend_count < self.max_resends => {
                self.resend_count += 1;
                AckProgress::Retry
            }
            DeviceCommandResponse::Resend => {
                self.failed = true;
                AckProgress::RetryLimitReached
            }
            DeviceCommandResponse::Data(value) => AckProgress::UnexpectedData(value),
        }
    }
}

/// Progress of a multi-byte device command sequence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandSequenceProgress {
    Accepted { index: usize, next_command: u8 },
    Complete,
    Retry { index: usize, command: u8, attempt: u8 },
    RetryLimitReached { index: usize },
    UnexpectedData { index: usize, byte: u8 },
}

/// Bounded ACK/RESEND state machine for a caller-owned command byte sequence.
/// It performs no port I/O; the caller sends the current byte, waits with a
/// bounded timeout, then feeds the response. Each accepted byte gets a fresh
/// retry budget, and RESEND always refers to the same command byte.
#[derive(Clone, Copy, Debug)]
pub struct DeviceCommandSequence<'a> {
    commands: &'a [u8],
    index: usize,
    resend_count: u8,
    max_resends: u8,
    complete: bool,
    failed: bool,
}

impl<'a> DeviceCommandSequence<'a> {
    pub const fn new(commands: &'a [u8], max_resends: u8) -> Self {
        Self {
            commands,
            index: 0,
            resend_count: 0,
            max_resends,
            complete: commands.is_empty(),
            failed: false,
        }
    }

    pub const fn current_command(&self) -> Option<u8> {
        if self.complete || self.failed { None } else { Some(self.commands[self.index]) }
    }

    pub const fn current_index(&self) -> usize { self.index }
    pub const fn resend_count(&self) -> u8 { self.resend_count }
    pub const fn is_complete(&self) -> bool { self.complete }
    pub const fn is_failed(&self) -> bool { self.failed }

    pub fn observe(&mut self, byte: u8) -> CommandSequenceProgress {
        if self.complete { return CommandSequenceProgress::Complete; }
        if self.failed {
            return CommandSequenceProgress::RetryLimitReached { index: self.index };
        }
        match classify_device_command_response(byte) {
            DeviceCommandResponse::Ack => {
                let accepted_index = self.index;
                self.index += 1;
                self.resend_count = 0;
                if self.index >= self.commands.len() {
                    self.complete = true;
                    CommandSequenceProgress::Complete
                } else {
                    CommandSequenceProgress::Accepted {
                        index: accepted_index,
                        next_command: self.commands[self.index],
                    }
                }
            }
            DeviceCommandResponse::Resend if self.resend_count < self.max_resends => {
                self.resend_count += 1;
                CommandSequenceProgress::Retry {
                    index: self.index,
                    command: self.commands[self.index as usize],
                    attempt: self.resend_count,
                }
            }
            DeviceCommandResponse::Resend => {
                self.failed = true;
                CommandSequenceProgress::RetryLimitReached { index: self.index }
            }
            DeviceCommandResponse::Data(value) => {
                CommandSequenceProgress::UnexpectedData { index: self.index, byte: value }
            }
        }
    }
}
),
        0x06 => (b'5', b'%'), 0x07 => (b'6', b'^'),
        0x08 => (b'7', b'&'), 0x09 => (b'8', b'*'),
        0x0A => (b'9', b'('), 0x0B => (b'0', b')'),
        0x0C => (b'-', b'_'), 0x0D => (b'=', b'+'),
        0x1A => (b'[', b'{'), 0x1B => (b']', b'}'),
        0x27 => (b';', b':'), 0x28 => (b'\'', b'"'),
        0x29 => (b'`', b'~'), 0x2B => (b'\\', b'|'),
        0x33 => (b',', b'<'), 0x34 => (b'.', b'>'),
        0x35 => (b'/', b'?'),
        _ => return match event.scancode {
            0x01 => Some(0x1B), 0x0E => Some(0x08),
            0x0F => Some(b'\t'), 0x1C => Some(b'\n'),
            0x39 => Some(b' '), _ => None,
        },
    };
    Some(if shift { pair.1 } else { pair.0 })
}

/// Stateful decoder for one ordered PS/2 Set 1-compatible byte stream.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScancodeDecoder {
    extended_pending: bool,
    pause_bytes_remaining: u8,
    left_shift: bool,
    right_shift: bool,
    left_ctrl: bool,
    right_ctrl: bool,
    left_alt: bool,
    right_alt: bool,
    caps_down: bool,
    caps_lock: bool,
}

impl ScancodeDecoder {
    pub const fn new() -> Self {
        Self {
            extended_pending: false, pause_bytes_remaining: 0,
            left_shift: false, right_shift: false,
            left_ctrl: false, right_ctrl: false,
            left_alt: false, right_alt: false,
            caps_down: false, caps_lock: false,
        }
    }

    pub const fn modifiers(&self) -> KeyModifiers {
        let mut bits = 0;
        if self.left_shift || self.right_shift { bits |= MOD_SHIFT; }
        if self.left_ctrl || self.right_ctrl { bits |= MOD_CTRL; }
        if self.left_alt || self.right_alt { bits |= MOD_ALT; }
        if self.caps_lock { bits |= MOD_CAPS_LOCK; }
        KeyModifiers(bits)
    }

    /// Prefixes and the five trailing Pause bytes do not emit events.
    /// E0 applies to exactly the next non-prefix byte.
    pub fn feed(&mut self, byte: u8) -> Option<KeyEvent> {
        if self.pause_bytes_remaining != 0 {
            self.pause_bytes_remaining -= 1;
            return None;
        }
        if byte == 0xE1 {
            self.extended_pending = false;
            self.pause_bytes_remaining = 5;
            return None;
        }
        if byte == 0xE0 {
            self.extended_pending = true;
            return None;
        }

        let extended = core::mem::replace(&mut self.extended_pending, false);
        let pressed = byte & 0x80 == 0;
        let scancode = byte & 0x7F;
        match (extended, scancode) {
            (false, 0x2A) => self.left_shift = pressed,
            (false, 0x36) => self.right_shift = pressed,
            (false, 0x1D) => self.left_ctrl = pressed,
            (true, 0x1D) => self.right_ctrl = pressed,
            (false, 0x38) => self.left_alt = pressed,
            (true, 0x38) => self.right_alt = pressed,
            (false, 0x3A) => {
                if pressed && !self.caps_down { self.caps_lock = !self.caps_lock; }
                self.caps_down = pressed;
            }
            _ => {}
        }
        Some(KeyEvent { scancode, extended, pressed, modifiers: self.modifiers() })
    }
}

/// Pop and decode the next available key event from the keyboard input queue.
///
/// Prefix bytes and the Pause sequence are consumed internally; this returns
/// None when the queue has no complete key transition. The caller owns the
/// decoder state, so this API has an explicit single-consumer state lifetime.
pub fn try_pop_key_event(decoder: &mut ScancodeDecoder) -> Option<KeyEvent> {
    while let Some(byte) = try_pop_scancode() {
        if let Some(event) = decoder.feed(byte) {
            return Some(event);
        }
    }
    None
}

/// Combined result of one bounded controller poll and one decoded input event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyboardInputPoll {
    /// Outcome of the hardware poll. `IrqNotMasked` means no queue data was consumed.
    pub controller: KeyboardPollResult,
    /// At most one decoded key transition from the shared input queue.
    pub event: Option<KeyEvent>,
}

/// Poll the initialized keyboard once, then return at most one decoded event.
///
/// Call only after keyboard device initialization and outside controller/device
/// command transactions. IRQ1 must remain masked for the polling producer; if
/// it is not masked this function leaves the consumer queue untouched. The
/// decoder remains caller-owned so modifier and prefix state has one lifetime.
pub fn poll_next_key_event(decoder: &mut ScancodeDecoder) -> KeyboardInputPoll {
    let controller = poll_keyboard();
    let event = if controller == KeyboardPollResult::IrqNotMasked {
        None
    } else {
        try_pop_key_event(decoder)
    };
    KeyboardInputPoll { controller, event }
}

// --- PS/2 device command response handling ---------------------------------

/// Result of classifying the first byte returned for a device command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceCommandResponse {
    /// Device accepted the command byte.
    Ack,
    /// Device asks the host to resend the command byte.
    Resend,
    /// A non-protocol byte; caller must preserve it as device data.
    Data(u8),
}

pub const fn classify_device_command_response(byte: u8) -> DeviceCommandResponse {
    match byte {
        0xFA => DeviceCommandResponse::Ack,
        0xFE => DeviceCommandResponse::Resend,
        value => DeviceCommandResponse::Data(value),
    }
}

/// State of a single command-byte ACK exchange.
///
/// The tracker does not perform I/O. It bounds RESEND retries and leaves
/// retransmission, timeout handling, and controller routing to the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AckProgress {
    Acknowledged,
    Retry,
    RetryLimitReached,
    UnexpectedData(u8),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommandAckTracker {
    resend_count: u8,
    max_resends: u8,
    acknowledged: bool,
    failed: bool,
}

impl CommandAckTracker {
    pub const fn new(max_resends: u8) -> Self {
        Self { resend_count: 0, max_resends, acknowledged: false, failed: false }
    }

    pub const fn resend_count(&self) -> u8 { self.resend_count }
    pub const fn is_acknowledged(&self) -> bool { self.acknowledged }
    pub const fn is_failed(&self) -> bool { self.failed }

    /// Consume one response byte. A Retry result means the caller may resend
    /// the exact command byte; RetryLimitReached is terminal and latched.
    pub fn observe(&mut self, byte: u8) -> AckProgress {
        if self.failed {
            return AckProgress::RetryLimitReached;
        }
        match classify_device_command_response(byte) {
            DeviceCommandResponse::Ack => {
                self.acknowledged = true;
                AckProgress::Acknowledged
            }
            DeviceCommandResponse::Resend if self.acknowledged => {
                self.failed = true;
                AckProgress::RetryLimitReached
            }
            DeviceCommandResponse::Resend if self.resend_count < self.max_resends => {
                self.resend_count += 1;
                AckProgress::Retry
            }
            DeviceCommandResponse::Resend => {
                self.failed = true;
                AckProgress::RetryLimitReached
            }
            DeviceCommandResponse::Data(value) => AckProgress::UnexpectedData(value),
        }
    }
}

/// Progress of a multi-byte device command sequence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandSequenceProgress {
    Accepted { index: usize, next_command: u8 },
    Complete,
    Retry { index: usize, command: u8, attempt: u8 },
    RetryLimitReached { index: usize },
    UnexpectedData { index: usize, byte: u8 },
}

/// Bounded ACK/RESEND state machine for a caller-owned command byte sequence.
/// It performs no port I/O; the caller sends the current byte, waits with a
/// bounded timeout, then feeds the response. Each accepted byte gets a fresh
/// retry budget, and RESEND always refers to the same command byte.
#[derive(Clone, Copy, Debug)]
pub struct DeviceCommandSequence<'a> {
    commands: &'a [u8],
    index: usize,
    resend_count: u8,
    max_resends: u8,
    complete: bool,
    failed: bool,
}

impl<'a> DeviceCommandSequence<'a> {
    pub const fn new(commands: &'a [u8], max_resends: u8) -> Self {
        Self {
            commands,
            index: 0,
            resend_count: 0,
            max_resends,
            complete: commands.is_empty(),
            failed: false,
        }
    }

    pub const fn current_command(&self) -> Option<u8> {
        if self.complete || self.failed { None } else { Some(self.commands[self.index]) }
    }

    pub const fn current_index(&self) -> usize { self.index }
    pub const fn resend_count(&self) -> u8 { self.resend_count }
    pub const fn is_complete(&self) -> bool { self.complete }
    pub const fn is_failed(&self) -> bool { self.failed }

    pub fn observe(&mut self, byte: u8) -> CommandSequenceProgress {
        if self.complete { return CommandSequenceProgress::Complete; }
        if self.failed {
            return CommandSequenceProgress::RetryLimitReached { index: self.index };
        }
        match classify_device_command_response(byte) {
            DeviceCommandResponse::Ack => {
                let accepted_index = self.index;
                self.index += 1;
                self.resend_count = 0;
                if self.index >= self.commands.len() {
                    self.complete = true;
                    CommandSequenceProgress::Complete
                } else {
                    CommandSequenceProgress::Accepted {
                        index: accepted_index,
                        next_command: self.commands[self.index],
                    }
                }
            }
            DeviceCommandResponse::Resend if self.resend_count < self.max_resends => {
                self.resend_count += 1;
                CommandSequenceProgress::Retry {
                    index: self.index,
                    command: self.commands[self.index as usize],
                    attempt: self.resend_count,
                }
            }
            DeviceCommandResponse::Resend => {
                self.failed = true;
                CommandSequenceProgress::RetryLimitReached { index: self.index }
            }
            DeviceCommandResponse::Data(value) => {
                CommandSequenceProgress::UnexpectedData { index: self.index, byte: value }
            }
        }
    }
}
