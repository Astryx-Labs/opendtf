//! Read-only USB debugging: send register reads and print every reply packet.
use opendtf_protocol::Transport;
use std::time::{Duration, Instant};

fn main() {
    let mut b = opendtf_usb::Board::open(0x04b4, 0x00f1, 0).expect("open");
    let t0 = Instant::now();
    let mut drained = 0;
    while let Ok(r) = b.bulk_in(0x82, 512, Duration::from_millis(100)) {
        println!("{:>6} ms  stale {:02x?}", t0.elapsed().as_millis(), r);
        drained += 1;
        if drained > 20 {
            break;
        }
    }
    for (name, cmd) in [
        ("single 4008", vec![0x00u8, 0x08, 0x40, 0x81]),
        (
            "quad 417c-f",
            vec![
                0, 0x7c, 0x41, 0x81, 0, 0x7d, 0x41, 0x81, 0, 0x7e, 0x41, 0x81, 0, 0x7f, 0x41, 0x81,
            ],
        ),
        ("single 417c", vec![0, 0x7c, 0x41, 0x81]),
        ("single 417d", vec![0, 0x7d, 0x41, 0x81]),
    ] {
        b.bulk_out(0x02, &cmd, Duration::from_secs(1)).expect("out");
        println!("{:>6} ms  sent {name}", t0.elapsed().as_millis());
        loop {
            match b.bulk_in(0x82, 512, Duration::from_millis(400)) {
                Ok(r) => println!("{:>6} ms    got {:02x?}", t0.elapsed().as_millis(), r),
                Err(e) => {
                    println!("{:>6} ms    (no more: {e})", t0.elapsed().as_millis());
                    break;
                }
            }
        }
    }
}
