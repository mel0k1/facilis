use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use x86_64::instructions::interrupts;

pub const IRQ_SAFE: bool = true;
const SPIN_DUMP: u64 = 20_000_000;

// lock-free uart: one outb per byte, bypasses every mutex
fn raw_puts(s: &[u8]) {
    for &b in s {
        crate::frame::io::outb(0x3F8, b);
    }
}

fn raw_num(mut v: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    if v == 0 {
        raw_puts(b"0");
        return;
    }
    while v > 0 {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    raw_puts(&buf[i..]);
}

unsafe impl<T> Sync for Lk<T> {}

pub struct Lk<T> {
    c: UnsafeCell<T>,
    busy: AtomicBool,
    id: &'static str,
    holder: AtomicU64,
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
        self.since.store(crate::dev::legacy::uptime_ms(), Ordering::Relaxed);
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
        self.since.store(crate::dev::legacy::uptime_ms(), Ordering::Relaxed);
        Some(Lg { l: self, if_was })
    }

    pub fn peek<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let t = unsafe { &*self.c.get() };
        f(t)
    }

    fn dump(&self, spins: u64) {
        // raw uart, no log!: the serial mutex may be held by the very
        // context this dump is trying to identify - a blocked print here
        // would hide the diagnostic entirely
        raw_puts(b"lk: ");
        raw_puts(self.id.as_bytes());
        raw_puts(b" stuck spins=");
        raw_num(spins);
        raw_puts(b" holder=task ");
        raw_num(self.holder.load(Ordering::Relaxed));
        raw_puts(b" since ");
        raw_num(self.since.load(Ordering::Relaxed));
        raw_puts(b"ms now ");
        raw_num(crate::dev::legacy::uptime_ms());
        raw_puts(b"ms\n");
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
