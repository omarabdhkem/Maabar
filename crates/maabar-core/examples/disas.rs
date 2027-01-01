//! Print decoded words of an image over an address range, with direct branch targets.
use std::path::PathBuf;

use maabar_core::Image;
use translation_core::arm64::{Arm64Instruction, decode};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = PathBuf::from(args.next().expect("usage: disas <image> <from> <to>"));
    let from = u64::from_str_radix(args.next().expect("from").trim_start_matches("0x"), 16)
        .expect("from is hex");
    let to = u64::from_str_radix(args.next().expect("to").trim_start_matches("0x"), 16)
        .expect("to is hex");
    let bytes = std::fs::read(&path).expect("reads");
    let image = Image::parse(&bytes).expect("parses");
    let code: Vec<(u64, &[u8])> = image
        .segments
        .iter()
        .filter(|s| s.executable)
        .map(|s| (s.vaddr, s.bytes.as_slice()))
        .collect();
    let word_at = |address: u64| -> Option<u32> {
        code.iter().find_map(|(base, bytes)| {
            if address >= *base && address + 4 <= base + bytes.len() as u64 {
                let off = (address - base) as usize;
                Some(u32::from_le_bytes(bytes[off..off + 4].try_into().ok()?))
            } else {
                None
            }
        })
    };
    let mut address = from;
    while address < to {
        match word_at(address) {
            Some(word) => {
                let decoded = decode(word, 0);
                let target = match &decoded {
                    Ok(Arm64Instruction::Branch { displacement })
                    | Ok(Arm64Instruction::BranchLink { displacement })
                    | Ok(Arm64Instruction::BranchCondition { displacement, .. })
                    | Ok(Arm64Instruction::CompareBranch { displacement, .. })
                    | Ok(Arm64Instruction::CompareBranch32 { displacement, .. })
                    | Ok(Arm64Instruction::TestBitBranch { displacement, .. }) => {
                        format!(" -> {:#x}", (address as i64 + displacement) as u64)
                    }
                    _ => String::new(),
                };
                match decoded {
                    Ok(instruction) => {
                        println!("{address:#x}: {word:#010x}  {instruction:?}{target}")
                    }
                    Err(error) => println!("{address:#x}: {word:#010x}  undecodable ({error:?})"),
                }
            }
            None => println!("{address:#x}: (no bytes)"),
        }
        address += 4;
    }
}
