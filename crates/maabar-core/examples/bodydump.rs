//! Print the bodies `Image::function_bodies` answers with, inside an address range.
use std::path::PathBuf;

use maabar_core::Image;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = PathBuf::from(args.next().expect("usage: bodydump <image> <from> <to>"));
    let from =
        u64::from_str_radix(args.next().expect("from").trim_start_matches("0x"), 16).expect("hex");
    let to =
        u64::from_str_radix(args.next().expect("to").trim_start_matches("0x"), 16).expect("hex");
    let bytes = std::fs::read(&path).expect("reads");
    let image = Image::parse(&bytes).expect("parses");
    let bodies = image.function_bodies().expect("bodies");
    println!("{} bodies in the image", bodies.len());
    for body in bodies
        .iter()
        .filter(|body| body.address < to && body.address + body.bytes.len() as u64 > from)
    {
        println!(
            "  {:#x} .. {:#x}  ({} bytes)",
            body.address,
            body.address + body.bytes.len() as u64,
            body.bytes.len()
        );
    }
    for probe in [0x10104a0u64, 0x10104b0, 0x10104b4, 0x10105b0, 0x10105b4] {
        let holder = bodies
            .iter()
            .find(|body| probe >= body.address && probe < body.address + body.bytes.len() as u64);
        println!(
            "probe {probe:#x}: {:?}",
            holder.map(|body| (body.address, body.bytes.len()))
        );
    }
}
