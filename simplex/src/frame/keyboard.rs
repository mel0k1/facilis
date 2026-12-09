use alloc::collections::VecDeque;
use alloc::vec::Vec;
use super::lk;
use x86_64::instructions::port::Port;

static BUF: lk::Lk<VecDeque<u8>> = lk::Lk::new(VecDeque::new(), "kbd-buf");
static SHIFT: lk::Lk<bool> = lk::Lk::new(false, "kbd-shift");
static EXT: lk::Lk<bool> = lk::Lk::new(false, "kbd-ext");
static CTRL: lk::Lk<bool> = lk::Lk::new(false, "kbd-ctrl");

static mut DATA_PORT: Port<u8> = Port::new(0x60);

const CAP: usize = 256;

fn decode(c: u8, shift: bool) -> Option<u8> {
    let base: u8 = match c {
        0x02 => b'1',
        0x03 => b'2',
        0x04 => b'3',
        0x05 => b'4',
        0x06 => b'5',
        0x07 => b'6',
        0x08 => b'7',
        0x09 => b'8',
        0x0A => b'9',
        0x0B => b'0',
        0x0C => b'-',
        0x0D => b'=',
        0x0E => 0x08,
        0x0F => b'\t',
        0x10 => b'q',
        0x11 => b'w',
        0x12 => b'e',
        0x13 => b'r',
        0x14 => b't',
        0x15 => b'y',
        0x16 => b'u',
        0x17 => b'i',
        0x18 => b'o',
        0x19 => b'p',
        0x1A => b'[',
        0x1B => b']',
        0x1C => b'\n',
        0x1E => b'a',
        0x1F => b's',
        0x20 => b'd',
        0x21 => b'f',
        0x22 => b'g',
        0x23 => b'h',
        0x24 => b'j',
        0x25 => b'k',
        0x26 => b'l',
        0x27 => b';',
        0x28 => b'\'',
        0x29 => b'`',
        0x2B => b'\\',
        0x2C => b'z',
        0x2D => b'x',
        0x2E => b'c',
        0x2F => b'v',
        0x30 => b'b',
        0x31 => b'n',
        0x32 => b'm',
        0x33 => b',',
        0x34 => b'.',
        0x35 => b'/',
        0x37 => b'*',
        0x39 => b' ',
        _ => return None,
    };
    if !shift {
        return Some(base);
    }
    Some(match base {
        b'a'..=b'z' => base - 32,
        b'1' => b'!',
        b'2' => b'@',
        b'3' => b'#',
        b'4' => b'$',
        b'5' => b'%',
        b'6' => b'^',
        b'7' => b'&',
        b'8' => b'*',
        b'9' => b'(',
        b'0' => b')',
        b'-' => b'_',
        b'=' => b'+',
        b'[' => b'{',
        b']' => b'}',
        b';' => b':',
        b'\'' => b'"',
        b'`' => b'~',
        b'\\' => b'|',
        b',' => b'<',
        b'.' => b'>',
        b'/' => b'?',
        _ => base,
    })
}

pub fn irq() -> u8 {
    let code = unsafe { (*core::ptr::addr_of_mut!(DATA_PORT)).read() };
    let mut ext = EXT.lock();
    if *ext {
        *ext = false;
        return 0;
    }
    if code == 0xE0 {
        *ext = true;
        return 0;
    }
    drop(ext);
    let release = code & 0x80 != 0;
    let make = code & 0x7F;
    if make == 0x2A || make == 0x36 {
        *SHIFT.lock() = !release;
        return 0;
    }
    if make == 0x1D {
        *CTRL.lock() = !release;
        return 0;
    }
    if release {
        return 0;
    }
    if make == 0x2E && *CTRL.lock() {
        return 2;
    }
    let ch = match decode(make, *SHIFT.lock()) {
        Some(c) => c,
        None => return 0,
    };
    let mut buf = BUF.lock();
    if buf.len() >= CAP {
        return 0;
    }
    buf.push_back(ch);
    1
}

pub fn has_data() -> bool {
    !BUF.lock().is_empty()
}

pub fn take(cap: usize) -> Option<Vec<u8>> {
    let mut buf = BUF.lock();
    if buf.is_empty() {
        return None;
    }
    let n = cap.min(buf.len());
    Some(buf.drain(..n).collect())
}
