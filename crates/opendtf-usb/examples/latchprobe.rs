//! Read-only-ish probe: latch the encoder (toggle 0x4108 bit 3, as the vendor
//! driver does ~14×/s while idle) and read the carriage position. No motion.
use opendtf_usb::printer::Printer;

fn main() {
    let mut p = Printer::open().expect("open");
    let before = p.position().expect("pos");
    let r4108 = p.read(&[0x4108]).expect("4108")[0];
    p.write(&[(0x4108, r4108 & !0x08)]).expect("w");
    p.write(&[(0x4108, r4108 | 0x08)]).expect("w");
    let after = p.position().expect("pos");
    println!("0x4108 was {r4108:#04x}; position before latch {before}, after latch {after}");
}
