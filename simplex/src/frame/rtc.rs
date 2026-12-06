use x86_64::instructions::port::Port;

static mut INDEX: Port<u8> = Port::new(0x70);
static mut DATA: Port<u8> = Port::new(0x71);

const REG_A: u8 = 0x0A;
const REG_B: u8 = 0x0B;
const UIP: u8 = 0x80;

fn cmos(reg: u8) -> u8 {
    unsafe {
        (*core::ptr::addr_of_mut!(INDEX)).write(reg & 0x7F);
        (*core::ptr::addr_of_mut!(DATA)).read()
    }
}

fn updating() -> bool {
    cmos(REG_A) & UIP != 0
}

fn bcd(v: u8) -> u8 {
    (v & 0x0F) + (v >> 4) * 10
}

pub fn datetime() -> (u64, u8, u8, u8, u8, u8) {
    let mut sec;
    let mut min;
    let mut hour;
    let mut day;
    let mut mon;
    let mut year;
    loop {
        while updating() {}
        sec = cmos(0x00);
        min = cmos(0x02);
        hour = cmos(0x04);
        day = cmos(0x07);
        mon = cmos(0x08);
        year = cmos(0x09);
        if !updating() {
            break;
        }
    }
    let regb = cmos(REG_B);
    let pm = hour & 0x80 != 0;
    if regb & 0x04 == 0 {
        sec = bcd(sec);
        min = bcd(min);
        hour = bcd(hour & 0x7F);
        day = bcd(day);
        mon = bcd(mon);
        year = bcd(year);
    }
    if regb & 0x02 == 0 && pm {
        hour = (hour + 12) % 24;
    }
    let full = 2000 + year as u64;
    (full, mon, day, hour, min, sec)
}
