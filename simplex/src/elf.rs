use x86_64::structures::paging::Page;
use x86_64::VirtAddr;

use crate::frame::mem::{alloc_frame, AddressSpace, write_frame, zero_frame};

const USER_BASE: u64 = 0x400000;
const USER_TOP: u64 = 0x2000_0000_0000;

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn u64le(b: &[u8], o: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[o..o + 8]);
    u64::from_le_bytes(a)
}

pub fn load(
    blob: &[u8],
    node: Option<usize>,
    space: &AddressSpace,
    vmas: &mut alloc::vec::Vec<crate::proc::Vma>,
) -> Result<u64, ()> {
    if blob.len() < 64 {
        return Err(());
    }
    if &blob[0..4] != b"\x7fELF" {
        return Err(());
    }
    if blob[4] != 2 || blob[5] != 1 {
        return Err(());
    }
    let etype = u16le(blob, 16);
    if etype != 2 && etype != 3 {
        return Err(());
    }
    if u16le(blob, 18) != 62 {
        return Err(());
    }
    let entry = u64le(blob, 24);
    let phoff = u64le(blob, 32) as usize;
    let phentsize = u16le(blob, 54) as usize;
    let phnum = u16le(blob, 56) as usize;
    let phend = phoff
        .checked_add(phnum.checked_mul(phentsize).ok_or(())?)
        .ok_or(())?;
    if phend > blob.len() {
        return Err(());
    }
    let base = if etype == 3 { USER_BASE } else { 0 };
    let kimg = ((crate::kernel_run as usize as u64) >> 21) & 0x1FF;
    let klo = kimg * 0x20_0000;
    let khi = klo + 0x20_0000;
    for i in 0..phnum {
        let off = phoff + i * phentsize;
        if off + 56 > blob.len() {
            return Err(());
        }
        if u32le(blob, off) != 1 {
            continue;
        }
        let pflags = u32le(blob, off + 4);
        let foff = u64le(blob, off + 8);
        let vaddr = u64le(blob, off + 16).checked_add(base).ok_or(())?;
        let filesz = u64le(blob, off + 32);
        let memsz = u64le(blob, off + 40);
        let end = vaddr.checked_add(memsz).ok_or(())?;
        if vaddr < USER_BASE || end > USER_TOP {
            return Err(());
        }
        let page_lo = vaddr & !0xFFF;
        let page_hi = (end + 0xFFF) & !0xFFF;
        if page_lo < khi && page_hi > klo {
            return Err(());
        }
        match node {
            Some(n) => {
                let ftotal = crate::fs::node_size(n);
                let fend = foff.checked_add(filesz).ok_or(())?;
                if fend > ftotal {
                    return Err(());
                }
                let page_lo = vaddr & !0xFFF;
                let page_hi = (end + 0xFFF) & !0xFFF;
                let mut prot = 1u64;
                if pflags & 2 != 0 {
                    prot |= 2;
                }
                if pflags & 1 != 0 {
                    prot |= 4;
                }
                vma_add_v(
                    vmas,
                    crate::proc::Vma {
                        start: page_lo,
                        end: page_hi,
                        prot,
                        shared: false,
                        node: n,
                        off: foff - (vaddr - page_lo),
                        fsz: foff + filesz,
                    },
                );
            }
            None => map_segment(blob, foff, vaddr, filesz, memsz, pflags & 1 != 0, space)?,
        }
    }
    Ok(entry + base)
}

fn vma_add_v(vmas: &mut alloc::vec::Vec<crate::proc::Vma>, v: crate::proc::Vma) {
    let i = match vmas.iter().position(|x| x.start > v.start) {
        Some(i) => i,
        None => vmas.len(),
    };
    vmas.insert(i, v);
}

fn map_segment(
    blob: &[u8],
    foff: u64,
    vaddr: u64,
    filesz: u64,
    memsz: u64,
    exec: bool,
    space: &AddressSpace,
) -> Result<(), ()> {
    if memsz == 0 {
        return Ok(());
    }
    let fend = foff.checked_add(filesz).ok_or(())?;
    if fend > blob.len() as u64 {
        return Err(());
    }
    let mut page_v = vaddr & !0xFFF;
    let last = vaddr + memsz;
    while page_v < last {
        let page = Page::containing_address(VirtAddr::new(page_v));
        let frame = alloc_frame().ok_or(())?;
        space.map_page(page, frame, exec);
        zero_frame(frame);
        let lo = page_v.max(vaddr);
        let hi = (page_v + 4096).min(vaddr + filesz);
        if lo < hi {
            let src = &blob[(foff + (lo - vaddr)) as usize..(foff + (hi - vaddr)) as usize];
            write_frame(frame, (lo - page_v) as usize, src);
        }
        page_v += 4096;
    }
    Ok(())
}
