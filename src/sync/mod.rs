//! Minimal SMP-safe spin lock for kernel code.
//! The plain SpinLock does not mask local interrupts and must not be acquired
//! from an interrupt handler if interrupted code can hold the same lock. Use
//! IrqSpinLock for such shared state, while still following a bounded lock policy.
use core::cell::UnsafeCell;
use core::hint::spin_loop;
use core::marker::PhantomData;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering};

/// EFLAGS.IF: the only processor flag owned by IRQ lock restoration.
const EFLAGS_INTERRUPT_ENABLE: u32 = 1 << 9;

const fn interrupts_were_enabled(flags: u32) -> bool {
    flags & EFLAGS_INTERRUPT_ENABLE != 0
}

const _: [(); 1] = [(); interrupts_were_enabled(0x0000_0202) as usize];
const _: [(); 0] = [(); interrupts_were_enabled(0x0000_0002) as usize];
const _: [(); 1] = [(); interrupts_were_enabled(0xFFFF_FFFF) as usize];

/// Prove that no EFLAGS bit other than IF can request interrupt restoration.
const fn interrupt_enable_flag_isolated() -> bool {
    let mut bit = 0u32;
    while bit < u32::BITS {
        if interrupts_were_enabled(1u32 << bit) != (bit == 9) {
            return false;
        }
        bit += 1;
    }
    !interrupts_were_enabled(0) && interrupts_were_enabled(u32::MAX)
}

const _: [(); 1] = [(); interrupt_enable_flag_isolated() as usize];

pub struct SpinLock<T: ?Sized> {
    held: AtomicBool,
    value: UnsafeCell<T>,
}

unsafe impl<T: ?Sized + Send> Send for SpinLock<T> {}
unsafe impl<T: ?Sized + Send> Sync for SpinLock<T> {}

impl<T> SpinLock<T> {
    pub const fn new(value: T) -> Self {
        Self { held: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }

    pub fn into_inner(self) -> T { self.value.into_inner() }
}

impl<T: ?Sized> SpinLock<T> {
    /// Acquire the lock, spinning until it becomes available.
    pub fn lock(&self) -> SpinLockGuard<'_, T> {
        while self.held.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            while self.held.load(Ordering::Relaxed) { spin_loop(); }
        }
        SpinLockGuard { lock: self }
    }

    /// Attempt to acquire the lock without waiting.
    pub fn try_lock(&self) -> Option<SpinLockGuard<'_, T>> {
        self.held.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok().map(|_| SpinLockGuard { lock: self })
    }

    pub fn is_locked(&self) -> bool { self.held.load(Ordering::Relaxed) }
}

/// Holding this guard is what keeps the protected value exclusively borrowed.
#[must_use = "dropping the lock guard immediately releases the lock"]
pub struct SpinLockGuard<'a, T: ?Sized> { lock: &'a SpinLock<T> }

impl<T: ?Sized> Deref for SpinLockGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // The guard uniquely owns the lock until Drop releases it.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T: ?Sized> DerefMut for SpinLockGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // The guard uniquely owns the lock until Drop releases it.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T: ?Sized> Drop for SpinLockGuard<'_, T> {
    fn drop(&mut self) { self.lock.held.store(false, Ordering::Release); }
}


/// A spin lock that disables local maskable interrupts before acquisition.
///
/// This prevents a local interrupt handler from preempting code that holds the
/// same lock and then spinning forever on that lock. The atomic state still
/// serializes access across CPUs. This is not a substitute for an IRQ-safe
/// locking policy on every shared resource: handlers must remain bounded and
/// must not acquire locks in an inconsistent order.
pub struct IrqSpinLock<T: ?Sized> {
    held: AtomicBool,
    value: UnsafeCell<T>,
}

unsafe impl<T: ?Sized + Send> Send for IrqSpinLock<T> {}
unsafe impl<T: ?Sized + Send> Sync for IrqSpinLock<T> {}

impl<T> IrqSpinLock<T> {
    pub const fn new(value: T) -> Self {
        Self { held: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }

    pub fn into_inner(self) -> T { self.value.into_inner() }
}

impl<T: ?Sized> IrqSpinLock<T> {
    /// Acquire the lock after saving EFLAGS and disabling local interrupts.
    pub fn lock(&self) -> IrqSpinLockGuard<'_, T> {
        let interrupt_flags = unsafe { irq_save_disable() };
        while self.held.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            while self.held.load(Ordering::Relaxed) { spin_loop(); }
        }
        IrqSpinLockGuard { lock: self, interrupt_flags, released: false, _not_send: PhantomData }
    }

    /// Try to acquire the lock; restore the caller's interrupt state on failure.
    pub fn try_lock(&self) -> Option<IrqSpinLockGuard<'_, T>> {
        let interrupt_flags = unsafe { irq_save_disable() };
        match self.held.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed) {
            Ok(_) => Some(IrqSpinLockGuard { lock: self, interrupt_flags, released: false, _not_send: PhantomData }),
            Err(_) => {
                unsafe { irq_restore(interrupt_flags); }
                None
            }
        }
    }

    pub fn is_locked(&self) -> bool { self.held.load(Ordering::Relaxed) }
}

/// Exercise plain spin-lock try-acquire contention and release semantics.
///
/// The held bit is set directly to model another CPU owning the lock; no
/// protected value is accessed until a successful guard has been acquired.
pub(crate) fn spin_lock_self_test() -> bool {
    let lock = SpinLock::new(0u32);
    if lock.is_locked() {
        return false;
    }

    // Model a contended lock without introducing a second execution context.
    lock.held.store(true, Ordering::Relaxed);
    let contention_preserved = lock.try_lock().is_none()
        && lock.is_locked()
        && unsafe { *lock.value.get() == 0 };
    lock.held.store(false, Ordering::Release);

    let Some(mut guard) = lock.try_lock() else {
        return false;
    };
    *guard = 0x51A7;
    let acquired_value_visible = lock.is_locked() && *guard == 0x51A7;
    drop(guard);

    contention_preserved
        && acquired_value_visible
        && !lock.is_locked()
        && *lock.lock() == 0x51A7
}

/// Exercise IRQ-lock acquisition, non-blocking contention, and controlled release.
///
/// The test preserves the caller's original IF state and performs all lock
/// transitions with local interrupts disabled, so it is safe during boot.
pub(crate) fn irq_spin_lock_self_test() -> bool {
    let original_flags = unsafe { irq_save_disable() };
    let result = (|| {
        let lock = IrqSpinLock::new(0u32);
        if lock.is_locked() {
            return false;
        }

        let mut guard = lock.lock();
        *guard = 0x51A7;
        // The lock must mask local IRQs before exposing the protected value.
        if interrupts_enabled_now()
            || !lock.is_locked()
            || lock.try_lock().is_some()
            // A failed nested try_lock must restore the disabled IF state
            // captured by its own irq_save_disable call, not enable IRQs.
            || interrupts_enabled_now()
            || !lock.is_locked()
        {
            return false;
        }
        // A second, independent IRQ lock models nested kernel lock layering.
        // Releasing the inner guard must leave the outer guard's IRQ mask intact.
        let inner = IrqSpinLock::new(0xBEEF_u32);
        let inner_guard = inner.lock();
        if interrupts_enabled_now() || *inner_guard != 0xBEEF {
            return false;
        }
        drop(inner_guard);
        if interrupts_enabled_now() || !lock.is_locked() {
            return false;
        }
        drop(guard);
        if interrupts_enabled_now() || lock.is_locked() || *lock.lock() != 0x51A7 {
            return false;
        }

        let guard = match lock.try_lock() {
            Some(guard) => guard,
            None => return false,
        };
        if !lock.is_locked() || *guard != 0x51A7 {
            return false;
        }
        let saved_flags = unsafe { guard.unlock_keep_irqs_disabled() };
        !lock.is_locked() && !interrupts_were_enabled(saved_flags)
    })();

    unsafe { irq_restore(original_flags); }
    result
}

/// Read IF without changing the caller's interrupt state.
#[inline]
fn interrupts_enabled_now() -> bool {
    let flags: u32;
    unsafe { core::arch::asm!("pushfd", "pop {0:e}", out(reg) flags); }
    interrupts_were_enabled(flags)
}

/// Save the caller's interrupt-enable state and disable local maskable IRQs.
#[inline]
unsafe fn irq_save_disable() -> u32 {
    let flags: u32;
    // Do not mark this asm as memory-free: CLI is an asynchronous-execution
    // boundary, so ordinary memory operations must not move across it.
    core::arch::asm!("pushfd", "pop {0:e}", "cli", out(reg) flags);
    flags
}

/// Restore only the caller's interrupt-enable state.
///
/// The lock guard must not roll back arithmetic/status flags or restore DF
/// from an earlier snapshot. Rust code relies on the ABI's clear-DF contract,
/// and condition flags are not part of this lock's preservation guarantee.
/// IF is the only processor flag this helper owns.
#[inline]
unsafe fn irq_restore(flags: u32) {
    if interrupts_were_enabled(flags) {
        // The lock has already been released with a Release store. Enabling
        // interrupts last prevents a local handler from observing it held.
        // Keep this a compiler memory barrier as well as a CPU instruction:
        // protected accesses must remain before interrupt delivery resumes.
        core::arch::asm!("sti");
    }
}

/// Holding this guard keeps the lock held and local IRQs masked.
#[must_use = "dropping the IRQ lock guard immediately releases the lock and restores IF"]
pub struct IrqSpinLockGuard<'a, T: ?Sized> {
    lock: &'a IrqSpinLock<T>,
    interrupt_flags: u32,
    released: bool,
    // The saved IF state belongs to the CPU that acquired this guard.
    // Prevent moving the guard to another CPU before Drop restores that state.
    _not_send: PhantomData<*mut ()>,
}

impl<T: ?Sized> IrqSpinLockGuard<'_, T> {
    /// Release the lock without restoring local interrupts.
    ///
    /// Returns the EFLAGS snapshot captured when the guard acquired the lock.
    /// This supports a scheduler handoff where shared state must be released
    /// before switching stacks, while local IRQs stay disabled until the
    /// destination context restores its own EFLAGS.
    ///
    /// # Safety
    /// The caller must keep interrupts disabled until a controlled context
    /// transition or explicitly restore the returned flags. Returning to
    /// ordinary execution with interrupts unexpectedly disabled can stall
    /// the kernel; restoring flags before a protected handoff can reintroduce
    /// a scheduler race.
    #[must_use = "the saved EFLAGS must be restored after the controlled context handoff"]
    pub unsafe fn unlock_keep_irqs_disabled(mut self) -> u32 {
        self.lock.held.store(false, Ordering::Release);
        self.released = true;
        self.interrupt_flags
    }
}

impl<T: ?Sized> Deref for IrqSpinLockGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // The guard uniquely owns the lock until Drop releases it.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T: ?Sized> DerefMut for IrqSpinLockGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // The guard uniquely owns the lock until Drop releases it.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T: ?Sized> Drop for IrqSpinLockGuard<'_, T> {
    fn drop(&mut self) {
        if !self.released {
            // Publish the protected data before restoring local interrupt delivery.
            self.lock.held.store(false, Ordering::Release);
            unsafe { irq_restore(self.interrupt_flags); }
            self.released = true;
        }
    }
}
