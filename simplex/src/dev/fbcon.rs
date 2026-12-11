use bootloader_api::info::FrameBuffer;
use core::fmt;
use spin::Mutex;

pub fn probe_dims(fb: &FrameBuffer) -> (usize, usize, usize) {
    let i = fb.info();
    (i.width, i.height, i.bytes_per_pixel)
}

struct Fb {
    buf: &'static mut [u8],
    w: usize,
    h: usize,
    stride: usize,
    col: usize,
    row: usize,
}

static FB: Mutex<Option<Fb>> = Mutex::new(None);

const FG: u8 = 0xd8;
const BG: u8 = 0x0c;

pub fn set_info(buf: &'static mut [u8], w: usize, h: usize, stride: usize) {
    if buf.is_empty() || stride == 0 {
        return;
    }
    let mut fb = Fb {
        buf,
        w,
        h,
        stride,
        col: 0,
        row: 0,
    };
    clear(&mut fb);
    *FB.lock() = Some(fb);
}

fn draw_px(fb: &mut Fb, x: usize, y: usize, c: u8) {
    if x >= fb.w || y >= fb.h {
        return;
    }
    let off = y * fb.stride + x * 3;
    if off + 2 >= fb.buf.len() {
        return;
    }
    fb.buf[off] = c;
    fb.buf[off + 1] = c;
    fb.buf[off + 2] = c;
}

fn clear(fb: &mut Fb) {
    for y in 0..fb.h {
        for x in 0..fb.w {
            draw_px(fb, x, y, BG);
        }
    }
}

const CW: usize = crate::dev::fbfont::CELL_W;
const CH: usize = crate::dev::fbfont::CELL_H;

fn draw_glyph(fb: &mut Fb, g: &[u8], cx: usize, cy: usize) {
    for gy in 0..CH {
        let hi = g[gy * 2] as u16;
        let lo = g[gy * 2 + 1] as u16;
        let bits = (hi << 8) | lo;
        for gx in 0..CW {
            let on = bits & (0x8000u16 >> gx) != 0;
            let px = cx * CW + gx;
            let py = cy * CH + gy;
            draw_px(fb, px, py, if on { FG } else { BG });
        }
    }
}

const BLANK: [u8; crate::dev::fbfont::GLYPH_SIZE] = [0; crate::dev::fbfont::GLYPH_SIZE];

fn glyph_for(b: u8) -> [u8; crate::dev::fbfont::GLYPH_SIZE] {
    let base = &crate::dev::fbfont::FONT;
    let idx = (b as usize).wrapping_sub(32);
    if idx >= crate::dev::fbfont::GLYPH_COUNT {
        return BLANK;
    }
    let mut g = BLANK;
    for i in 0..crate::dev::fbfont::GLYPH_SIZE {
        g[i] = base[idx * crate::dev::fbfont::GLYPH_SIZE + i];
    }
    g
}

fn scroll(fb: &mut Fb) {
    let rh = CH;
    let rows = fb.h / rh;
    let body = rows - 1;
    fb.buf
        .copy_within(rh * fb.stride..(body + 1) * rh * fb.stride, 0);
    for y in (body * rh)..(rows * rh) {
        for x in 0..fb.w {
            draw_px(fb, x, y, BG);
        }
    }
}

fn newline(fb: &mut Fb) {
    fb.col = 0;
    fb.row += 1;
    if fb.row >= fb.h / CH {
        scroll(fb);
        fb.row = (fb.h / CH) - 1;
    }
}

fn put_byte(fb: &mut Fb, b: u8) {
    match b {
        b'\n' => newline(fb),
        b'\r' => fb.col = 0,
        0x08 => {
            if fb.col > 0 {
                fb.col -= 1;
                draw_glyph(fb, &BLANK, fb.col, fb.row);
            }
        }
        32..=126 => {
            if fb.col >= fb.w / CW {
                newline(fb);
            }
            let g = glyph_for(b);
            draw_glyph(fb, &g, fb.col, fb.row);
            fb.col += 1;
        }
        _ => {
            if fb.col >= fb.w / CW {
                newline(fb);
            }
            draw_glyph(fb, &BLANK, fb.col, fb.row);
            fb.col += 1;
        }
    }
}

pub fn write_bytes(b: &[u8]) {
    let mut guard = FB.lock();
    if let Some(fb) = guard.as_mut() {
        for &byte in b {
            put_byte(fb, byte);
        }
    }
}

struct FbFmt;

impl fmt::Write for FbFmt {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        write_bytes(s.as_bytes());
        Ok(())
    }
}

pub fn log_fmt(args: fmt::Arguments) {
    let mut w = FbFmt;
    let _ = fmt::Write::write_fmt(&mut w, format_args!("[simplex] {}\n", args));
}
