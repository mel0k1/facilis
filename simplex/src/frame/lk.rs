use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use x86_64::instructions::interrupts;

pub const IRQ_SAFE: bool = true;
const SPIN_DUMP: u64 = 20_000_000;

unsafe impl<T> Sync for Lk<T> {}

pub struct Lk<T> {
    c: UnsafeCell<T>,
    busy: AtomicBool,
    id: &'static str,
    holder: AtomicU64,
    holder_cpu: AtomicU64,
    since: AtomicU64,
    worst: AtomicU64,
}

impl<T> Lk<T> {
    pub const fn new(v: T, id: &'static str) -> Self {
        Lk {
            c: UnsafeCell::new(v),
            busy: AtomicBool::new(false),
            id,
            holder: AtomicU64::new(0),
            holder_cpu: AtomicU64::new(u64::MAX),
            since: AtomicU64::new(0),
            worst: AtomicU64::new(0),
        }
    }

    pub fn lock(&self) -> Lg<'_, T> {
        let if_was = IRQ_SAFE && interrupts::are_enabled();
        if IRQ_SAFE {
            interrupts::disable();
        }
        let mut spins = 0u64;
        while self.busy.swap(true, Ordering::Acquire) {
            spins += 1;
            if spins == SPIN_DUMP {
                self.dump(spins);
            }
            core::hint::spin_loop();
        }
        self.holder.store(crate::proc::current_id_raw(), Ordering::Relaxed);
        self.holder_cpu.store(crate::frame::smp::cpu_id() as u64, Ordering::Relaxed);
        self.since.store(crate::frame::legacy::uptime_ms(), Ordering::Relaxed);
        self.worst.fetch_max(spins, Ordering::Relaxed);
        Lg { l: self, if_was }
    }

    pub fn try_lock(&self) -> Option<Lg<'_, T>> {
        let if_was = IRQ_SAFE && interrupts::are_enabled();
        if IRQ_SAFE {
            interrupts::disable();
        }
        if self.busy.swap(true, Ordering::Acquire) {
            if IRQ_SAFE && if_was {
                interrupts::enable();
            }
            return None;
        }
        self.holder.store(crate::proc::current_id_raw(), Ordering::Relaxed);
        self.since.store(crate::frame::legacy::uptime_ms(), Ordering::Relaxed);
        Some(Lg { l: self, if_was })
    }

    pub fn peek<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let t = unsafe { &*self.c.get() };
        f(t)
    }

    fn dump(&self, spins: u64) {
        crate::log!(
            "lk: {} stuck spins={} holder=task {} cpu={} since {}ms now {}ms",
            self.id,
            spins,
            self.holder.load(Ordering::Relaxed),
            self.holder_cpu.load(Ordering::Relaxed),
            self.since.load(Ordering::Relaxed),
            crate::frame::legacy::uptime_ms()
        );
        let holder = self.holder.load(Ordering::Relaxed);
        if self.id == "SCHED" {
            crate::proc::task_dump_raw(holder);
        }
    }
}

pub struct Lg<'a, T> {
    l: &'a Lk<T>,
    if_was: bool,
}

impl<T> Drop for Lg<'_, T> {
    fn drop(&mut self) {
        self.l.holder.store(0, Ordering::Relaxed);
        self.l.since.store(0, Ordering::Relaxed);
        self.l.busy.store(false, Ordering::Release);
        if self.if_was {
            interrupts::enable();
        }
    }
}

impl<T> Deref for Lg<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { &*self.l.c.get() }
    }
}

impl<T> DerefMut for Lg<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.l.c.get() }
    }
}
