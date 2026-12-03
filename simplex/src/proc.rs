use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use alloc::alloc::{alloc as raw_alloc, Layout};
use core::sync::atomic::{AtomicU64, Ordering};
use spin::Mutex;
use x86_64::registers::control::{Cr3, Cr3Flags};
use x86_64::structures::paging::{Page, PhysFrame, Size4KiB};
use x86_64::VirtAddr;

use crate::elf;
use crate::frame::{self, stubs};
use crate::log;
use crate::mem::{alloc_frame, AddressSpace};

const USER_STACK_TOP: u64 = 0x7000_0000_0000;
const USER_STACK_PAGES: u64 = 16;
const USER_ENTRY_RSP: u64 = USER_STACK_TOP - 8;
const KSTACK_SIZE: usize = 65536;
const IDLE_STACK_SIZE: usize = 65536;
const IMAGE_SIZE: u64 = 20 * 8;
const RAX_OFFSET: u64 = 14 * 8;

static PROGRAMS: &[(&str, &[u8])] = &[
    (
        "init",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/embed/init")),
    ),
    (
        "fetch",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/embed/fetch")),
    ),
    (
        "hello",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/embed/hello")),
    ),
    (
        "clock",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/embed/clock")),
    ),
    (
        "shell",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/embed/shell")),
    ),
];

#[derive(Clone, Copy, PartialEq)]
enum State {
    Ready,
    BlockedOn(u64),
    BlockedKey,
    Sleeping(u64),
    Done(u64),
}

pub struct Task {
    id: u64,
    state: State,
    saved_rsp: u64,
    cr3: PhysFrame<Size4KiB>,
    _kstack: Box<[u8]>,
    fpu: Box<[u8]>,
    kstack_top: u64,
    io_ptr: u64,
    io_cap: u64,
}

pub struct Scheduler {
    tasks: Vec<Task>,
    ready: VecDeque<u64>,
    current: Option<u64>,
    next_id: u64,
}

static SCHED: Mutex<Scheduler> = Mutex::new(Scheduler {
    tasks: Vec::new(),
    ready: VecDeque::new(),
    current: None,
    next_id: 0,
});

#[repr(align(16))]
struct IdleStack([u8; IDLE_STACK_SIZE]);

static mut IDLE_STACK: IdleStack = IdleStack([0; IDLE_STACK_SIZE]);

fn set_rax(rsp: u64, val: u64) {
    unsafe { ((rsp + RAX_OFFSET) as *mut u64).write(val) };
}

fn write_idle_frame() -> u64 {
    let top = core::ptr::addr_of_mut!(IDLE_STACK) as *mut u8 as u64 + IDLE_STACK_SIZE as u64;
    let vals: [u64; 20] = [
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        stubs::idle_loop as usize as u64,
        frame::kernel_cs() as u64,
        0x202,
        top - 16,
        frame::kernel_ss() as u64,
    ];
    let frame_base = top - IMAGE_SIZE;
    let dst = frame_base as *mut u64;
    for (i, v) in vals.iter().enumerate() {
        unsafe { dst.add(i).write(*v) };
    }
    frame_base
}

pub fn record_saved(rsp: u64) {
    let mut s = SCHED.lock();
    if let Some(c) = s.current {
        s.tasks[c as usize].saved_rsp = rsp;
    }
}

pub fn current_id() -> u64 {
    SCHED.lock().current.unwrap_or(u64::MAX)
}

pub fn schedule_switch() {
    loop {
        let chosen = {
            let mut s = SCHED.lock();
            let next = match s.ready.pop_front() {
                Some(id) => Some(id as usize),
                None => match s.current {
                    Some(c) if s.tasks[c as usize].state == State::Ready => Some(c as usize),
                    _ => None,
                },
            };
            match next {
                None => None,
                Some(idx) => {
                    if let Some(c) = s.current {
                        if c != idx as u64 && s.tasks[c as usize].state == State::Ready {
                            s.ready.push_back(c);
                        }
                    }
                    let prev_fpu = s.current.map(|c| s.tasks[c as usize].fpu.as_ptr() as *mut u8);
                    let next_fpu = s.tasks[idx].fpu.as_ptr() as *mut u8;
                    let same_task = s.current == Some(idx as u64);
                    s.current = Some(idx as u64);
                    let t = &mut s.tasks[idx];
                    frame::set_kernel_stack(VirtAddr::new(t.kstack_top));
                    unsafe { Cr3::write(t.cr3, Cr3Flags::empty()) };
                    Some((prev_fpu, next_fpu, same_task, t.saved_rsp))
                }
            }
        };
        match chosen {
            Some((prev_fpu, next_fpu, same_task, rsp)) => {
                let scratch = stubs::scratch_ptr();
                if let Some(p) = prev_fpu {
                    unsafe { core::ptr::copy_nonoverlapping(scratch, p, 512) };
                    if !same_task {
                        unsafe { core::ptr::copy_nonoverlapping(next_fpu, scratch, 512) };
                    }
                } else {
                    unsafe { core::ptr::copy_nonoverlapping(next_fpu, scratch, 512) };
                }
                unsafe { stubs::restore_task(rsp) };
            }
            None => {
                let mut s = SCHED.lock();
                let alive = s.tasks.iter().any(|t| !matches!(t.state, State::Done(_)));
                if !alive {
                    drop(s);
                    frame::halt("no runnable tasks, halting");
                }
                if s.current.is_none() {
                    drop(s);
                    return;
                }
                s.current = None;
                let rsp = write_idle_frame();
                drop(s);
                unsafe { stubs::restore_task(rsp) };
            }
        }
    }
}

fn programs_blob(name: &[u8]) -> Option<&'static [u8]> {
    PROGRAMS
        .iter()
        .find(|(n, _)| n.as_bytes() == name)
        .map(|(_, b)| *b)
}

fn create_task(blob: &'static [u8]) -> Task {
    let space = AddressSpace::new();
    let entry = elf::load(blob, &space).expect("bad elf");
    for i in 1..=USER_STACK_PAGES {
        let page = Page::containing_address(VirtAddr::new(USER_STACK_TOP - i * 4096));
        let frame = alloc_frame().expect("out of frames for user stack");
        space.map_page(page, frame, false);
    }
    let layout = Layout::from_size_align(KSTACK_SIZE, 16).unwrap();
    let ptr = unsafe { raw_alloc(layout) };
    let kslice = unsafe { core::slice::from_raw_parts_mut(ptr, KSTACK_SIZE) };
    let kbox = unsafe { Box::from_raw(kslice as *mut [u8]) };
    let fpu_layout = Layout::from_size_align(512, 16).unwrap();
    let fptr = unsafe { raw_alloc(fpu_layout) };
    unsafe { core::ptr::copy_nonoverlapping(stubs::scratch_ptr(), fptr, 512) };
    let fpu = unsafe {
        Box::from_raw(core::slice::from_raw_parts_mut(fptr, 512) as *mut [u8])
    };
    let kstack_top = ptr as u64 + KSTACK_SIZE as u64;
    let saved_rsp = kstack_top - IMAGE_SIZE;
    let vals: [u64; 20] = [
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        entry,
        frame::user_cs() as u64,
        0x202,
        USER_ENTRY_RSP,
        frame::user_ss() as u64,
    ];
    let base = saved_rsp as *mut u64;
    for (i, v) in vals.iter().enumerate() {
        unsafe { base.add(i).write(*v) };
    }
    Task {
        id: 0,
        state: State::Ready,
        saved_rsp,
        cr3: space.p4,
        _kstack: kbox,
        fpu,
        kstack_top,
        io_ptr: 0,
        io_cap: 0,
    }
}

fn push_task(blob: &'static [u8]) -> u64 {
    let mut s = SCHED.lock();
    let id = s.next_id;
    s.next_id += 1;
    let mut t = create_task(blob);
    t.id = id;
    s.tasks.push(t);
    s.ready.push_back(id);
    id
}

pub fn boot() -> ! {
    unsafe { stubs::init_fp() };
    let blob = programs_blob(b"init").expect("init program missing");
    log!("starting init");
    push_task(blob);
    loop {
        schedule_switch();
    }
}

pub fn spawn(name: &[u8]) -> u64 {
    match programs_blob(name) {
        Some(blob) => push_task(blob),
        None => 0,
    }
}

pub fn wait(target: u64, current: u64) -> Result<u64, ()> {
    if target == current {
        return Err(());
    }
    let mut s = SCHED.lock();
    let state = match s.tasks.get(target as usize) {
        None => return Err(()),
        Some(t) => t.state,
    };
    match state {
        State::Done(code) => Ok(code),
        _ => {
            s.tasks[current as usize].state = State::BlockedOn(target);
            drop(s);
            schedule_switch();
            Ok(0)
        }
    }
}

pub fn wake_sleepers(now: u64) {
    let mut s = SCHED.lock();
    for i in 0..s.tasks.len() {
        if let State::Sleeping(deadline) = s.tasks[i].state {
            if now >= deadline {
                set_rax(s.tasks[i].saved_rsp, 0);
                s.tasks[i].state = State::Ready;
                let id = s.tasks[i].id;
                s.ready.push_back(id);
            }
        }
    }
}

pub fn sleep_for(ms: u64) -> ! {
    let deadline = frame::legacy::uptime_ms() + ms;
    let mut s = SCHED.lock();
    let id = s.current.expect("sleep outside task");
    s.tasks[id as usize].state = State::Sleeping(deadline);
    drop(s);
    loop {
        schedule_switch();
    }
}

pub fn block_for_key(ptr: u64, cap: u64) -> ! {
    let mut s = SCHED.lock();
    let id = s.current.expect("read outside task");
    {
        let t = &mut s.tasks[id as usize];
        t.io_ptr = ptr;
        t.io_cap = cap;
        t.state = State::BlockedKey;
    }
    drop(s);
    loop {
        schedule_switch();
    }
}

pub fn key_wake() {
    let mut s = SCHED.lock();
    let idx = match (0..s.tasks.len()).find(|&i| s.tasks[i].state == State::BlockedKey) {
        Some(i) => i,
        None => return,
    };
    let (ptr, cap, cr3, rsp) = {
        let t = &s.tasks[idx];
        (t.io_ptr, t.io_cap, t.cr3, t.saved_rsp)
    };
    let res = match frame::keyboard::take(cap as usize) {
        Some(data) => crate::mem::user_write_in(cr3, VirtAddr::new(ptr), &data)
            .map(|n| n as u64)
            .unwrap_or(u64::MAX),
        None => u64::MAX,
    };
    set_rax(rsp, res);
    s.tasks[idx].state = State::Ready;
    let id = s.tasks[idx].id;
    s.ready.push_back(id);
}

pub fn yield_now() {
    let s = SCHED.lock();
    let id = s.current.expect("yield outside task");
    let rsp = s.tasks[id as usize].saved_rsp;
    set_rax(rsp, 0);
    drop(s);
    schedule_switch();
}

pub fn exit_current(code: u64) -> ! {
    let mut s = SCHED.lock();
    let id = s.current.expect("no current task");
    s.tasks[id as usize].state = State::Done(code);
    for i in 0..s.tasks.len() {
        let blocked = matches!(s.tasks[i].state, State::BlockedOn(x) if x == id);
        if blocked {
            let t = &mut s.tasks[i];
            set_rax(t.saved_rsp, code);
            t.state = State::Ready;
            let tid = t.id;
            s.ready.push_back(tid);
        }
    }
    drop(s);
    loop {
        schedule_switch();
    }
}

#[no_mangle]
extern "sysv64" fn timer_dispatch(saved_rsp: u64) {
    frame::legacy::TICKS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    frame::legacy::eoi_timer();
    wake_sleepers(frame::legacy::uptime_ms());
    record_saved(saved_rsp);
    schedule_switch();
}

#[no_mangle]
extern "sysv64" fn keyboard_dispatch(saved_rsp: u64) {
    let pushed = frame::keyboard::irq();
    frame::legacy::eoi_keyboard();
    if pushed {
        key_wake();
    }
    record_saved(saved_rsp);
    schedule_switch();
}
