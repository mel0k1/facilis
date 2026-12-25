use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use spin::Mutex;
use x86_64::structures::paging::{Page, PhysFrame, Size4KiB};
use x86_64::VirtAddr;

use crate::elf;
use crate::frame::lk;
use crate::frame::mem::{alloc_frame, AddressSpace};
use crate::frame::task::{self as ftask, FPU_AREA, IMAGE_SIZE};
use crate::frame;
use crate::frame::{cpu_id, pu_id};
use crate::log;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub const USER_STACK_TOP: u64 = 0x7000_0000_0000;
pub const USER_STACK_PAGES: u64 = 16;

pub const USER_STACK_GUARD: u64 = USER_STACK_TOP - (USER_STACK_PAGES + 1) * 4096;
pub const STACK_GROW_PAGES: u64 = 512;
pub const STACK_GROW_MIN: u64 = USER_STACK_TOP - (USER_STACK_PAGES + STACK_GROW_PAGES) * 4096;
pub const USER_HEAP_BASE: u64 = 0x5000_0000;
pub const USER_HEAP_MAX: u64 = USER_HEAP_BASE + 2 * 1024 * 1024;
pub const MMAP_BASE: u64 = 0x6000_0000;
pub const MMAP_MAX: u64 = MMAP_BASE + 8 * 1024 * 1024;

#[derive(Clone, Copy)]
pub struct Vma {
    pub(crate) start: u64,
    pub(crate) end: u64,
    pub(crate) prot: u64,
    pub(crate) shared: bool,
    pub(crate) node: usize,
    pub(crate) off: u64,
    pub(crate) fsz: u64,
}

fn find_gap(vmas: &[Vma], from: u64, size: u64) -> Option<u64> {
    let mut cur = from;
    for v in vmas {
        if v.end <= cur {
            continue;
        }
        if cur.checked_add(size)? <= v.start {
            break;
        }
        cur = v.end;
    }
    match cur.checked_add(size) {
        Some(e) if e <= MMAP_MAX => Some(cur),
        _ => None,
    }
}

fn vma_split(vmas: &mut Vec<Vma>, at: u64) {
    if let Some(i) = vmas.iter().position(|v| v.start < at && v.end > at) {
        let tail = Vma {
            start: at,
            end: vmas[i].end,
            prot: vmas[i].prot,
            shared: vmas[i].shared,
            node: vmas[i].node,
            off: vmas[i].off + (at - vmas[i].start),
            fsz: vmas[i].fsz,
        };
        vmas[i].end = at;
        vmas.insert(i + 1, tail);
    }
}

fn vma_add(vmas: &mut Vec<Vma>, v: Vma) {
    let i = match vmas.iter().position(|x| x.start > v.start) {
        Some(i) => i,
        None => vmas.len(),
    };
    vmas.insert(i, v);
}

fn vma_cut(vmas: &mut Vec<Vma>, start: u64, end: u64) {
    vma_split(vmas, start);
    vma_split(vmas, end);
    vmas.retain(|v| v.start >= end || v.end <= start);
}

fn vma_reprot(vmas: &mut Vec<Vma>, start: u64, end: u64, prot: u64) {
    vma_split(vmas, start);
    vma_split(vmas, end);
    for v in vmas.iter_mut() {
        if v.start >= start && v.end <= end {
            v.prot = prot;
        }
    }
}

// 16K covers interrupt frames plus the deepest syscall paths (fs journal,
// net pump, exec's task build); 64K would cap concurrent tasks at ~60 by
// exhausting the 4M kernel heap alone
const KSTACK_SIZE: usize = 16384;
const PIPE_CAP: usize = 4096;
const FD_READ: u8 = 1;
const FD_WRITE: u8 = 2;

static PROGRAMS: &[(&str, &[u8])] = &[(
    "init",
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/embed/init")),
)];

#[derive(Clone, Copy, PartialEq)]
enum State {
    Ready,
    BlockedOn(u64),
    BlockedKey,
    BlockedPipeR(u64),
    BlockedPipeW(u64),
    BlockedSem(u64),
    BlockedMutex(u64),
    BlockedCv(u64),
    BlockedNet(u64),
    Sleeping(u64),
    Stopped,
    Done(u64),
}

#[derive(Clone, Copy, PartialEq)]
enum FdKind {
    Closed,
    Keyboard,
    Console,
    Pipe(u64),
    File(usize),
    Socket(u64),
}

#[derive(Clone, Copy)]
struct FdEntry {
    kind: FdKind,
    rights: u8,
    offset: u64,
}

impl FdEntry {
    fn closed() -> Self {
        FdEntry { kind: FdKind::Closed, rights: 0, offset: 0 }
    }
    fn keyboard() -> Self {
        FdEntry { kind: FdKind::Keyboard, rights: FD_READ, offset: 0 }
    }
    fn console() -> Self {
        FdEntry { kind: FdKind::Console, rights: FD_READ | FD_WRITE, offset: 0 }
    }
}

struct Pipe {
    buf: VecDeque<u8>,
    eof: bool,
    writers: u32,
    rq: VecDeque<u64>,
    wq: VecDeque<u64>,
}

static PIPES: Mutex<Vec<Pipe>> = Mutex::new(Vec::new());

static KBQ: Mutex<VecDeque<u64>> = Mutex::new(VecDeque::new());

struct Sem {
    count: i64,
}

static SEMS: Mutex<Vec<Sem>> = Mutex::new(Vec::new());

struct Kmutex {
    owner: u64,
    count: u32,
}

static MUTEXES: Mutex<Vec<Kmutex>> = Mutex::new(Vec::new());

pub const EPERM: i64 = 1;
pub const ENOENT: i64 = 2;
pub const ENOEXEC: i64 = 8;
pub const ESRCH: i64 = 3;
pub const EINTR: i64 = 4;
pub const EIO: i64 = 5;
pub const EBADF: i64 = 9;
pub const ECHILD: i64 = 10;
pub const EAGAIN: i64 = 11;
pub const ENOMEM: i64 = 12;
pub const EACCES: i64 = 13;
pub const EFAULT: i64 = 14;
pub const EBUSY: i64 = 16;
pub const EINVAL: i64 = 22;
pub const ESPIPE: i64 = 29;

static TERM: AtomicU64 = AtomicU64::new(1);

pub fn sys_setpgid(pid: u64, pgid: u64) -> u64 {
    let mut s = SCHED.lock();
    let cur = match s.current[cpu_id()] {
        Some(i) => s.tasks[i as usize].id,
        None => return err(EINVAL),
    };
    let target = if pid == 0 { cur } else { pid };
    let slot = match s.tasks.iter().position(|t| t.id == target && !matches!(t.state, State::Done(_))) {
        Some(i) => i,
        None => return err(ESRCH),
    };
    let self_id = s.tasks[slot].id;
    let self_sid = s.tasks[slot].sid;
    let new = if pgid == 0 { self_id } else { pgid };
    if new != self_id && !s.tasks.iter().any(|o| o.pgid == new && o.sid == self_sid && !matches!(o.state, State::Done(_))) {
        return err(EPERM);
    }
    s.tasks[slot].pgid = new;
    0
}

pub fn proc_status_for(pid: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let s = SCHED.lock();
        let mut found = false;
        for t in &s.tasks {
            if t.id != pid {
                continue;
            }
            found = true;
            push_dec(&mut out, b"pid ", t.id);
            push_dec(&mut out, b"\nppid ", t.ppid);
            push_dec(&mut out, b"\npgid ", t.pgid);
            push_dec(&mut out, b"\nsid ", t.sid);
            out.extend_from_slice(b"\nstate ");
            out.extend_from_slice(state_name(&t.state).as_bytes());
            let mut n = 0usize;
            for e in &t.fds {
                if !matches!(e.kind, FdKind::Closed) {
                    n += 1;
                }
            }
            push_dec(&mut out, b"\nfds ", n as u64);
            out.push(b'\n');
            break;
        }
        if !found {
            return None;
        }
    }
    Some(out)
}

fn push_dec(out: &mut Vec<u8>, head: &[u8], v: u64) {
    out.extend_from_slice(head);
    if v == 0 {
        out.push(b'0');
        return;
    }
    let mut tmp = [0u8; 20];
    let mut n = 0;
    let mut x = v;
    while x > 0 {
        tmp[n] = b'0' + (x % 10) as u8;
        x /= 10;
        n += 1;
    }
    for i in 0..n {
        out.push(tmp[n - 1 - i]);
    }
}

fn proc_pid_alive(pid: u64) -> bool {
    let s = SCHED.lock();
    s.tasks
        .iter()
        .any(|t| t.id == pid && !matches!(t.state, State::Done(_)))
}

fn open_proc_status(pid: u64) -> u64 {
    if !proc_pid_alive(pid) || !crate::fs::proc_pid_node(pid) {
        return err(ENOENT);
    }
    let mut p: Vec<u8> = b"/proc/".to_vec();
    let mut tmp = [0u8; 20];
    let mut n = 0;
    let mut x = pid;
    while x > 0 {
        tmp[n] = b'0' + (x % 10) as u8;
        x /= 10;
        n += 1;
    }
    for i in 0..n {
        p.push(tmp[n - 1 - i]);
    }
    let (node, rights) = match crate::fs::open(&p, crate::fs::MODE_RDONLY) {
        Some(v) => v,
        None => return err(ENOENT),
    };
    let mut s = SCHED.lock();
    let id = match s.current[cpu_id()] {
        Some(i) => i,
        None => return err(EBADF),
    };
    let fd = s.tasks[id as usize].alloc_fd();
    s.tasks[id as usize].fds[fd as usize] =
        FdEntry { kind: FdKind::File(node), rights, offset: 0 };
    fd
}

// allocate an fd for a freshly created socket (id from net::socket_open)
pub fn socket_fd(id: u64) -> u64 {
    let mut s = SCHED.lock();
    let slot = match s.current[cpu_id()] {
        Some(i) => i,
        None => return err(EBADF),
    };
    let fd = s.tasks[slot as usize].alloc_fd();
    s.tasks[slot as usize].fds[fd as usize] = FdEntry {
        kind: FdKind::Socket(id),
        rights: FD_READ | FD_WRITE,
        offset: 0,
    };
    fd
}

// the socket id behind an fd, if it is one
pub fn fd_socket(fd: u64) -> Option<u64> {
    let s = SCHED.lock();
    let id = s.current[cpu_id()]?;
    let e = s.tasks[id as usize].fds.get(fd as usize)?;
    match e.kind {
        FdKind::Socket(x) => Some(x),
        _ => None,
    }
}

pub fn fifo_open_reset(h: u64) {
    let mut ps = PIPES.lock();
    if h == 0 || (h as usize) > ps.len() {
        return;
    }
    ps[(h - 1) as usize].eof = false;
}

pub fn has_pending_blocker() -> bool {
    let s = SCHED.lock();
    match s.current[cpu_id()] {
        Some(i) => {
            let t = &s.tasks[i as usize];
            let cont = 1u64 << SIGCONT;
            t.pending & !cont != 0
        }
        None => false,
    }
}

pub fn sys_getppid() -> u64 {
    let s = SCHED.lock();
    match s.current[cpu_id()] {
        Some(i) => s.tasks[i as usize].ppid,
        None => 0,
    }
}

pub fn sys_umount(ptr: u64, len: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return err(EINVAL);
    }
    let path = match uread_fill(ptr, len as usize) {
        Some(p) => p,
        None => return err(EFAULT),
    };
    let mut open_files: Vec<usize> = Vec::new();
    {
        let s = SCHED.lock();
        for t in &s.tasks {
            for e in &t.fds {
                if let FdKind::File(n) = e.kind {
                    open_files.push(n);
                }
            }
        }
    }
    crate::fs::umount(&path, &open_files)
}

pub fn sys_getpgid(pid: u64) -> u64 {
    let mut s = SCHED.lock();
    let cur = match s.current[cpu_id()] {
        Some(i) => s.tasks[i as usize].id,
        None => return u64::MAX,
    };
    let target = if pid == 0 { cur } else { pid };
    match s.tasks.iter().position(|t| t.id == target) {
        Some(i) => s.tasks[i].pgid,
        None => u64::MAX,
    }
}

pub fn sys_setsid() -> u64 {
    let mut s = SCHED.lock();
    let cur = match s.current[cpu_id()] {
        Some(i) => i as usize,
        None => return u64::MAX,
    };
    let self_id = s.tasks[cur].id;
    if s.tasks.iter().any(|t| t.pgid == self_id && t.id != self_id) {
        return err(EPERM);
    }
    s.tasks[cur].pgid = self_id;
    s.tasks[cur].sid = self_id;
    self_id
}

pub fn sys_tcsetpgrp(pgid: u64) -> u64 {
    let mut s = SCHED.lock();
    let cur_sid = match s.current[cpu_id()] {
        Some(i) => s.tasks[i as usize].sid,
        None => return u64::MAX,
    };
    let ok = s.tasks.iter().any(|t| t.pgid == pgid && t.sid == cur_sid);
    drop(s);
    if !ok {
        return err(ESRCH);
    }
    TERM.store(pgid, Ordering::Relaxed);
    0
}

pub fn sys_tcgetpgrp() -> u64 {
    TERM.load(Ordering::Relaxed)
}

pub const fn err(code: i64) -> u64 {
    (-(code)) as u64
}

pub struct Task {
    id: u64,
    state: State,
    reaped: bool,
    saved_rsp: u64,
    cr3: PhysFrame<Size4KiB>,
    _kstack: Box<[u8]>,
    fpu: Box<[u8]>,
    kstack_top: u64,
    io_ptr: u64,
    io_cap: u64,
    io_done: u64,
    fds: Vec<FdEntry>,
    no_preempt: bool,
    heap_top: u64,
    mmap_next: u64,
    pgid: u64,
    sid: u64,
    ppid: u64,
    vmas: Vec<Vma>,
    pending: u64,
    pendingq: VecDeque<u64>,
    rtq: VecDeque<(u64, u64)>,
    handlers: [u64; 64],
    sigflags: [u64; 64],
    sigtramp: u64,
    sigmask: u64,
    sigold: u64,
    insig: bool,
    alt_sp: u64,
    alt_size: u64,
    alt_on: bool,
}

pub const SA_RESTART: u64 = 1;

impl Task {
    fn alloc_fd(&mut self) -> u64 {
        for i in 0..self.fds.len() {
            if self.fds[i].kind == FdKind::Closed {
                return i as u64;
            }
        }
        self.fds.push(FdEntry::closed());
        (self.fds.len() - 1) as u64
    }
}

pub struct Scheduler {
    tasks: Vec<Task>,
    ready: VecDeque<u64>,
    free_slots: Vec<usize>,
    current: [Option<u64>; 2],
    local: [VecDeque<u64>; 2],
    pending_free: Vec<usize>,
    next_id: u64,
}

static SCHED: lk::Lk<Scheduler> = lk::Lk::new(
    Scheduler {
        tasks: Vec::new(),
        ready: VecDeque::new(),
        free_slots: Vec::new(),
        current: [None, None],
        local: [VecDeque::new(), VecDeque::new()],
        pending_free: Vec::new(),
        next_id: 0,
    },
    "SCHED",
);

static CURRENT_ID: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

// idle-path services: the tick handler runs with interrupts off, so it
// may only do the cheap fs cache write-back (as before the net work).
// The socket pump needs dma and heap work with interrupts on - the idle
// thread runs it via idle_hook, and a tick must not can that mid-run
// (dispatching a task onto this cpu would spin it forever on the net
// mutex the interrupted hook holds), hence the dispatch guard below.
static IDLE_SVC: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

// when the idle hook started pumping, so a tick can force-dispatch if the
// hook is wedged for too long instead of pinning the scheduler forever
static IDLE_SVC_TS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

const IDLE_SVC_MAX_MS: u64 = 2000;

// true while the idle hook holds this cpu's services; a tick must not
// dispatch a task onto the net lock the interrupted hook holds - unless
// the hook has been stuck for IDLE_SVC_MAX_MS, then dispatch anyway
fn idle_busy() -> bool {
    let cpu = cpu_id();
    IDLE_SVC[cpu].load(Ordering::Acquire)
        && crate::dev::legacy::uptime_ms().saturating_sub(IDLE_SVC_TS[cpu].load(Ordering::Relaxed))
            < IDLE_SVC_MAX_MS
}

fn idle_services() {
    let cpu = cpu_id();
    if !IDLE_SVC[cpu].swap(true, Ordering::AcqRel) {
        IDLE_SVC_TS[cpu].store(crate::dev::legacy::uptime_ms(), Ordering::Relaxed);
        crate::fs::cache_flush_aged(crate::dev::legacy::uptime_ms());
        IDLE_SVC[cpu].store(false, Ordering::Release);
    }
}

// the idle thread's pump hook, invoked between hlts by the asm loop
// through frame::stubs::idle_hook_shim; interrupts are on here. one
// completion per call: a long pass would trip the dispatch guard's
// watchdog, which force-dispatches a task onto the net mutex the
// interrupted hook still holds - a self-deadlock
pub fn idle_hook() {
    let cpu = cpu_id();
    if !IDLE_SVC[cpu].swap(true, Ordering::AcqRel) {
        IDLE_SVC_TS[cpu].store(crate::dev::legacy::uptime_ms(), Ordering::Relaxed);
        crate::net::pump_one();
        IDLE_SVC[cpu].store(false, Ordering::Release);
    }
}
static GRAVEYARD: spin::Mutex<Vec<(Box<[u8]>, Box<[u8]>)>> = spin::Mutex::new(Vec::new());

pub fn current_id_raw() -> u64 {
    CURRENT_ID[crate::frame::cpu_id()].load(Ordering::Relaxed)
}

pub fn state_name(s: &State) -> &'static str {
    match s {
        State::Ready => "ready",
        State::BlockedOn(_) => "blocked-on",
        State::BlockedKey => "blocked-key",
        State::BlockedPipeR(_) => "blocked-pipe-r",
        State::BlockedPipeW(_) => "blocked-pipe-w",
        State::BlockedSem(_) => "blocked-sem",
        State::BlockedMutex(_) => "blocked-mutex",
        State::BlockedCv(_) => "blocked-cv",
        State::BlockedNet(_) => "blocked-net",
        State::Sleeping(_) => "sleeping",
        State::Stopped => "stopped",
        State::Done(_) => "done",
    }
}

fn state_payload(s: &State) -> u64 {
    match s {
        State::Ready | State::BlockedKey | State::Stopped => 0,
        State::BlockedOn(x) | State::BlockedPipeR(x) | State::BlockedPipeW(x)
        | State::BlockedSem(x) | State::BlockedMutex(x) | State::BlockedCv(x)
        | State::BlockedNet(x) | State::Sleeping(x) | State::Done(x) => *x,
    }
}

pub fn task_dump_raw(holder: u64) {
    SCHED.peek(|s| {
        let cur = match s.current[cpu_id()] {
            Some(c) => c as u64,
            None => u64::MAX,
        };
        log!(
            "sched: tasks={} ready={} current_slot={} holder_task={}",
            s.tasks.len(),
            s.ready.len(),
            cur,
            holder
        );
        for (i, t) in s.tasks.iter().enumerate() {
            log!(
                "slot {} task {} {} {} {} rsp={:#x}",
                i,
                t.id,
                state_name(&t.state),
                state_payload(&t.state),
                if t.id == holder { "HOLDER" } else { "" },
                t.saved_rsp
            );
        }
    });
}

fn set_rax(rsp: u64, val: u64) {
    frame::ctx_set(rsp, frame::CTX_RAX, val);
}

pub fn record_saved(rsp: u64) {
    if (rsp >> 48) != 0xffff {
        return;
    }
    let mut s = SCHED.lock();
    if let Some(c) = s.current[cpu_id()] {
        s.tasks[c as usize].saved_rsp = rsp;
    }
}

pub fn current_id() -> u64 {
    let s = SCHED.lock();
    match s.current[cpu_id()] {
        Some(c) => s.tasks[c as usize].id,
        None => u64::MAX,
    }
}

pub fn peek_current(cpu: usize) -> Option<u64> {
    match SCHED.try_lock() {
        Some(s) => s.current[cpu],
        None => Some(u64::MAX),
    }
}

pub fn schedule_switch() {
    loop {
        let chosen = {
            let mut s = SCHED.lock();
            let mut i = 0;
            while i < s.pending_free.len() {
                let sl = s.pending_free[i];
                if !s.current.iter().any(|c| *c == Some(sl as u64)) {
                    s.free_slots.push(sl);
                    s.pending_free.remove(i);
                } else {
                    i += 1;
                }
            }
            let cur_ready = match s.current[cpu_id()] {
                Some(c) if s.tasks[c as usize].state == State::Ready => Some(c as usize),
                _ => None,
            };
            let mut i = 0;
            while i < s.tasks.len() {
                if s.tasks[i].state == State::Ready
                    && !s.current.iter().any(|c| *c == Some(i as u64))
                    && !s.ready.contains(&(i as u64))
                    && !s.local[0].contains(&(i as u64))
                    && !s.local[1].contains(&(i as u64))
                {
                    s.ready.push_back(i as u64);
                }
                i += 1;
            }
            let other = 1 - cpu_id();
            let next = 'pick: {
                let mut n = s.local[cpu_id()].len();
                while n > 0 {
                    n -= 1;
                    match s.local[cpu_id()].pop_front() {
                        Some(id) => {
                            if s.tasks[id as usize].state == State::Ready
                                && !s.current.iter().any(|c| *c == Some(id))
                            {
                                break 'pick Some(id as usize);
                            }
                            s.local[cpu_id()].push_back(id);
                        }
                        None => break,
                    }
                }
                let mut n = s.ready.len();
                while n > 0 {
                    n -= 1;
                    match s.ready.pop_front() {
                        Some(id) => {
                            if s.tasks[id as usize].state == State::Ready
                                && !s.current.iter().any(|c| *c == Some(id))
                            {
                                break 'pick Some(id as usize);
                            }
                            s.ready.push_back(id);
                        }
                        None => break,
                    }
                }
                let mut n = s.local[other].len();
                while n > 0 {
                    n -= 1;
                    match s.local[other].pop_front() {
                        Some(id) => {
                            if s.tasks[id as usize].state == State::Ready
                                && !s.current.iter().any(|c| *c == Some(id))
                            {
                                break 'pick Some(id as usize);
                            }
                            s.local[other].push_back(id);
                        }
                        None => break,
                    }
                }
                cur_ready
            };
            match next {
                None => None,
                Some(idx) if !idle_busy() => {
                    if let Some(c) = s.current[cpu_id()] {
                        if c != idx as u64 && s.tasks[c as usize].state == State::Ready {
                            s.local[cpu_id()].push_back(c);
                        }
                    }
                    let prev_fpu = s.current[cpu_id()].map(|c| s.tasks[c as usize].fpu.as_ptr() as *mut u8);
                    let next_fpu = s.tasks[idx].fpu.as_ptr() as *mut u8;
                    let same_task = s.current[cpu_id()] == Some(idx as u64);
                    s.current[cpu_id()] = Some(idx as u64);
                    s.ready.retain(|&x| x != idx as u64);
                    s.local[0].retain(|&x| x != idx as u64);
                    s.local[1].retain(|&x| x != idx as u64);
                    CURRENT_ID[cpu_id()].store(s.tasks[idx].id, Ordering::Relaxed);
                    let t = &mut s.tasks[idx];
                    frame::set_kernel_stack(VirtAddr::new(t.kstack_top));
                    frame::mem::switch_cr3(t.cr3);
                    x86_64::instructions::interrupts::disable();
                    Some((prev_fpu, next_fpu, same_task, t.saved_rsp))
                }
                // idle hook mid-pump on this cpu: let it finish first
                Some(_) => None,
            }
        };
        match chosen {
            Some((prev_fpu, next_fpu, same_task, rsp)) => {
                match prev_fpu {
                    Some(p) => {
                        frame::fpu_save(p);
                        if !same_task {
                            frame::fpu_load(next_fpu);
                        }
                    }
                    None => frame::fpu_load(next_fpu),
                }
                ftask::activate(rsp);
            }
            None => {
                let mut s = SCHED.lock();
                let mut i = 0;
                while i < s.pending_free.len() {
                    let sl = s.pending_free[i];
                    if !s.current.iter().any(|c| *c == Some(sl as u64)) {
                        s.free_slots.push(sl);
                        s.pending_free.remove(i);
                    } else {
                        i += 1;
                    }
                }
                let alive = s.tasks.iter().any(|t| !matches!(t.state, State::Done(_)));
                if !alive {
                    if s.tasks.is_empty() {
                        drop(s);
                        return;
                    }
                    drop(s);
                    frame::halt("no runnable tasks, halting");
                }
                if s.current[cpu_id()].is_none() {
                    drop(s);
                    idle_services();
                    return;
                }
                let prev_fpu = match s.current[cpu_id()] {
                    Some(c) => s.tasks[c as usize].fpu.as_ptr() as *mut u8,
                    None => core::ptr::null_mut(),
                };
                s.current[cpu_id()] = None;
                CURRENT_ID[cpu_id()].store(u64::MAX, Ordering::Relaxed);
                let rsp = ftask::idle_rsp(cpu_id());
                frame::set_kernel_stack(VirtAddr::new(rsp));
                drop(s);
                // pump only with interrupts on: this park path also runs from
                // fault/irq contexts (if off), where a nested fault inside
                // net_poll re-enters schedule_switch and self-deadlocks on NET
                if x86_64::instructions::interrupts::are_enabled() {
                    crate::net::pump();
                }
                crate::fs::cache_flush_aged(crate::dev::legacy::uptime_ms());
                if !prev_fpu.is_null() {
                    frame::fpu_save(prev_fpu);
                }
                ftask::activate(rsp);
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

fn load_blob(name: &[u8]) -> Option<(usize, Vec<u8>)> {
    if let Some((node, b)) = crate::fs::load_node(name) {
        return Some((node, b));
    }
    if name == b"init" {
        return Some((usize::MAX, programs_blob(b"init").expect("init program missing").to_vec()));
    }
    None
}

fn create_task(blob: &[u8], node: usize, argv: &[Vec<u8>], env: &[Vec<u8>]) -> Task {
    let space = AddressSpace::new();
    let mut prog_vmas: alloc::vec::Vec<Vma> = alloc::vec::Vec::new();
    let entry = elf::load(
        blob,
        if node == usize::MAX { None } else { Some(node) },
        &space,
        &mut prog_vmas,
    )
    .expect("bad elf");
    for i in 1..=USER_STACK_PAGES {
        let page = Page::containing_address(VirtAddr::new(USER_STACK_TOP - i * 4096));
        let frame = alloc_frame().expect("out of frames for user stack");
        space.map_page(page, frame, false);
    }
    let cr3 = space.p4;
    let mut sp = USER_STACK_TOP;
    let mut arg_ptrs: Vec<u64> = Vec::new();
    let mut env_ptrs: Vec<u64> = Vec::new();
    let mut put_str = |s: &[u8], sp: &mut u64| -> u64 {
        *sp -= (s.len() + 1) as u64;
        let mut bytes = Vec::with_capacity(s.len() + 1);
        bytes.extend_from_slice(s);
        bytes.push(0);
        let _ = crate::frame::mem::user_write_in(cr3, *sp, &bytes);
        *sp
    };
    for s in env {
        let p = put_str(s, &mut sp);
        env_ptrs.push(p);
    }
    for s in argv {
        let p = put_str(s, &mut sp);
        arg_ptrs.push(p);
    }
    sp &= !7;
    let envp = sp - 8 * (env.len() + 1) as u64;
    {
        let mut arr = Vec::new();
        for p in &env_ptrs {
            arr.extend_from_slice(&p.to_le_bytes());
        }
        arr.extend_from_slice(&0u64.to_le_bytes());
        let _ = crate::frame::mem::user_write_in(cr3, envp, &arr);
    }
    let argvp = envp - 8 * (argv.len() + 1) as u64;
    {
        let mut arr = Vec::new();
        for p in &arg_ptrs {
            arr.extend_from_slice(&p.to_le_bytes());
        }
        arr.extend_from_slice(&0u64.to_le_bytes());
        let _ = crate::frame::mem::user_write_in(cr3, argvp, &arr);
    }
    sp = argvp - 8;
    if sp % 16 == 0 {
        sp -= 8;
    }
    let _ = crate::frame::mem::user_write_in(cr3, sp, &(argv.len() as u64).to_le_bytes());
    let kbox = ftask::aligned_box(KSTACK_SIZE, 16);
    let mut fpu = ftask::aligned_box(FPU_AREA, 16);
    let snap = frame::fpu_snapshot();
    fpu.copy_from_slice(&snap);
    let kstack_top = kbox.as_ptr() as u64 + KSTACK_SIZE as u64;
    let saved_rsp = kstack_top - IMAGE_SIZE - ftask::INT_GUARD;
    let mut vals: [u64; 20] = [0; 20];
    vals[9] = argv.len() as u64;
    vals[10] = argvp;
    vals[11] = envp;
    vals[15] = entry;
    vals[16] = frame::user_cs() as u64;
    vals[17] = 0x202;
    vals[18] = sp;
    vals[19] = frame::user_ss() as u64;
    frame::ctx_load(saved_rsp, &vals);
    Task {
        id: 0,
        state: State::Ready,
        reaped: false,
        no_preempt: false,
        saved_rsp,
        cr3: space.p4,
        _kstack: kbox,
        fpu,
        kstack_top,
        io_ptr: 0,
        io_cap: 0,
        io_done: 0,
        fds: alloc::vec![FdEntry::keyboard(), FdEntry::console(), FdEntry::console()],
        heap_top: USER_HEAP_BASE,
        mmap_next: MMAP_BASE,
        pgid: 0,
        sid: 0,
        ppid: 0,
        vmas: prog_vmas,
        pending: 0,
        pendingq: VecDeque::new(),
        rtq: VecDeque::new(),
        handlers: [0; 64],
        sigflags: [0; 64],
        sigtramp: 0,
        sigmask: 0,
        sigold: 0,
        insig: false,
        alt_sp: 0,
        alt_size: 0,
        alt_on: false,
    }
}

fn place_task(t: Task, s: &mut Scheduler) -> usize {
    let chosen = match s.free_slots.pop() {
        Some(slot) => {
            s.local[0].retain(|&x| x != slot as u64);
            s.local[1].retain(|&x| x != slot as u64);
            s.ready.retain(|&x| x != slot as u64);
            let old = core::mem::replace(&mut s.tasks[slot], t);
            let mut gy = GRAVEYARD.lock();
            gy.push((old._kstack, old.fpu));
            while gy.len() > 4 {
                gy.remove(0);
            }
            slot
        }
        None => {
            let slot = s
                .tasks
                .iter()
                .position(|t| matches!(t.state, State::Done(_)));
            match slot {
                Some(i) => {
                    s.local[0].retain(|&x| x != i as u64);
                    s.local[1].retain(|&x| x != i as u64);
                    s.ready.retain(|&x| x != i as u64);
                    let old = core::mem::replace(&mut s.tasks[i], t);
                    let mut gy = GRAVEYARD.lock();
                    gy.push((old._kstack, old.fpu));
                    while gy.len() > 4 {
                        gy.remove(0);
                    }
                    i
                }
                None => {
                    s.tasks.push(t);
                    s.tasks.len() - 1
                }
            }
        }
    };
    chosen
}

fn push_task(blob: &[u8]) -> u64 {
    let mut s = SCHED.lock();
    let id = s.next_id;
    s.next_id += 1;
    let mut t = create_task(blob, usize::MAX, &[], &[]);
    t.id = id;
    match s.current[cpu_id()] {
        Some(c) => {
            t.pgid = s.tasks[c as usize].pgid;
            t.sid = s.tasks[c as usize].sid;
            t.ppid = s.tasks[c as usize].id;
        }
        None => {
            t.pgid = id;
            t.sid = id;
        }
    }
    let slot = place_task(t, &mut s);
    s.ready.push_back(slot as u64);
    id
}

pub fn pipe_create() -> u64 {
    let mut ps = PIPES.lock();
    ps.push(Pipe {
        buf: VecDeque::new(),
        eof: false,
        writers: 0,
        rq: VecDeque::new(),
        wq: VecDeque::new(),
    });
    ps.len() as u64
}

pub fn boot() -> ! {
    frame::fpu_init();
    frame::set_user_fault_hook(fault_dispatch);
    let (_, blob) = load_blob(b"init").expect("init program missing");
    TERM.store(0, Ordering::Relaxed);
    log!("starting init");
    let init_id = push_task(&blob);
    TERM.store(init_id, Ordering::Relaxed);

    loop {
        schedule_switch();
    }
}

pub fn fault_kill(kind: u64, cr2: u64, rip: u64) -> ! {
    let pid = current_id();
    let (code, what) = match kind {
        0 => (139u64, "user page fault"),
        1 => (136u64, "divide error"),
        2 => (132u64, "undefined instruction"),
        _ => (135u64, "general protection fault"),
    };
    crate::log!(
        "pid {} killed by {} cr2 {:#x} rip {:#x}",
        pid,
        what,
        cr2,
        rip
    );
    exit_current(code)
}

pub const SIGSEGV: u64 = 11;
pub const SIGILL: u64 = 4;

fn vma_resolve_in(slot: usize, cr2: u64, write: bool) -> bool {
    let (p4, prot, v) = {
        let mut s = SCHED.lock();
        let t = match s.tasks.get_mut(slot) {
            Some(t) => t,
            None => return false,
        };
        let v = match t.vmas.iter().find(|v| v.start <= cr2 && cr2 < v.end) {
            Some(v) => *v,
            None => return false,
        };
        if write && v.prot & 2 == 0 {
            return false;
        }
        (t.cr3, v.prot, v)
    };
    let page = Page::containing_address(VirtAddr::new(cr2));
    if crate::frame::mem::user_mapped(p4, page) {
        return false;
    }
    let page_va = page.start_address().as_u64();
    let fill = if v.node != 0 {
        let fo = v.off + (page_va - v.start);
        let dend = v.fsz.min(fo + 4096);
        if dend > fo {
            let chunk = (dend - fo) as usize;
            let mut buf = alloc::vec![0u8; chunk];
            let got = crate::fs::read_at(v.node, fo, &mut buf) as usize;
            if got < chunk {
                buf.truncate(got);
            }
            if !buf.is_empty() {
                Some(buf)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };
    let frame = match crate::frame::mem::alloc_frame() {
        Some(f) => f,
        None => return false,
    };
    crate::frame::mem::zero_frame(frame);
    crate::frame::mem::map_user_page_flags(
        p4,
        page,
        frame,
        crate::frame::mem::prot_page_flags(prot),
    );
    if let Some(data) = &fill {
        crate::frame::mem::write_frame(frame, 0, data);
    }
    true
}

fn vma_resolve(cr2: u64, err: u64) -> bool {
    let slot = match current_slot() {
        Some(s) => s,
        None => return false,
    };
    vma_resolve_in(slot, cr2, err & 2 != 0)
}

pub fn fault_dispatch(kind: u64, err: u64, cr2: u64, rip: u64, saved_rsp: u64) -> bool {
    if kind == 0 && cr2 >= STACK_GROW_MIN && cr2 < USER_STACK_TOP - USER_STACK_PAGES * 4096 {
        let p4 = {
            let mut s = SCHED.lock();
            match s.current[pu_id()] {
                Some(i) => s.tasks[i as usize].cr3,
                None => return false,
            }
        };
        let page = Page::containing_address(VirtAddr::new(cr2 & !0xFFF));
        if !crate::frame::mem::user_mapped(p4, page) {
            if let Some(frame) = crate::frame::mem::alloc_frame() {
                crate::frame::mem::zero_frame(frame);
                crate::frame::mem::map_user_page(p4, page, frame);
                return true;
            }
            return false;
        }
        return false;
    }
    if kind == 0 && err & 2 != 0 && crate::frame::mem::cow_resolve(cr2) {
        return true;
    }
    if kind == 0 && vma_resolve(cr2, err) {
        return true;
    }
    let sig = if kind == 0 { SIGSEGV } else { SIGILL };
    let handler = {
        let mut s = SCHED.lock();
        let id = match s.current[pu_id()] {
            Some(i) => i,
            None => return false,
        };
        s.tasks[id as usize].handlers[sig as usize]
    };
    if handler != 0 && raise_ctx(saved_rsp, sig, handler, 0) {
        return true;
    }
    fault_kill(kind, cr2, rip)
}

fn wake_sig_locked(s: &mut Scheduler, slot: usize, sig: u64) {
    let blocked = matches!(
        s.tasks[slot].state,
        State::BlockedKey
            | State::Sleeping(_)
            | State::BlockedPipeR(_)
            | State::BlockedPipeW(_)
            | State::BlockedSem(_)
            | State::BlockedMutex(_)
            | State::BlockedCv(_)
            | State::BlockedNet(_)
            | State::BlockedOn(_)
    );
    if !blocked {
        return;
    }
    if s.tasks[slot].sigmask & (1u64 << sig) != 0
        && sig != SIGCONT
        && sig != SIGKILL
        && sig != SIGSTOP
    {
        return;
    }
    let restartable = !matches!(s.tasks[slot].state, State::BlockedPipeW(_));
    let t = &mut s.tasks[slot];
    if t.sigflags[sig as usize] & SA_RESTART != 0 && restartable {
        let rip = frame::ctx_get(t.saved_rsp, frame::CTX_RIP);
        frame::ctx_set(t.saved_rsp, frame::CTX_RIP, rip.wrapping_sub(2));
    } else {
        set_rax(t.saved_rsp, err(EINTR));
    }
    t.state = State::Ready;
    s.ready.push_back(slot as u64);
}

pub fn sigint_all() {
    let mut s = SCHED.lock();
    for i in 0..s.tasks.len() {
        if s.tasks[i].id == 0 || matches!(s.tasks[i].state, State::Done(_)) {
            continue;
        }
        s.tasks[i].pendingq.push_back(SIGINT);
        s.tasks[i].pending |= 1u64 << SIGINT;
        if matches!(s.tasks[i].state, State::BlockedKey | State::Sleeping(_)) {
            set_rax(s.tasks[i].saved_rsp, err(EINTR));
            s.tasks[i].state = State::Ready;
            s.ready.push_back(i as u64);
        }
    }
}

pub fn spawn(name: &[u8]) -> u64 {
    spawn_adv(name, &[], 0, 0)
}

pub fn spawnex(name: &[u8], blob: &[u8]) -> u64 {
    spawn_adv(name, blob, 0, 0)
}

pub fn spawn_in(name: &[u8], handle: u64, mode: u64) -> u64 {
    let adv_mode = match mode {
        0 => 1u64,
        1 => 2u64,
        _ => return 0,
    };
    spawn_adv(name, &[], handle, adv_mode)
}

pub fn spawn_adv(name: &[u8], blob: &[u8], handle: u64, mode: u64) -> u64 {
    if mode > 2 {
        return 0;
    }
    if mode != 0 {
        let ok = {
            let ps = PIPES.lock();
            handle > 0 && (handle as usize) <= ps.len()
        };
        if !ok {
            return 0;
        }
    }
    let (blob_node, blob_data) = match load_blob(name) {
        Some(b) => b,
        None => return 0,
    };
    let mut argv: Vec<Vec<u8>> = Vec::new();
    argv.push(name.to_vec());
    let mut env: Vec<Vec<u8>> = Vec::new();
    if !blob.is_empty() {
        let mut in_env = false;
        for part in blob.split(|&b| b == 0) {
            if part.is_empty() {
                if in_env {
                    break;
                }
                in_env = true;
                continue;
            }
            if in_env {
                env.push(part.to_vec());
            } else {
                argv.push(part.to_vec());
            }
        }
    }
    let id = {
        let mut s = SCHED.lock();
        let id = s.next_id;
        s.next_id += 1;
        id
    };
    let mut t = create_task(&blob_data, blob_node, &argv, &env);
    t.id = id;
    let mut s = SCHED.lock();
    match s.current[cpu_id()] {
        Some(c) => {
            t.pgid = s.tasks[c as usize].pgid;
            t.sid = s.tasks[c as usize].sid;
            t.ppid = s.tasks[c as usize].id;
        }
        None => {
            t.pgid = id;
            t.sid = id;
        }
    }
    match mode {
        1 => t.fds[0] = FdEntry { kind: FdKind::Pipe(handle), rights: FD_READ, offset: 0 },
        2 => {
            t.fds[1] = FdEntry { kind: FdKind::Pipe(handle), rights: FD_WRITE, offset: 0 };
            PIPES.lock()[(handle - 1) as usize].writers += 1;
        }
        _ => {}
    }
    let slot = place_task(t, &mut s);
    s.ready.push_back(slot as u64);
    id
}

pub fn wait(target: u64, current: u64, nohang: bool) -> Result<u64, u64> {
    if target == current {
        return Err(err(EINVAL));
    }
    let mut s = SCHED.lock();
    let slot = match s.tasks.iter().position(|t| t.id == target) {
        Some(i) => i,
        None => return Err(err(ECHILD)),
    };
    let state = s.tasks[slot].state;
    match state {
        State::Done(code) => {
            if s.tasks[slot].reaped {
                return Err(err(ECHILD));
            }
            s.tasks[slot].reaped = true;
            if s.current.iter().any(|c| *c == Some(slot as u64)) {
                s.pending_free.push(slot);
            } else {
                s.free_slots.push(slot);
            }
            Ok(code)
        }
        _ => {
            if nohang {
                return Ok(0);
            }
            let cur_slot = match s.tasks.iter().position(|t| t.id == current) {
                Some(i) => i,
                None => return Err(err(ESRCH)),
            };
            s.tasks[cur_slot].state = State::BlockedOn(target);
            drop(s);
            schedule_switch();
            Ok(0)
        }
    }
}

pub fn fork_current() -> u64 {
    let mut s = SCHED.lock();
    let cur = match s.current[cpu_id()] {
        Some(i) => i as usize,
        None => return err(EAGAIN),
    };
    let child_id = s.next_id;
    s.next_id += 1;
    let shared: Vec<(u64, u64)> = s.tasks[cur]
        .vmas
        .iter()
        .filter(|v| v.shared)
        .map(|v| (v.start, v.end))
        .collect();
    let ppid = s.tasks[cur].id;
    let child_cr3 = match crate::frame::mem::fork_space(s.tasks[cur].cr3, &shared) {
        Some(c) => c,
        None => return err(ENOMEM),
    };
    crate::frame::mem::switch_cr3(s.tasks[cur].cr3);
    let snap = frame::ctx_snapshot(s.tasks[cur].saved_rsp);
    let fpu_src = frame::fpu_snapshot();
    let mut fds = s.tasks[cur].fds.clone();
    for e in &fds {
        if let FdKind::Pipe(h) = e.kind {
            if e.rights & FD_WRITE != 0 {
                PIPES.lock()[(h - 1) as usize].writers += 1;
            }
        }
    }
    let heap_top = s.tasks[cur].heap_top;
    let mmap_next = s.tasks[cur].mmap_next;
    let pgid = s.tasks[cur].pgid;
    let sid = s.tasks[cur].sid;
    let vmas = s.tasks[cur].vmas.clone();
    let handlers = s.tasks[cur].handlers;
    let sigflags = s.tasks[cur].sigflags;
    let sigtramp = s.tasks[cur].sigtramp;
    let sigmask = s.tasks[cur].sigmask;
    let kbox = ftask::aligned_box(KSTACK_SIZE, 16);
    let mut fpu = ftask::aligned_box(FPU_AREA, 16);
    fpu.copy_from_slice(&fpu_src);
    let kstack_top = kbox.as_ptr() as u64 + KSTACK_SIZE as u64;
    let saved_rsp = kstack_top - IMAGE_SIZE - ftask::INT_GUARD;
    let mut vals = snap;
    vals[14] = 0;
    frame::ctx_load(saved_rsp, &vals);
    let child = Task {
        id: child_id,
        state: State::Ready,
        reaped: false,
        saved_rsp,
        cr3: child_cr3,
        _kstack: kbox,
        fpu,
        kstack_top,
        io_ptr: 0,
        io_cap: 0,
        io_done: 0,
        fds,
        no_preempt: false,
        heap_top,
        mmap_next,
        pgid,
        sid,
        ppid,
        vmas,
        pending: 0,
        pendingq: VecDeque::new(),
        rtq: VecDeque::new(),
        handlers,
        sigflags,
        sigtramp,
        sigmask,
        sigold: 0,
        insig: false,
        alt_sp: 0,
        alt_size: 0,
        alt_on: false,
    };
    let slot = place_task(child, &mut s);
    s.ready.push_back(slot as u64);
    frame::ctx_set(s.tasks[cur].saved_rsp, frame::CTX_RAX, child_id);
    child_id
}

pub fn can_preempt() -> bool {
    let s = match SCHED.try_lock() {
        Some(g) => g,
        None => return false,
    };
    match s.current[cpu_id()] {
        Some(i) => !s.tasks[i as usize].no_preempt,
        None => true,
    }
}

pub fn set_no_preempt(on: bool) {
    let mut s = SCHED.lock();
    if let Some(i) = s.current[cpu_id()] {
        s.tasks[i as usize].no_preempt = on;
    }
}

pub fn current_slot() -> Option<usize> {
    let s = SCHED.lock();
    s.current[cpu_id()].map(|i| i as usize)
}

pub fn no_preempt_slot(slot: usize) -> bool {
    let s = SCHED.lock();
    s.tasks.get(slot).map(|t| t.no_preempt).unwrap_or(false)
}

pub fn set_no_preempt_slot(slot: usize, on: bool) {
    if let Some(t) = SCHED.lock().tasks.get_mut(slot) {
        t.no_preempt = on;
    }
}

pub fn no_preempt_get() -> bool {
    let s = SCHED.lock();
    match s.current[cpu_id()] {
        Some(i) => s.tasks[i as usize].no_preempt,
        None => false,
    }
}

pub fn wake_sleepers(now: u64) {
    let mut s = match SCHED.try_lock() {
        Some(g) => g,
        None => return,
    };
    for i in 0..s.tasks.len() {
        if let State::Sleeping(deadline) = s.tasks[i].state {
            if now >= deadline {
                set_rax(s.tasks[i].saved_rsp, 0);
                s.tasks[i].state = State::Ready;
                s.ready.push_back(i as u64);
            }
        }
    }
}

pub fn sig_pending() -> bool {
    let mut s = SCHED.lock();
    match s.current[cpu_id()] {
        Some(i) => s.tasks[i as usize].pending & !s.tasks[i as usize].sigmask != 0,
        None => false,
    }
}

fn sleep_chunk(ms: u64) {
    let deadline = crate::dev::legacy::uptime_ms() + ms;
    {
        let mut s = SCHED.lock();
        if let Some(id) = s.current[cpu_id()] {
            s.tasks[id as usize].state = State::Sleeping(deadline);
        }
    }
    loop {
        schedule_switch();
        let sleeping = {
            let mut s = SCHED.lock();
            match s.current[cpu_id()] {
                Some(i) => matches!(s.tasks[i as usize].state, State::Sleeping(_)),
                None => false,
            }
        };
        if !sleeping {
            return;
        }
    }
}

fn fd_ready(fd: u64) -> bool {
    let kind = {
        let mut s = SCHED.lock();
        let cur = match s.current[cpu_id()] {
            Some(i) => i as usize,
            None => return false,
        };
        match s.tasks[cur].fds.get(fd as usize) {
            Some(e) => e.kind,
            None => return false,
        }
    };
    match kind {
        FdKind::Keyboard | FdKind::Console => {
            let kb = KBQ.lock();
            !kb.is_empty()
        }
        FdKind::Pipe(h) => {
            let mut ps = PIPES.lock();
            match ps.get_mut((h - 1) as usize) {
                Some(p) => !p.buf.is_empty() || p.eof,
                None => false,
            }
        }
        FdKind::File(_) => true,
        FdKind::Socket(id) => crate::net::sock_ready(id),
        FdKind::Closed => false,
    }
}

pub fn sys_poll(ptr: u64, nfds: u64, timeout_ms: u64) -> u64 {
    if ptr == 0 || nfds == 0 || nfds > 64 {
        return err(EINVAL);
    }
    let bytes = (nfds as usize) * 8;
    let deadline = crate::dev::legacy::uptime_ms().saturating_add(timeout_ms);
    loop {
        let mut buf = match uread_fill(ptr, bytes) {
            Some(v) if v.len() == bytes => v,
            _ => return err(EFAULT),
        };
        let mut ready = 0u64;
        for i in 0..nfds as usize {
            let e = u64::from_le_bytes(buf[i * 8..i * 8 + 8].try_into().unwrap_or([0; 8]));
            let fd = e & 0xFFFF_FFFF;
            let ev = e >> 32;
            let mut rev = 0u64;
            if ev & 1 != 0 && fd_ready(fd) {
                rev |= 1;
                ready += 1;
            }
            let ne = e | (rev << 48);
            buf[i * 8..i * 8 + 8].copy_from_slice(&ne.to_le_bytes());
        }
        if uwrite_fill(ptr, &buf).is_none() {
            return err(EFAULT);
        }
        if ready > 0 || timeout_ms == 0 {
            return ready;
        }
        if crate::dev::legacy::uptime_ms() >= deadline {
            return 0;
        }
        let now = crate::dev::legacy::uptime_ms();
        let chunk = deadline.saturating_sub(now).min(10).max(1);
        sleep_chunk(chunk);
        if sig_pending() {
            return err(EINTR);
        }
    }
}

pub fn sleep_for(ms: u64) -> ! {
    let deadline = crate::dev::legacy::uptime_ms() + ms;
    let mut s = SCHED.lock();
    let id = s.current[cpu_id()].expect("sleep outside task");
    s.tasks[id as usize].state = State::Sleeping(deadline);
    drop(s);
    loop {
        schedule_switch();
    }
}

pub fn block_for_key(ptr: u64, cap: u64) -> ! {
    let mut s = SCHED.lock();
    let id = s.current[cpu_id()].expect("read outside task");
    {
        let t = &mut s.tasks[id as usize];
        t.io_ptr = ptr;
        t.io_cap = cap;
        t.io_done = 0;
        t.state = State::BlockedKey;
        KBQ.lock().push_back(t.id);
    }
    drop(s);
    if crate::dev::keyboard::has_data() {
        key_wake();
    }
    loop {
        schedule_switch();
    }
}

pub fn key_wake() {
    let job = {
        let mut s = match SCHED.try_lock() {
            Some(g) => g,
            None => return,
        };
        let id = loop {
            let front = KBQ.lock().pop_front();
            match front {
                None => return,
                Some(tid) => {
                    let ok = s
                        .tasks
                        .iter()
                        .any(|t| t.id == tid && t.state == State::BlockedKey);
                    if ok {
                        break tid;
                    }
                }
            }
        };
        let idx = match s.tasks.iter().position(|t| t.id == id) {
            Some(i) => i,
            None => return,
        };
        let (ptr, cap) = {
            let t = &s.tasks[idx];
            (t.io_ptr, t.io_cap)
        };
        (idx, ptr, cap)
    };
    let (idx, ptr, cap) = job;
    let res = match crate::dev::keyboard::take(cap as usize) {
        Some(data) => uwrite_fill_in(idx, ptr, &data).map(|n| n as u64).unwrap_or(u64::MAX),
        None => u64::MAX,
    };
    let mut s = SCHED.lock();
    let rsp = s.tasks[idx].saved_rsp;
    set_rax(rsp, res);
    s.tasks[idx].state = State::Ready;
    s.ready.push_back(idx as u64);
}

pub fn read_fd(fd: u64, ptr: u64, cap: u64) -> u64 {
    let entry = {
        let s = SCHED.lock();
        let id = match s.current[cpu_id()] {
            Some(i) => i,
            None => return err(EBADF),
        };
        match s.tasks[id as usize].fds.get(fd as usize) {
            Some(e) => *e,
            None => return err(EBADF),
        }
    };
    match entry.kind {
        FdKind::Keyboard if entry.rights & FD_READ != 0 => {
            let bg_group = {
                let mut s = SCHED.lock();
                let id = match s.current[cpu_id()] {
                    Some(i) => i,
                    None => return err(EBADF),
                };
                let t = &mut s.tasks[id as usize];
                if t.pgid != TERM.load(Ordering::Relaxed) {
                    t.pending |= 1u64 << 21;
                    true
                } else {
                    false
                }
            };
            if bg_group {
                return err(EIO);
            }
            match crate::dev::keyboard::take(cap as usize) {
                Some(data) => uwrite_fill(ptr, &data)
                    .map(|n| n as u64)
                    .unwrap_or(err(EFAULT)),
                None => block_for_key(ptr, cap),
            }
        }
        FdKind::Pipe(h) if entry.rights & FD_READ != 0 => pipe_read(h, ptr, cap),
        FdKind::File(node) if entry.rights & FD_READ != 0 => {
            let mut tmp: Vec<u8> = Vec::new();
            if tmp.try_reserve_exact(cap as usize).is_err() {
                return err(ENOMEM);
            }
            tmp.resize(cap as usize, 0);
            let n = crate::fs::read_at(node, entry.offset, &mut tmp);
            if n == u64::MAX {
                return err(EIO);
            }
            let res = uwrite_fill(ptr, &tmp[..n as usize])
                .map(|k| k as u64)
                .unwrap_or(u64::MAX);
            if res != u64::MAX {
                let mut s = SCHED.lock();
                let id = match s.current[cpu_id()] {
                    Some(i) => i,
                    None => return res,
                };
                s.tasks[id as usize].fds[fd as usize].offset += n;
            }
            res
        }
        FdKind::Closed => err(EBADF),
        _ => err(EACCES),
    }
}

pub fn uread_fill(ptr: u64, len: usize) -> Option<alloc::vec::Vec<u8>> {
    match crate::frame::mem::user_read(ptr, len) {
        Some(v) => Some(v),
        None => {
            let base = ptr & !0xFFF;
            let pages = ((ptr & 0xFFF) + len as u64 + 4095) / 4096;
            for i in 0..pages {
                let a = base.wrapping_add(i * 4096);
                let _ = vma_resolve(a, 0);
            }
            crate::frame::mem::user_read(ptr, len)
        }
    }
}

pub fn uwrite_fill(ptr: u64, data: &[u8]) -> Option<usize> {
    match crate::frame::mem::user_write(ptr, data) {
        Some(v) => Some(v),
        None => {
            let base = ptr & !0xFFF;
            let pages = ((ptr & 0xFFF) + data.len() as u64 + 4095) / 4096;
            for i in 0..pages {
                let a = base.wrapping_add(i * 4096);
                let _ = vma_resolve(a, 2);
            }
            crate::frame::mem::user_write(ptr, data)
        }
    }
}

fn slot_cr3(slot: usize) -> PhysFrame<Size4KiB> {
    SCHED.lock().tasks[slot].cr3
}

pub fn uread_fill_in(slot: usize, ptr: u64, len: usize) -> Option<alloc::vec::Vec<u8>> {
    match crate::frame::mem::user_read_in(slot_cr3(slot), ptr, len) {
        Some(v) => Some(v),
        None => {
            let base = ptr & !0xFFF;
            let pages = ((ptr & 0xFFF) + len as u64 + 4095) / 4096;
            for i in 0..pages {
                let a = base.wrapping_add(i * 4096);
                let _ = vma_resolve_in(slot, a, false);
            }
            crate::frame::mem::user_read_in(slot_cr3(slot), ptr, len)
        }
    }
}

pub fn uwrite_fill_in(slot: usize, ptr: u64, data: &[u8]) -> Option<usize> {
    match crate::frame::mem::user_write_in(slot_cr3(slot), ptr, data) {
        Some(v) => Some(v),
        None => {
            let base = ptr & !0xFFF;
            let pages = ((ptr & 0xFFF) + data.len() as u64 + 4095) / 4096;
            for i in 0..pages {
                let a = base.wrapping_add(i * 4096);
                let _ = vma_resolve_in(slot, a, true);
            }
            crate::frame::mem::user_write_in(slot_cr3(slot), ptr, data)
        }
    }
}

pub fn write_fd(fd: u64, ptr: u64, len: u64) -> u64 {
    let entry = {
        let s = SCHED.lock();
        let id = match s.current[cpu_id()] {
            Some(i) => i,
            None => return err(EBADF),
        };
        match s.tasks[id as usize].fds.get(fd as usize) {
            Some(e) => *e,
            None => return err(EBADF),
        }
    };
    match entry.kind {
        FdKind::Console if entry.rights & FD_WRITE != 0 => {
            match uread_fill(ptr, len as usize) {
                Some(data) => {
                    crate::dev::serial::write_bytes(&data);
                    data.len() as u64
                }
                None => err(EFAULT),
            }
        }
        FdKind::Pipe(h) if entry.rights & FD_WRITE != 0 => pipe_write(h, ptr, len),
        FdKind::File(node) if entry.rights & FD_WRITE != 0 => {
            let data = match uread_fill(ptr, len as usize) {
                Some(d) => d,
                None => return err(EFAULT),
            };
            let n = crate::fs::write_at(node, entry.offset, &data);
            if n == u64::MAX {
                return err(EIO);
            }
            let mut s = SCHED.lock();
            let id = match s.current[cpu_id()] {
                Some(i) => i,
                None => return n,
            };
            s.tasks[id as usize].fds[fd as usize].offset += n;
            n
        }
        FdKind::Closed => err(EBADF),
        _ => err(EACCES),
    }
}

pub fn fd_info(fd: u64) -> u64 {
    let s = SCHED.lock();
    let id = match s.current[cpu_id()] {
        Some(i) => i,
        None => return u64::MAX,
    };
    match s.tasks[id as usize].fds.get(fd as usize) {
        Some(e) => match e.kind {
            FdKind::Closed => 0,
            FdKind::Keyboard => 1 | ((e.rights as u64) << 8),
            FdKind::Console => 2 | ((e.rights as u64) << 8),
            FdKind::Pipe(h) => 3 | ((e.rights as u64) << 8) | (h << 16),
            FdKind::File(node) => 4 | ((e.rights as u64) << 8) | ((node as u64) << 16),
            FdKind::Socket(id) => 5 | ((e.rights as u64) << 8) | (id << 16),
        },
        None => err(EBADF),
    }
}

pub fn fd_dup(fd: u64) -> u64 {
    let mut s = SCHED.lock();
    let id = match s.current[cpu_id()] {
        Some(i) => i,
        None => return err(EBADF),
    };
    let e = match s.tasks[id as usize].fds.get(fd as usize) {
        Some(e) if e.kind != FdKind::Closed => *e,
        _ => return err(EBADF),
    };
    let new = s.tasks[id as usize].alloc_fd();
    if let FdKind::Pipe(h) = e.kind {
        if e.rights & FD_WRITE != 0 {
            PIPES.lock()[(h - 1) as usize].writers += 1;
        }
    }
    s.tasks[id as usize].fds[new as usize] = e;
    new
}

fn pop_reader(s: &mut Scheduler, h: u64) -> Option<usize> {
    loop {
        let tid = {
            let mut ps = PIPES.lock();
            let p = &mut ps[(h - 1) as usize];
            let tid = *p.rq.front()?;
            p.rq.pop_front();
            tid
        };
        let idx = s
            .tasks
            .iter()
            .position(|t| t.id == tid && t.state == State::BlockedPipeR(h));
        if idx.is_some() {
            return idx;
        }
    }
}

fn pop_writer(s: &mut Scheduler, h: u64) -> Option<usize> {
    loop {
        let tid = {
            let mut ps = PIPES.lock();
            let p = &mut ps[(h - 1) as usize];
            let tid = *p.wq.front()?;
            p.wq.pop_front();
            tid
        };
        let idx = s
            .tasks
            .iter()
            .position(|t| t.id == tid && t.state == State::BlockedPipeW(h));
        if idx.is_some() {
            return idx;
        }
    }
}

pub fn sys_mmap(addr: u64, len: u64, prot: u64, flags: u64, fd: u64, off: u64) -> u64 {
    if len == 0 || len > MMAP_MAX - MMAP_BASE {
        return err(EINVAL);
    }
    let pages = len.div_ceil(4096);
    let mut s = SCHED.lock();
    let cur = match s.current[cpu_id()] {
        Some(i) => i as usize,
        None => return err(EINVAL),
    };
    let mut shared_flag = false;
    let size = pages * 4096;
    let base = if addr == 0 {
        let from = s.tasks[cur].mmap_next;
        let b = match find_gap(&s.tasks[cur].vmas, from, size) {
            Some(b) => b,
            None => match find_gap(&s.tasks[cur].vmas, MMAP_BASE, size) {
                Some(b) => b,
                None => return err(ENOMEM),
            },
        };
        s.tasks[cur].mmap_next = b + size;
        b
    } else {
        if addr < MMAP_BASE || addr % 4096 != 0 {
            return err(EINVAL);
        }
        let end = match addr.checked_add(size) {
            Some(e) if e <= MMAP_MAX => e,
            _ => return err(EINVAL),
        };
        if s.tasks[cur]
            .vmas
            .iter()
            .any(|v| v.start < end && v.end > addr)
        {
            match find_gap(&s.tasks[cur].vmas, addr, size) {
                Some(b) => b,
                None => return err(ENOMEM),
            }
        } else {
            addr
        }
    };
    if flags & 1 != 0 {
        shared_flag = true;
    }
    let file_node = if fd != 0 {
        match s.tasks[cur].fds.get(fd as usize) {
            Some(FdEntry { kind: FdKind::File(n), .. }) => {
                if prot & 1 == 0 {
                    return err(EINVAL);
                }
                Some(*n)
            }
            _ => return err(EBADF),
        }
    } else {
        None
    };
    let p4 = s.tasks[cur].cr3;
    drop(s);
    if file_node.is_none() && !shared_flag {
        let mut s = SCHED.lock();
        if let Some(c) = s.current[cpu_id()] {
            vma_add(
                &mut s.tasks[c as usize].vmas,
                Vma {
                    start: base,
                    end: base + size,
                    prot,
                    shared: false,
                    node: 0,
                    off: 0,
                    fsz: 0,
                },
            );
        }
        return base;
    }
    let flags = crate::frame::mem::prot_page_flags(prot);
    for i in 0..pages {
        let page = Page::containing_address(VirtAddr::new(base + i * 4096));
        let frame = match alloc_frame() {
            Some(f) => f,
            None => {
                for j in 0..i {
                    let pg = Page::containing_address(VirtAddr::new(base + j * 4096));
                    if let Some(f) = crate::frame::mem::unmap_user_page(p4, pg) {
                        crate::frame::mem::release_frame(f);
                    }
                }
                return err(ENOMEM);
            }
        };
        crate::frame::mem::zero_frame(frame);
        crate::frame::mem::map_user_page_flags(p4, page, frame, flags);
    }
    if let Some(node) = file_node {
        let mut buf = alloc::vec![0u8; 4096];
        for i in 0..pages {
            let want = (pages * 4096 - i * 4096).min(4096) as usize;
            let n = crate::fs::read_at(node, off + i * 4096, &mut buf[..want]);
            if n == u64::MAX || n == 0 {
                continue;
            }
            let n = (n as usize).min(want);
            if uwrite_fill(base + i * 4096, &buf[..n]).is_none() {
                return err(EFAULT);
            }
        }
    }
    let mut s = SCHED.lock();
    if let Some(c) = s.current[cpu_id()] {
        vma_add(
            &mut s.tasks[c as usize].vmas,
            Vma {
                start: base,
                end: base + size,
                prot,
                shared: shared_flag,
                node: file_node.unwrap_or(0),
                off,
                fsz: file_node.map(crate::fs::node_size).unwrap_or(0),
            },
        );
    }
    base
}

fn collect_wbs(vmas: &[Vma], addr: u64, end: u64) -> alloc::vec::Vec<(usize, u64, u64, u64)> {
    vmas.iter()
        .filter(|v| v.node != 0 && v.shared && v.prot & 2 != 0 && v.start < end && v.end > addr)
        .map(|v| {
            let s0 = v.start.max(addr);
            let e0 = v.end.min(end);
            (v.node, s0, v.off + (s0 - v.start), e0 - s0)
        })
        .collect()
}

fn do_writeback(wbs: &[(usize, u64, u64, u64)]) {
    for &(node, va, foff, flen) in wbs {
        let total = crate::fs::node_size(node);
        let pgs = flen.div_ceil(4096);
        for i in 0..pgs {
            let fo = foff + i * 4096;
            if fo >= total {
                break;
            }
            let chunk = ((total - fo) as usize).min(4096);
            if let Some(data) = crate::frame::mem::user_read(va + i * 4096, chunk) {
                crate::fs::write_at(node, fo, &data);
            }
        }
    }
}

pub fn sys_msync(addr: u64, len: u64, _flags: u64) -> u64 {
    if addr % 4096 != 0 || len == 0 {
        return err(EINVAL);
    }
    let pages = len.div_ceil(4096);
    let end = match addr.checked_add(pages * 4096) {
        Some(e) => e,
        None => return err(EINVAL),
    };
    let mut s = SCHED.lock();
    let cur = match s.current[cpu_id()] {
        Some(i) => i as usize,
        None => return err(EINVAL),
    };
    let wbs = collect_wbs(&s.tasks[cur].vmas, addr, end);
    drop(s);
    if wbs.is_empty() {
        return err(ENOMEM);
    }
    do_writeback(&wbs);
    0
}

pub fn sys_munmap(addr: u64, len: u64) -> u64 {
    if addr % 4096 != 0 || len == 0 {
        return err(EINVAL);
    }
    let pages = len.div_ceil(4096);
    let end = match addr.checked_add(pages * 4096) {
        Some(e) => e,
        None => return err(EINVAL),
    };
    let mut s = SCHED.lock();
    let cur = match s.current[cpu_id()] {
        Some(i) => i as usize,
        None => return err(EINVAL),
    };
    let p4 = s.tasks[cur].cr3;
    let wbs = collect_wbs(&s.tasks[cur].vmas, addr, end);
    vma_cut(&mut s.tasks[cur].vmas, addr, end);
    drop(s);
    do_writeback(&wbs);
    for i in 0..pages {
        let page = Page::containing_address(VirtAddr::new(addr + i * 4096));
        if let Some(f) = crate::frame::mem::unmap_user_page(p4, page) {
            crate::frame::mem::release_frame(f);
        }
    }
    0
}

pub fn sys_mprotect(addr: u64, len: u64, prot: u64) -> u64 {
    if addr % 4096 != 0 || len == 0 || prot & !7 != 0 {
        return err(EINVAL);
    }
    let pages = len.div_ceil(4096);
    let end = match addr.checked_add(pages * 4096) {
        Some(e) => e,
        None => return err(EINVAL),
    };
    let mut s = SCHED.lock();
    let cur = match s.current[cpu_id()] {
        Some(i) => i as usize,
        None => return err(EINVAL),
    };
    let p4 = s.tasks[cur].cr3;
    vma_reprot(&mut s.tasks[cur].vmas, addr, end, prot);
    drop(s);
    for i in 0..pages {
        let page = Page::containing_address(VirtAddr::new(addr + i * 4096));
        crate::frame::mem::mprotect_user_page(p4, page, prot);
    }
    0
}

pub fn sys_brk(new: u64) -> u64 {
    let mut s = SCHED.lock();
    let id = match s.current[cpu_id()] {
        Some(i) => i,
        None => return err(EINVAL),
    };
    let old = s.tasks[id as usize].heap_top;
    if new == 0 {
        return old;
    }
    if new < USER_HEAP_BASE || new > USER_HEAP_MAX {
        return old;
    }
    let old_end = (old + 4095) & !4095;
    let new_end = (new + 4095) & !4095;
    if new_end > old_end {
        let n = (new_end - old_end) / 4096;
        for i in 0..n {
            let page = Page::containing_address(VirtAddr::new(old_end + i * 4096));
            let frame = match crate::frame::mem::alloc_frame() {
                Some(f) => f,
                None => return old,
            };
            crate::frame::mem::map_user_page(s.tasks[id as usize].cr3, page, frame);
            frame::mem::zero_frame(frame);
        }
    } else if new_end < old_end {
        let n = (old_end - new_end) / 4096;
        for i in 0..n {
            let page = Page::containing_address(VirtAddr::new(new_end + i * 4096));
            if let Some(frame) = crate::frame::mem::unmap_user_page(s.tasks[id as usize].cr3, page) {
                crate::frame::mem::release_frame(frame);
            }
        }
    }
    s.tasks[id as usize].heap_top = new;
    new
}

fn pipe_writer_gone_locked(s: &mut Scheduler, h: u64) {
    let eof_now = {
        let mut ps = PIPES.lock();
        let p = &mut ps[(h - 1) as usize];
        p.writers = p.writers.saturating_sub(1);
        if p.writers == 0 {
            p.eof = true;
        }
        p.eof && p.buf.is_empty()
    };
    if eof_now {
        while let Some(idx) = pop_reader(s, h) {
            let rsp = s.tasks[idx].saved_rsp;
            set_rax(rsp, 0);
            s.tasks[idx].state = State::Ready;
            s.ready.push_back(idx as u64);
        }
    }
}

pub fn fd_close(fd: u64) -> u64 {
    let (closed_node, closed_sock) = {
        let mut s = SCHED.lock();
        let id = match s.current[cpu_id()] {
            Some(i) => i,
            None => return err(EBADF),
        };
        let e = match s.tasks[id as usize].fds.get(fd as usize) {
            Some(e) => *e,
            None => return err(EBADF),
        };
        if e.kind == FdKind::Closed {
            return err(EBADF);
        }
        if let FdKind::Pipe(h) = e.kind {
            if e.rights & FD_WRITE != 0 {
                pipe_writer_gone_locked(&mut s, h);
            }
        }
        let node = match e.kind {
            FdKind::File(n) => Some(n),
            _ => None,
        };
        let sock = match e.kind {
            FdKind::Socket(id) => Some(id),
            _ => None,
        };
        s.tasks[id as usize].fds[fd as usize] = FdEntry::closed();
        (node, sock)
    };
    if let Some(node) = closed_node {
        if fd_count_on(node) == 0 {
            crate::fs::on_last_close(node);
        }
    }
    if let Some(sid) = closed_sock {
        crate::net::sock_close(sid);
    }
    0
}

pub fn fsync_fd(fd: u64) -> u64 {
    let entry = {
        let s = SCHED.lock();
        let id = match s.current[cpu_id()] {
            Some(i) => i,
            None => return err(EBADF),
        };
        match s.tasks[id as usize].fds.get(fd as usize) {
            Some(e) => *e,
            None => return err(EBADF),
        }
    };
    match entry.kind {
        FdKind::File(node) => match crate::fs::node_dev(node) {
            Some(dev) => {
                crate::fs::fs_flush_dev(dev);
                0
            }
            None => err(EINVAL),
        },
        FdKind::Closed => err(EBADF),
        _ => err(EINVAL),
    }
}

pub fn fd_count_on(node: usize) -> u32 {
    let s = SCHED.lock();
    s.tasks
        .iter()
        .map(|t| {
            t.fds
                .iter()
                .filter(|e| matches!(e.kind, FdKind::File(n) if n == node))
                .count() as u32
        })
        .sum()
}

pub fn fd_open(path: &[u8], flags: u64) -> u64 {
    if path.starts_with(b"/proc/") {
        let rest = &path[b"/proc/".len()..];
        if !rest.is_empty()
            && rest.iter().all(|b| b.is_ascii_digit())
            && rest[0] != b'0'
        {
            let mut pid = 0u64;
            for b in rest {
                pid = pid * 10 + (*b - b'0') as u64;
            }
            return open_proc_status(pid);
        }
    }
    let (node, rights) = match crate::fs::open(path, flags) {
        Some(v) => v,
        None => return err(ENOENT),
    };
    let fifo = crate::fs::node_kind(node) == crate::fs::KIND_FIFO;
    let fifo_h = if fifo { crate::fs::node_start(node).unwrap_or(0) as u64 } else { 0 };
    if fifo && fifo_h == 0 {
        return err(EBADF);
    }
    let mut s = SCHED.lock();
    let id = match s.current[cpu_id()] {
        Some(i) => i,
        None => return err(EBADF),
    };
    let fd = s.tasks[id as usize].alloc_fd();
    if fifo {
        let mode = flags & 3;
        let r = match mode {
            crate::fs::MODE_RDONLY => FD_READ,
            crate::fs::MODE_WRONLY => FD_WRITE,
            _ => FD_READ | FD_WRITE,
        };
        if flags & crate::fs::MODE_WRONLY != 0 || flags & 3 == 2 {
            fifo_open_reset(fifo_h);
        }
        if r & FD_WRITE != 0 {
            PIPES.lock()[(fifo_h - 1) as usize].writers += 1;
        }
        s.tasks[id as usize].fds[fd as usize] =
            FdEntry { kind: FdKind::Pipe(fifo_h), rights: r, offset: 0 };
    } else {
        s.tasks[id as usize].fds[fd as usize] =
            FdEntry { kind: FdKind::File(node), rights, offset: 0 };
    }
    fd
}

pub fn fd_count_on_data(dev: u8, start: u32) -> u32 {
    let s = SCHED.lock();
    s.tasks
        .iter()
        .map(|t| {
            t.fds
                .iter()
                .filter(|e| {
                    matches!(e.kind, FdKind::File(n) if crate::fs::node_start(n) == Some(start) && crate::fs::node_dev(n) == Some(dev))
                })
                .count() as u32
        })
        .sum()
}

pub fn pread_fd(fd: u64, ptr: u64, cap: u64, offset: u64) -> u64 {
    let entry = {
        let s = SCHED.lock();
        let id = match s.current[cpu_id()] {
            Some(i) => i,
            None => return err(EBADF),
        };
        match s.tasks[id as usize].fds.get(fd as usize) {
            Some(e) => *e,
            None => return err(EBADF),
        }
    };
    match entry.kind {
        FdKind::File(node) if entry.rights & FD_READ != 0 => {
            let mut tmp: Vec<u8> = Vec::new();
            if tmp.try_reserve_exact(cap as usize).is_err() {
                return err(ENOMEM);
            }
            tmp.resize(cap as usize, 0);
            let n = crate::fs::read_at(node, offset, &mut tmp);
            if n == u64::MAX {
                return err(EIO);
            }
            match uwrite_fill(ptr, &tmp[..n as usize]) {
                Some(k) => k as u64,
                None => err(EFAULT),
            }
        }
        FdKind::Closed => err(EBADF),
        _ => err(EACCES),
    }
}

pub fn pwrite_fd(fd: u64, ptr: u64, len: u64, offset: u64) -> u64 {
    let entry = {
        let s = SCHED.lock();
        let id = match s.current[cpu_id()] {
            Some(i) => i,
            None => return err(EBADF),
        };
        match s.tasks[id as usize].fds.get(fd as usize) {
            Some(e) => *e,
            None => return err(EBADF),
        }
    };
    match entry.kind {
        FdKind::File(node) if entry.rights & FD_WRITE != 0 => {
            let data = match uread_fill(ptr, len as usize) {
                Some(d) => d,
                None => return err(EFAULT),
            };
            crate::fs::write_at(node, offset, &data)
        }
        FdKind::Closed => err(EBADF),
        _ => err(EACCES),
    }
}

pub fn fd_seek(fd: u64, off: u64, whence: u64) -> u64 {
    let mut s = SCHED.lock();
    let id = match s.current[cpu_id()] {
        Some(i) => i,
        None => return err(EBADF),
    };
    let base = {
        let t = &mut s.tasks[id as usize];
        match t.fds.get(fd as usize) {
            Some(e) => match e.kind {
                FdKind::File(node) => match whence {
                    0 => off,
                    1 => e.offset.wrapping_add(off),
                    2 => crate::fs::node_size(node).wrapping_add(off),
                    _ => return err(EINVAL),
                },
                _ => return err(ESPIPE),
            },
            None => return err(EBADF),
        }
    };
    s.tasks[id as usize].fds[fd as usize].offset = base;
    base
}

pub fn pipe_pair() -> Option<(u64, u64)> {
    let h = pipe_create();
    if h == 0 {
        return None;
    }
    let mut s = SCHED.lock();
    let id = s.current[cpu_id()]?;
    let rd = s.tasks[id as usize].alloc_fd();
    s.tasks[id as usize].fds[rd as usize] =
        FdEntry { kind: FdKind::Pipe(h), rights: FD_READ, offset: 0 };
    let wr = s.tasks[id as usize].alloc_fd();
    s.tasks[id as usize].fds[wr as usize] =
        FdEntry { kind: FdKind::Pipe(h), rights: FD_WRITE, offset: 0 };
    PIPES.lock()[(h - 1) as usize].writers += 1;
    Some((rd, wr))
}

pub fn mutex_create() -> u64 {
    let mut ms = MUTEXES.lock();
    ms.push(Kmutex { owner: 0, count: 0 });
    ms.len() as u64
}

fn mutex_valid(h: u64) -> bool {
    h > 0 && (h as usize) <= MUTEXES.lock().len()
}

pub fn mutex_lock(h: u64) -> u64 {
    if !mutex_valid(h) {
        return err(EINVAL);
    }
    let pid = current_id();
    if pid == u64::MAX {
        return u64::MAX;
    }
    {
        let mut ms = MUTEXES.lock();
        let m = &mut ms[h as usize - 1];
        if m.owner == pid {
            m.count = m.count.saturating_add(1);
            return 0;
        }
        if m.owner == 0 {
            m.owner = pid;
            m.count = 1;
            return 0;
        }
    }
    let mut s = SCHED.lock();
    let id = s.current[cpu_id()].expect("mutex_lock outside task");
    let race = {
        let mut ms = MUTEXES.lock();
        let m = &mut ms[h as usize - 1];
        if m.owner == 0 {
            m.owner = pid;
            m.count = 1;
            true
        } else {
            s.tasks[id as usize].state = State::BlockedMutex(h);
            false
        }
    };
    drop(s);
    if race {
        return 0;
    }
    loop {
        schedule_switch();
    }
}

pub fn mutex_trylock(h: u64) -> u64 {
    if !mutex_valid(h) {
        return err(EINVAL);
    }
    let pid = current_id();
    let mut ms = MUTEXES.lock();
    let m = &mut ms[h as usize - 1];
    if m.owner == pid {
        m.count = m.count.saturating_add(1);
        return 0;
    }
    if m.owner == 0 {
        m.owner = pid;
        m.count = 1;
        return 0;
    }
    err(EAGAIN)
}

pub fn mutex_unlock(h: u64) -> u64 {
    if !mutex_valid(h) {
        return err(EINVAL);
    }
    let pid = current_id();
    let mut s = SCHED.lock();
    let mut ms = MUTEXES.lock();
    let m = &mut ms[h as usize - 1];
    if m.owner != pid {
        return err(EPERM);
    }
    if m.count > 1 {
        m.count -= 1;
        return 0;
    }
    m.owner = 0;
    m.count = 0;
    if let Some(idx) = (0..s.tasks.len()).find(|&i| s.tasks[i].state == State::BlockedMutex(h)) {
        m.owner = s.tasks[idx].id;
        m.count = 1;
        let rsp = s.tasks[idx].saved_rsp;
        set_rax(rsp, 0);
        s.tasks[idx].state = State::Ready;
        s.ready.push_back(idx as u64);
    }
    0
}

pub fn task_list() -> Vec<(u64, &'static str)> {
    let s = SCHED.lock();
    s.tasks
        .iter()
        .filter(|t| !matches!(t.state, State::Done(_)))
        .map(|t| (t.id, state_name(&t.state)))
        .collect()
}

pub fn taskstat() -> u64 {
    let s = SCHED.lock();
    let live = s
        .tasks
        .iter()
        .filter(|t| !matches!(t.state, State::Done(_)))
        .count() as u64;
    (live << 32) | (s.next_id & 0xFFFF_FFFF)
}

pub fn sem_create(init: u64) -> u64 {    let v = if init > i64::MAX as u64 {
        i64::MAX as u64
    } else {
        init
    };
    let mut sems = SEMS.lock();
    sems.push(Sem { count: v as i64 });
    sems.len() as u64
}

fn sem_valid(h: u64) -> bool {
    h > 0 && (h as usize) <= SEMS.lock().len()
}

pub fn sem_wait(h: u64) -> u64 {
    if !sem_valid(h) {
        return err(EINVAL);
    }
    {
        let mut sems = SEMS.lock();
        if sems[h as usize - 1].count > 0 {
            sems[h as usize - 1].count -= 1;
            drop(sems);
            return 0;
        }
    }
    let mut s = SCHED.lock();
    let id = s.current[cpu_id()].expect("sem_wait outside task");
    let race = {
        let mut sems = SEMS.lock();
        if sems[h as usize - 1].count > 0 {
            sems[h as usize - 1].count -= 1;
            true
        } else {
            s.tasks[id as usize].state = State::BlockedSem(h);
            false
        }
    };
    drop(s);
    if race {
        return 0;
    }
    loop {
        schedule_switch();
    }
}

pub fn sem_post(h: u64) -> u64 {
    if !sem_valid(h) {
        return err(EINVAL);
    }
    let mut s = SCHED.lock();
    if let Some(idx) = (0..s.tasks.len()).find(|&i| s.tasks[i].state == State::BlockedSem(h)) {
        let rsp = s.tasks[idx].saved_rsp;
        set_rax(rsp, 0);
        s.tasks[idx].state = State::Ready;
        s.ready.push_back(idx as u64);
        drop(s);
        return 0;
    }
    drop(s);
    let mut sems = SEMS.lock();
    sems[h as usize - 1].count += 1;
    0
}

static CVS: Mutex<Vec<()>> = Mutex::new(Vec::new());

pub fn cv_create() -> u64 {
    let mut cvs = CVS.lock();
    cvs.push(());
    cvs.len() as u64
}

fn cv_valid(h: u64) -> bool {
    h > 0 && (h as usize) <= CVS.lock().len()
}

pub fn cv_wait(hcv: u64, hsem: u64) -> u64 {
    if !cv_valid(hcv) || !sem_valid(hsem) {
        return err(EINVAL);
    }
    let mut s = SCHED.lock();
    let id = s.current[cpu_id()].expect("cv_wait outside task");
    match (0..s.tasks.len()).find(|&i| s.tasks[i].state == State::BlockedSem(hsem)) {
        Some(idx) => {
            set_rax(s.tasks[idx].saved_rsp, 0);
            s.tasks[idx].state = State::Ready;
            s.ready.push_back(idx as u64);
        }
        None => {
            let mut sems = SEMS.lock();
            sems[hsem as usize - 1].count += 1;
        }
    }
    s.tasks[id as usize].state = State::BlockedCv(hcv);
    drop(s);
    loop {
        schedule_switch();
    }
}

pub fn cv_signal(hcv: u64) -> u64 {
    if !cv_valid(hcv) {
        return err(EINVAL);
    }
    let mut s = SCHED.lock();
    if let Some(idx) = (0..s.tasks.len()).find(|&i| s.tasks[i].state == State::BlockedCv(hcv)) {
        let rsp = s.tasks[idx].saved_rsp;
        set_rax(rsp, 0);
        s.tasks[idx].state = State::Ready;
        s.ready.push_back(idx as u64);
    }
    0
}

// number of tasks currently blocked on the condition variable; lets userland
// build deterministic handshakes ("everyone is asleep now") without sleeps.
pub fn cv_waiters(hcv: u64) -> u64 {
    if !cv_valid(hcv) {
        return err(EINVAL);
    }
    let s = SCHED.lock();
    let n = s
        .tasks
        .iter()
        .filter(|t| t.state == State::BlockedCv(hcv))
        .count() as u64;
    n
}

pub fn cv_broadcast(hcv: u64) -> u64 {
    if !cv_valid(hcv) {
        return err(EINVAL);
    }
    let mut s = SCHED.lock();
    let mut woken = 0u64;
    for i in 0..s.tasks.len() {
        if s.tasks[i].state == State::BlockedCv(hcv) {
            let rsp = s.tasks[i].saved_rsp;
            set_rax(rsp, 0);
            s.tasks[i].state = State::Ready;
            s.ready.push_back(i as u64);
            woken += 1;
        }
    }
    woken
}

pub fn pipe_read(h: u64, ptr: u64, cap: u64) -> u64 {
    if h == 0 || (h as usize) > PIPES.lock().len() {
        return u64::MAX;
    }
    loop {
        let empty_eof = {
            let mut ps = PIPES.lock();
            let p = &mut ps[(h - 1) as usize];
            if p.buf.is_empty() {
                p.eof
            } else {
                let n = p.buf.len().min(cap as usize);
                let data: Vec<u8> = p.buf.drain(..n).collect();
                drop(ps);
                let res = uwrite_fill(ptr, &data)
                    .map(|k| k as u64)
                    .unwrap_or(u64::MAX);
                if res != u64::MAX {
                    complete_writer(h);
                }
                return res;
            }
        };
        if empty_eof {
            return 0;
        }
        let mut s = SCHED.lock();
        let id = s.current[cpu_id()].expect("read outside task");
        let race = {
            let mut ps = PIPES.lock();
            let p = &mut ps[(h - 1) as usize];
            if !p.buf.is_empty() || p.eof {
                true
            } else {
                let t = &mut s.tasks[id as usize];
                t.io_ptr = ptr;
                t.io_cap = cap;
                t.io_done = 0;
                t.state = State::BlockedPipeR(h);
                p.rq.push_back(t.id);
                false
            }
        };
        drop(s);
        if race {
            continue;
        }
        loop {
            schedule_switch();
        }
    }
}

pub fn pipe_write(h: u64, ptr: u64, len: u64) -> u64 {
    if h == 0 || (h as usize) > PIPES.lock().len() {
        return u64::MAX;
    }
    let wrote = {
        let mut ps = PIPES.lock();
        let p = &mut ps[(h - 1) as usize];
        let free = (PIPE_CAP - p.buf.len()) as u64;
        let n = free.min(len);
        if n == 0 {
            0
        } else {
            match uread_fill(ptr, n as usize) {
                Some(data) => {
                    let l = data.len() as u64;
                    p.buf.extend(data);
                    l
                }
                None => u64::MAX,
            }
        }
    };
    if wrote == u64::MAX {
        return u64::MAX;
    }
    deliver_reader(h);
    let mut wrote = wrote;
    while wrote < len {
        let mut s = SCHED.lock();
        let id = s.current[cpu_id()].expect("write outside task");
        let race = {
            let mut ps = PIPES.lock();
            let p = &mut ps[(h - 1) as usize];
            let free = (PIPE_CAP - p.buf.len()) as u64;
            if free > 0 {
                true
            } else {
                let t = &mut s.tasks[id as usize];
                t.io_ptr = ptr + wrote;
                t.io_cap = len - wrote;
                t.io_done = wrote;
                t.state = State::BlockedPipeW(h);
                p.wq.push_back(t.id);
                false
            }
        };
        drop(s);
        if race {
            let more = {
                let mut ps = PIPES.lock();
                let p = &mut ps[(h - 1) as usize];
                let free = (PIPE_CAP - p.buf.len()) as u64;
                let n = free.min(len - wrote);
                if n == 0 {
                    0
                } else {
                    match uread_fill(ptr + wrote, n as usize) {
                        Some(data) => {
                            let l = data.len() as u64;
                            p.buf.extend(data);
                            l
                        }
                        None => u64::MAX,
                    }
                }
            };
            if more == u64::MAX {
                return u64::MAX;
            }
            deliver_reader(h);
            wrote += more;
            continue;
        }
        loop {
            schedule_switch();
        }
    }
    wrote
}

fn complete_writer(h: u64) {
    loop {
        let job = {
            let mut s = SCHED.lock();
            let space = (PIPE_CAP - PIPES.lock()[(h - 1) as usize].buf.len()) as u64;
            if space == 0 {
                return;
            }
            let idx = match pop_writer(&mut s, h) {
                Some(i) => i,
                None => return,
            };
            let (ptr, cap, done) = {
                let t = &s.tasks[idx];
                (t.io_ptr, t.io_cap, t.io_done)
            };
            (idx, ptr, cap, done)
        };
        let (idx, ptr, cap, done) = job;
        let wrote = {
            let mut ps = PIPES.lock();
            let p = &mut ps[(h - 1) as usize];
            let free = (PIPE_CAP - p.buf.len()) as u64;
            let m = free.min(cap);
            if m == 0 {
                0
            } else {
                match uread_fill_in(idx, ptr, m as usize) {
                    Some(data) => {
                        let l = data.len() as u64;
                        p.buf.extend(data);
                        l
                    }
                    None => u64::MAX,
                }
            }
        };
        let mut s = SCHED.lock();
        let rsp = s.tasks[idx].saved_rsp;
        if wrote == u64::MAX {
            set_rax(rsp, u64::MAX);
            s.tasks[idx].state = State::Ready;
            s.ready.push_back(idx as u64);
        } else if wrote == 0 {
            PIPES.lock()[(h - 1) as usize].wq.push_front(s.tasks[idx].id);
            return;
        } else {
            let total = done + wrote;
            if wrote >= cap {
                set_rax(rsp, total);
                s.tasks[idx].state = State::Ready;
                s.ready.push_back(idx as u64);
            } else {
                {
                    let t = &mut s.tasks[idx];
                    t.io_ptr += wrote;
                    t.io_cap -= wrote;
                    t.io_done = total;
                }
                PIPES.lock()[(h - 1) as usize].wq.push_front(s.tasks[idx].id);
                return;
            }
        }
    }
}

fn deliver_reader(h: u64) {
    loop {
        let job = {
            let mut s = SCHED.lock();
            let has = PIPES.lock()[(h - 1) as usize].buf.len();
            if has == 0 {
                return;
            }
            let idx = match pop_reader(&mut s, h) {
                Some(i) => i,
                None => return,
            };
            let (ptr, cap) = {
                let t = &s.tasks[idx];
                (t.io_ptr, t.io_cap)
            };
            let data = {
                let mut ps = PIPES.lock();
                let p = &mut ps[(h - 1) as usize];
                let n = p.buf.len().min(cap as usize);
                p.buf.drain(..n).collect::<Vec<u8>>()
            };
            (idx, ptr, data)
        };
        let (idx, ptr, data) = job;
        let res = uwrite_fill_in(idx, ptr, &data).map(|n| n as u64).unwrap_or(u64::MAX);
        let mut s = SCHED.lock();
        let rsp = s.tasks[idx].saved_rsp;
        set_rax(rsp, res);
        s.tasks[idx].state = State::Ready;
        s.ready.push_back(idx as u64);
    }
}

pub fn yield_now() {
    let s = SCHED.lock();
    let id = s.current[cpu_id()].expect("yield outside task");
    let rsp = s.tasks[id as usize].saved_rsp;
    set_rax(rsp, 0);
    drop(s);
    schedule_switch();
}

// helpers for net.rs socket parking: a parked syscall resumes at its
// syscall-entry frame, so the waker delivers the result through set_rax
// the same way pipe readers and writers are completed

pub fn net_cur_slot() -> Option<usize> {
    let s = SCHED.lock();
    s.current[cpu_id()].map(|v| v as usize)
}

pub fn net_block(slot: usize, sock: u64, ptr: u64, cap: u64, done: u64) -> bool {
    let mut s = SCHED.lock();
    if s.current[cpu_id()] != Some(slot as u64) {
        return false;
    }
    match s.tasks.get_mut(slot) {
        Some(t) => {
            t.io_ptr = ptr;
            t.io_cap = cap;
            t.io_done = done;
            t.state = State::BlockedNet(sock);
            true
        }
        None => false,
    }
}

pub fn net_unblock(slot: usize) {
    let mut s = SCHED.lock();
    if let Some(t) = s.tasks.get_mut(slot) {
        if matches!(t.state, State::BlockedNet(_)) {
            t.state = State::Ready;
        }
    }
}

pub fn net_wake(slot: usize, tid: u64, result: u64) -> bool {
    let mut s = SCHED.lock();
    let hit = match s.tasks.get(slot) {
        Some(t) if t.id == tid && matches!(t.state, State::BlockedNet(_)) => {
            let rsp = t.saved_rsp;
            set_rax(rsp, result);
            true
        }
        _ => false,
    };
    if hit {
        s.tasks[slot].state = State::Ready;
        s.ready.push_back(slot as u64);
    }
    hit
}

pub fn net_io(slot: usize, tid: u64) -> Option<(u64, u64, u64)> {
    let s = SCHED.lock();
    match s.tasks.get(slot) {
        Some(t) if t.id == tid => Some((t.io_ptr, t.io_cap, t.io_done)),
        _ => None,
    }
}

pub fn net_io_set(slot: usize, tid: u64, ptr: u64, cap: u64, done: u64) {
    let mut s = SCHED.lock();
    if let Some(t) = s.tasks.get_mut(slot) {
        if t.id == tid {
            t.io_ptr = ptr;
            t.io_cap = cap;
            t.io_done = done;
        }
    }
}

fn stop_current() -> ! {
    let mut s = SCHED.lock();
    let cur = s.current[cpu_id()].expect("no current task");
    s.tasks[cur as usize].state = State::Stopped;
    drop(s);
    loop {
        schedule_switch();
    }
}

// execve pre-validation: same header checks as elf::load, so a bad image
// returns ENOEXEC instead of panicking inside create_task
fn elf_probe(blob: &[u8]) -> bool {
    if blob.len() < 64 || &blob[0..4] != b"\x7fELF" {
        return false;
    }
    if blob[4] != 2 || blob[5] != 1 {
        return false;
    }
    let u16le = |b: &[u8], o: usize| -> u16 {
        u16::from_le_bytes(b[o..o + 2].try_into().unwrap_or([0; 2]))
    };
    let et = u16le(blob, 16);
    if et != 2 && et != 3 {
        return false;
    }
    if u16le(blob, 18) != 62 {
        return false;
    }
    let phoff = u64::from_le_bytes(blob[32..40].try_into().unwrap_or([0; 8])) as usize;
    let phentsize = u16le(blob, 54) as usize;
    let phnum = u16le(blob, 56) as usize;
    match phoff.checked_add(phnum.checked_mul(phentsize).unwrap_or(usize::MAX)) {
        Some(end) => end <= blob.len(),
        None => false,
    }
}

// char*[] reader for execve argv/envp: null-terminated pointer array,
// each element a null-terminated string in user memory
fn read_exec_vec(ptr: u64) -> Option<alloc::vec::Vec<alloc::vec::Vec<u8>>> {
    if ptr == 0 {
        return Some(alloc::vec::Vec::new());
    }
    let mut out = alloc::vec::Vec::new();
    for i in 0..64u64 {
        let raw = crate::frame::mem::user_read(ptr.wrapping_add(i * 8), 8)?;
        let p = u64::from_le_bytes(raw[..8].try_into().ok()?);
        if p == 0 {
            return Some(out);
        }
        let mut s = alloc::vec::Vec::new();
        for _ in 0..256 {
            let b = crate::frame::mem::user_read(p.wrapping_add(s.len() as u64), 1)?;
            if b[0] == 0 {
                break;
            }
            s.push(b[0]);
        }
        out.push(s);
    }
    None
}

// sys_execve: replace the current task's image. the new Task is built from
// the blob at path and placed like a spawn (its own slot), keeping pid,
// pgid/sid/ppid and the fd table; the calling slot becomes a reaped husk
// (Done, id 0) whose space is destroyed right away. this loop never returns:
// schedule_switch moves the cpu off the dead image exactly like exit
pub fn sys_execve(path_ptr: u64, argv_ptr: u64, envp_ptr: u64) -> u64 {
    if path_ptr == 0 {
        return err(EINVAL);
    }
    let raw_path = match crate::frame::mem::user_read(path_ptr, 4096) {
        Some(v) => v,
        None => return err(EFAULT),
    };
    let plen = raw_path.iter().position(|&b| b == 0).unwrap_or(raw_path.len());
    let mut path: &[u8] = &raw_path[..plen];
    while path.first() == Some(&b'/') {
        path = &path[1..];
    }
    if path.is_empty() {
        return err(ENOENT);
    }
    let argv = match read_exec_vec(argv_ptr) {
        Some(v) => v,
        None => return err(EFAULT),
    };
    let env = match read_exec_vec(envp_ptr) {
        Some(v) => v,
        None => return err(EFAULT),
    };
    let (node, blob) = match crate::fs::load_node(path) {
        Some(v) => v,
        None => return err(ENOENT),
    };
    if !elf_probe(&blob) {
        return err(ENOEXEC);
    }
    let argv_full = if argv.is_empty() {
        alloc::vec![path.to_vec()]
    } else {
        argv
    };
    let mut t = create_task(&blob, node, &argv_full, &env);
    let dead_cr3;
    {
        let mut s = SCHED.lock();
        let cur = match s.current[cpu_id()] {
            Some(i) => i as usize,
            None => return err(EINVAL),
        };
        {
            let old = &mut s.tasks[cur];
            t.id = old.id;
            t.pgid = old.pgid;
            t.sid = old.sid;
            t.ppid = old.ppid;
            t.fds = core::mem::take(&mut old.fds);
            // the calling slot turns into a husk no one waits on: an
            // unreachable id keeps wait()/kill()/proc lookups pointed at the
            // new task's slot (pid 0 is taken by init, so it cannot be used)
            old.id = u64::MAX;
            old.state = State::Done(0);
            old.reaped = true;
            dead_cr3 = old.cr3;
        }
        let slot = place_task(t, &mut s);
        s.ready.push_back(slot as u64);
        if s.current.iter().any(|c| *c == Some(cur as u64)) {
            s.pending_free.push(cur);
        } else {
            s.free_slots.push(cur);
        }
    }
    x86_64::instructions::interrupts::disable();
    crate::frame::mem::destroy_space(dead_cr3);
    x86_64::instructions::interrupts::enable();
    loop {
        schedule_switch();
    }
}

pub fn exit_current(code: u64) -> ! {
    let (file_nodes, sock_ids, dead_cr3, chld) = {
    let mut s = SCHED.lock();
    let cur = s.current[cpu_id()].expect("no current task");
    let pid = s.tasks[cur as usize].id;
    let chld_parent = s.tasks[cur as usize].ppid;
        let chld = pid != chld_parent
            && s
                .tasks
                .iter()
                .any(|t| t.id == chld_parent && t.handlers[SIGCHLD as usize] != 0);
        let file_nodes: Vec<usize> = s.tasks[cur as usize]
            .fds
            .iter()
            .filter_map(|e| match e.kind {
                FdKind::File(n) => Some(n),
                _ => None,
            })
            .collect();
        let sock_ids: Vec<u64> = s.tasks[cur as usize]
            .fds
            .iter()
            .filter_map(|e| match e.kind {
                FdKind::Socket(id) => Some(id),
                _ => None,
            })
            .collect();
        for fd in 0..s.tasks[cur as usize].fds.len() {
            if matches!(
                s.tasks[cur as usize].fds[fd].kind,
                FdKind::File(_) | FdKind::Socket(_)
            ) {
                s.tasks[cur as usize].fds[fd] = FdEntry::closed();
            }
        }
        s.tasks[cur as usize].state = State::Done(code);
        let write_ends: Vec<u64> = s.tasks[cur as usize]
            .fds
            .iter()
            .filter(|e| matches!(e.kind, FdKind::Pipe(_)) && e.rights & FD_WRITE != 0)
            .filter_map(|e| match e.kind {
                FdKind::Pipe(h) => Some(h),
                _ => None,
            })
            .collect();
        for h in write_ends {
            pipe_writer_gone_locked(&mut s, h);
        }
        let mut woken = 0u64;
        for i in 0..s.tasks.len() {
            let blocked = matches!(s.tasks[i].state, State::BlockedOn(x) if x == pid);
            if blocked {
                let t = &mut s.tasks[i];
                set_rax(t.saved_rsp, code);
                t.state = State::Ready;
                s.ready.push_back(i as u64);
                woken += 1;
            }
        }
        if woken > 0 && !s.tasks[cur as usize].reaped {
            s.tasks[cur as usize].reaped = true;
            if cur == 0 {
                crate::log!("reap s0 exit pid={}", s.tasks[cur as usize].id);
            }
            if s.current.iter().any(|c| *c == Some(cur as u64)) {
                s.pending_free.push(cur as usize);
            } else {
                s.free_slots.push(cur as usize);
            }
        }
        (file_nodes, sock_ids, s.tasks[cur as usize].cr3, (chld, chld_parent))
    };
    if chld.1 != 0 && chld.0 {
        sig_send(chld.1, SIGCHLD);
    }
    for node in file_nodes {
        if fd_count_on(node) == 0 {
            crate::fs::on_last_close(node);
        }
    }
    for sid in sock_ids {
        crate::net::sock_close(sid);
    }
    x86_64::instructions::interrupts::disable();
    crate::frame::mem::destroy_space(dead_cr3);
    x86_64::instructions::interrupts::enable();
    loop {
        schedule_switch();
    }
}

pub const SIGINT: u64 = 2;

pub fn sig_set_handler(sig: u64, handler: u64, tramp: u64, flags: u64) -> u64 {
    if sig == 0 || (sig as usize) >= NSIG || sig == SIGKILL || sig == SIGSTOP {
        return err(EINVAL);
    }
    if handler != 0 && tramp == 0 {
        return err(EINVAL);
    }
    let mut s = SCHED.lock();
    let id = match s.current[cpu_id()] {
        Some(i) => i,
        None => return err(ESRCH),
    };
    let old = s.tasks[id as usize].handlers[sig as usize];
    s.tasks[id as usize].handlers[sig as usize] = handler;
    s.tasks[id as usize].sigflags[sig as usize] = flags & SA_RESTART;
    if handler != 0 {
        s.tasks[id as usize].sigtramp = tramp;
    }
    old
}

pub fn sig_procmask(how: u64, set: u64, oldset: u64) -> u64 {
    let mut s = SCHED.lock();
    let id = match s.current[cpu_id()] {
        Some(i) => i,
        None => return err(ESRCH),
    };
    let t = &mut s.tasks[id as usize];
    if oldset != 0
        && crate::frame::mem::user_write(oldset, &t.sigmask.to_le_bytes()).is_none()
    {
        return err(EFAULT);
    }
    if set != 0 {
        let m = match crate::frame::mem::user_read(set, 8) {
            Some(d) => {
                let mut v = [0u8; 8];
                v.copy_from_slice(&d[..8]);
                u64::from_le_bytes(v)
            }
            None => return err(EFAULT),
        };
        let m = m & !(1u64 << SIGKILL) & !(1u64 << SIGSTOP);
        match how {
            0 => t.sigmask |= m,
            1 => t.sigmask &= !m,
            2 => t.sigmask = m,
            _ => return err(EINVAL),
        }
    }
    0
}

pub fn sig_altstack(ss: u64, old: u64) -> u64 {
    let mut s = SCHED.lock();
    let id = match s.current[cpu_id()] {
        Some(i) => i,
        None => return err(ESRCH),
    };
    let t = &mut s.tasks[id as usize];
    if old != 0 {
        let mut buf = [0u8; 24];
        buf[0..8].copy_from_slice(&t.alt_sp.to_le_bytes());
        let fl: u32 = if t.alt_on {
            1
        } else if t.alt_sp == 0 {
            2
        } else {
            0
        };
        buf[8..12].copy_from_slice(&fl.to_le_bytes());
        buf[16..24].copy_from_slice(&t.alt_size.to_le_bytes());
        if crate::frame::mem::user_write(old, &buf).is_none() {
            return err(EFAULT);
        }
    }
    if ss != 0 {
        if t.alt_on {
            return err(EPERM);
        }
        let data = match crate::frame::mem::user_read(ss, 24) {
            Some(d) => d,
            None => return err(EFAULT),
        };
        let mut sp8 = [0u8; 8];
        sp8.copy_from_slice(&data[0..8]);
        let sp = u64::from_le_bytes(sp8);
        let fl = u32::from_le_bytes(data[8..12].try_into().unwrap_or([0; 4]));
        let mut sz8 = [0u8; 8];
        sz8.copy_from_slice(&data[16..24]);
        let sz = u64::from_le_bytes(sz8);
        if fl & 2 != 0 {
            t.alt_sp = 0;
            t.alt_size = 0;
            t.alt_on = false;
        } else {
            if sp == 0 || sz < 4096 {
                return err(ENOMEM);
            }
            t.alt_sp = sp;
            t.alt_size = sz;
        }
    }
    0
}

pub const SIGKILL: u64 = 9;
pub const SIGCONT: u64 = 18;
pub const SIGSTOP: u64 = 19;
pub const SIGTSTP: u64 = 20;
pub const SIGCHLD: u64 = 17;
const NSIG: usize = 64;

fn sig_task_locked(s: &mut Scheduler, slot: usize, sig: u64) {
    if sig >= 32 {
        s.tasks[slot].rtq.push_back((sig, 0));
    }
    s.tasks[slot].pendingq.push_back(sig);
    s.tasks[slot].pending |= 1u64 << sig;
    if matches!(s.tasks[slot].state, State::Stopped) {
        if sig == SIGCONT {
            s.tasks[slot].state = State::Ready;
            s.ready.push_back(slot as u64);
        } else if sig != SIGSTOP && sig != SIGTSTP {
            s.tasks[slot].state = State::Ready;
            s.ready.push_back(slot as u64);
        }
    } else {
        wake_sig_locked(s, slot, sig);
    }
}

pub fn sig_send(pid: u64, sig: u64) -> u64 {
    if sig == 0 || (sig as usize) >= NSIG {
        return err(EINVAL);
    }
    let mut s = SCHED.lock();
    let targets: Vec<usize> = if pid == u64::MAX {
        s.tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| !matches!(t.state, State::Done(_)))
            .map(|(i, _)| i)
            .collect()
    } else if (pid as i64) < 0 {
        let want = (-(pid as i64)) as u64;
        s.tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| !matches!(t.state, State::Done(_)) && t.pgid == want)
            .map(|(i, _)| i)
            .collect()
    } else if pid == 0 {
        let pg = match s.current[cpu_id()] {
            Some(c) => s.tasks[c as usize].pgid,
            None => u64::MAX,
        };
        s.tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| !matches!(t.state, State::Done(_)) && t.pgid == pg)
            .map(|(i, _)| i)
            .collect()
    } else {
        match s.tasks.iter().position(|t| t.id == pid) {
            Some(i) if !matches!(s.tasks[i].state, State::Done(_)) => alloc::vec![i],
            _ => return err(ESRCH),
        }
    };
    if targets.is_empty() {
        return err(ESRCH);
    }
    for slot in targets {
        sig_task_locked(&mut s, slot, sig);
    }
    0
}

pub fn sig_queue(pid: u64, sig: u64, value: u64) -> u64 {
    if sig < 32 || (sig as usize) >= NSIG {
        return err(EINVAL);
    }
    let mut s = SCHED.lock();
    let slot = match s.tasks.iter().position(|t| t.id == pid) {
        Some(i) => i,
        None => return err(ESRCH),
    };
    if matches!(s.tasks[slot].state, State::Done(_)) {
        return err(ESRCH);
    }
    s.tasks[slot].rtq.push_back((sig, value));
    s.tasks[slot].pendingq.push_back(sig);
    s.tasks[slot].pending |= 1u64 << sig;
    if matches!(s.tasks[slot].state, State::Stopped) && sig != SIGSTOP && sig != SIGTSTP {
        s.tasks[slot].state = State::Ready;
        s.ready.push_back(slot as u64);
    } else {
        wake_sig_locked(&mut s, slot, sig);
    }
    0
}

fn deliver_ctx(rsp: u64, sig: u64, handler: u64, tramp: u64, value: u64, abase: u64) -> bool {
    let snap = frame::ctx_snapshot(rsp);
    let base = if abase != 0 {
        abase
    } else {
        ((snap[18].wrapping_sub(184)) & !15u64) + 8
    };
    let mut blob = [0u8; 176];
    blob[0..8].copy_from_slice(&tramp.to_le_bytes());
    blob[8..16].copy_from_slice(&(base + 16).to_le_bytes());
    for (i, v) in snap.iter().enumerate() {
        blob[16 + i * 8..24 + i * 8].copy_from_slice(&v.to_le_bytes());
    }
    if crate::frame::mem::user_write(base, &blob).is_none() {
        exit_current(139);
    }
    frame::ctx_set(rsp, frame::CTX_RDI, sig);
    frame::ctx_set(rsp, frame::CTX_RSI, value);
    frame::ctx_set(rsp, frame::CTX_RIP, handler);
    frame::ctx_set(rsp, frame::CTX_RSP, base);
    true
}

fn raise_ctx(rsp: u64, sig: u64, handler: u64, value: u64) -> bool {
    let (tramp, abase) = {
        let mut s = SCHED.lock();
        let id = match s.current[cpu_id()] {
            Some(i) => i,
            None => return false,
        };
        let t = &mut s.tasks[id as usize];
        let tramp = t.sigtramp;
        let abase = if t.alt_sp != 0 && t.alt_size != 0 && !t.alt_on {
            t.alt_on = true;
            ((t.alt_sp + t.alt_size).wrapping_sub(184) & !15u64) + 8
        } else {
            0
        };
        t.sigold = t.sigmask;
        t.sigmask |= 1u64 << sig;
        t.insig = true;
        (tramp, abase)
    };
    deliver_ctx(rsp, sig, handler, tramp, value, abase)
}

pub fn signal_tail(rsp: u64, ret: u64) -> u64 {
    let (sig, value, handler) = {
        let mut s = SCHED.lock();
        let id = match s.current[cpu_id()] {
            Some(i) => i,
            None => return ret,
        };
        let t = &mut s.tasks[id as usize];
        if t.pending == 0 {
            return ret;
        }
        let mut picked = u64::MAX;
        let mut pick_i = 0usize;
        for i in 0..t.pendingq.len() {
            let sg = t.pendingq[i];
            if t.sigmask & (1u64 << sg) != 0 {
                continue;
            }
            picked = sg;
            pick_i = i;
            break;
        }
        let from_queue = picked != u64::MAX;
        if !from_queue {
            let bits = t.pending & !t.sigmask;
            if bits == 0 {
                return ret;
            }
            picked = bits.trailing_zeros() as u64;
        }
        if from_queue {
            t.pendingq.remove(pick_i);
        }
        t.pending &= !(1u64 << picked);
        let value = if picked >= 32 {
            match t.rtq.iter().position(|(sg, _)| *sg == picked) {
                Some(i) => t.rtq.remove(i).map(|p| p.1).unwrap_or(0),
                None => 0,
            }
        } else {
            0
        };
        let handler = t.handlers[picked as usize];
        (picked, value, handler)
    };
    set_rax(rsp, ret);
    if handler == 0 {
        if sig == SIGSTOP || sig == SIGTSTP {
            stop_current();
        }
        if sig != SIGCONT {
            exit_current(128 + sig);
        }
        return 0;
    }
    raise_ctx(rsp, sig, handler, value);
    0
}

pub fn sig_return(uctx: u64) -> u64 {
    let data = match crate::frame::mem::user_read(uctx, 160) {
        Some(d) => d,
        None => return err(EFAULT),
    };
    let mut s = SCHED.lock();
    let id = match s.current[cpu_id()] {
        Some(i) => i,
        None => return err(ESRCH),
    };
    let rsp = s.tasks[id as usize].saved_rsp;
    {
        let t = &mut s.tasks[id as usize];
        if t.insig {
            t.sigmask = t.sigold;
            t.insig = false;
            t.alt_on = false;
        }
    }
    let mut vals = [0u64; frame::CTX_LEN];
    for i in 0..20 {
        let mut v = [0u8; 8];
        v.copy_from_slice(&data[(i * 8) as usize..(i * 8 + 8) as usize]);
        vals[i] = u64::from_le_bytes(v);
    }
    frame::ctx_load(rsp, &vals);
    u64::from_le_bytes(data[112..120].try_into().unwrap_or([0; 8]))
}

pub extern "sysv64" fn timer_tick(saved_rsp: u64) {
    crate::dev::legacy::TICKS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    crate::dev::legacy::eoi_timer();
    wake_sleepers(crate::dev::legacy::uptime_ms());
    record_saved(saved_rsp);
    if can_preempt() {
        schedule_switch();
    }
}

pub extern "sysv64" fn keyboard_irq(saved_rsp: u64) {
    let ev = crate::dev::keyboard::irq();
    crate::dev::legacy::eoi_keyboard();
    match ev {
        1 => key_wake(),
        2 => sigint_all(),
        _ => {}
    }
    record_saved(saved_rsp);
    if can_preempt() {
        schedule_switch();
    }
}

// tlb shootdown IPI (vector 0x52): reload cr3 if this cpu still runs the
// requested space, then ack the request generation. never takes locks and
// never schedules - safe to land anywhere on either cpu.
pub extern "sysv64" fn ipi_dispatch(_saved_rsp: u64) {
    use core::sync::atomic::Ordering;
    crate::frame::smp::lapic_eoi();
    let cpu = crate::frame::smp::cpu_id();
    let req = crate::frame::smp::IPI_REQ_CR3[cpu].load(Ordering::Acquire);
    let gen = crate::frame::smp::IPI_REQ_GEN[cpu].load(Ordering::Acquire);
    if req != 0 && req == crate::frame::smp::CURRENT_CR3[cpu].load(Ordering::Acquire) {
        let (cur, _) = x86_64::registers::control::Cr3::read();
        crate::frame::mem::switch_cr3(cur);
    }
    crate::frame::smp::IPI_ACK[cpu].store(gen, Ordering::Release);
}
