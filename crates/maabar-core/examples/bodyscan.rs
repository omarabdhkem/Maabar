//! What body discovery finds in an image, by strategy.
//!
//! Three numbers for one image, so the strategy is chosen by measurement rather than by
//! preference: what following the entry point and its branches reaches, what the symbol
//! table and the unwind tables name, plus the walk over what they left uncovered, and how
//! many aligned words
//! a linear sweep would call a body start - with how many of those the entry walk also
//! reached, because a start no path reaches and no symbol names is the one a sweep
//! invents.
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;

use maabar_core::Image;
use translation_core::arm64::{Arm64Instruction, decode};

fn main() {
    let path = PathBuf::from(std::env::args().nth(1).expect("usage: bodyscan <image>"));
    let bytes = std::fs::read(&path).expect("the image reads");
    let image = Image::parse(&bytes).expect("the image parses");
    let exec: Vec<(u64, Vec<u8>)> = image
        .segments
        .iter()
        .filter(|segment| segment.executable)
        .map(|segment| (segment.vaddr, segment.bytes.clone()))
        .collect();

    let word_at = |address: u64| -> Option<u32> {
        for (base, bytes) in &exec {
            if address >= *base && address + 4 <= base + bytes.len() as u64 {
                let offset = (address - base) as usize;
                return Some(u32::from_le_bytes(
                    bytes[offset..offset + 4].try_into().expect("4 bytes"),
                ));
            }
        }
        None
    };
    let target =
        |address: u64, displacement: i64| -> u64 { (address as i64 + displacement) as u64 };

    let mut starts: BTreeSet<u64> = BTreeSet::new();
    let mut covered: BTreeSet<u64> = BTreeSet::new();
    let mut queue: VecDeque<u64> = VecDeque::new();
    queue.push_back(image.entry);
    while let Some(start) = queue.pop_front() {
        if !starts.insert(start) {
            continue;
        }
        let mut address = start;
        while let Some(word) = word_at(address) {
            if !covered.insert(address) {
                break;
            }
            let Ok(instruction) = decode(word, 0) else {
                break;
            };
            let mut falls_through = true;
            match &instruction {
                Arm64Instruction::Branch { displacement } => {
                    let to = target(address, *displacement);
                    if word_at(to).is_some() {
                        queue.push_back(to);
                    }
                    falls_through = false;
                }
                Arm64Instruction::BranchLink { displacement } => {
                    let to = target(address, *displacement);
                    if word_at(to).is_some() {
                        queue.push_back(to);
                    }
                }
                Arm64Instruction::BranchCondition { displacement, .. }
                | Arm64Instruction::CompareBranch { displacement, .. }
                | Arm64Instruction::CompareBranch32 { displacement, .. } => {
                    let to = target(address, *displacement);
                    if word_at(to).is_some() {
                        queue.push_back(to);
                    }
                }
                Arm64Instruction::BranchRegister { .. }
                | Arm64Instruction::BranchLinkRegister { .. }
                | Arm64Instruction::Exception { .. } => falls_through = false,
                _ => {}
            }
            if !falls_through {
                break;
            }
            address += 4;
        }
    }

    let mut sweep: BTreeSet<u64> = BTreeSet::new();
    for (base, bytes) in &exec {
        let mut offset = 0;
        while offset + 4 <= bytes.len() {
            let word = u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4 bytes"));
            if decode(word, 0).is_ok() {
                sweep.insert(base + offset as u64);
            }
            offset += 4;
        }
    }
    let reachable = sweep
        .iter()
        .filter(|address| covered.contains(*address))
        .count();
    let loader = image
        .function_bodies()
        .map(|bodies| bodies.len())
        .unwrap_or(0);

    println!(
        "image {} ({} byte(s), entry {:#x})",
        path.display(),
        bytes.len(),
        image.entry
    );
    println!(
        "  loader after discovery (tables, then the walk): {} bodies",
        loader
    );
    println!(
        "  entry-following: {} starts, {} words covered",
        starts.len(),
        covered.len()
    );
    println!(
        "  sweep: {} aligned words decode as an instruction",
        sweep.len()
    );
    println!(
        "  of the sweep's {} starts, {} are covered by entry-following and {} are not",
        sweep.len(),
        reachable,
        sweep.len() - reachable
    );
}
