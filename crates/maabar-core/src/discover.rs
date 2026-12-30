//! Body discovery by following the entry point.
//!
//! The loader's first two sources are names: the symbol table, then the unwind tables,
//! both of which a distribution image has usually had removed or never had. This is the
//! third, and it asks the code instead of a table: start at the entry point, decode one
//! word at a time, and follow every direct branch to its target. What the walk reaches is
//! a body; what it does not reach is not.
//!
//! The last part is why this exists rather than a linear sweep. Measured on the pinned
//! busybox (see `docs/MILESTONE-18.md`), a sweep of every aligned word that decodes as an
//! instruction calls 366,745 places a body start, of which 300,734 are reached by no path
//! from the entry point and named by no table. Following branches finds 7,778 starts on
//! the same image. On a musl binary, where both tables name almost nothing, following the
//! entry point is the difference between two bodies and eighty-seven.
//!
//! What it cannot do: an indirect branch - `br x16` through a PLT slot, a return, a jump
//! table - names no target, so the walk stops there. That is why this source comes after
//! the tables and not before them, and why a body it finds is named by its address.

use std::collections::{BTreeSet, VecDeque};

use translation_core::arm64::{Arm64Instruction, decode};

use crate::elf::{FunctionBody, Segment};

/// Every body reachable from `entry` by decoding and following direct branches.
///
/// Bodies are returned in address order, each one running from its first word to the word
/// before the walk stopped: a terminator (`ret`, `br`), a word that does not decode, or a
/// word an earlier body already covered, which is how a shared tail is charged once.
pub fn entry_following_bodies(segments: &[Segment], entry: u64) -> Vec<FunctionBody> {
    let code: Vec<(u64, &[u8])> = segments
        .iter()
        .filter(|segment| segment.executable)
        .map(|segment| (segment.vaddr, segment.bytes.as_slice()))
        .collect();
    let word_at = |address: u64| -> Option<u32> {
        code.iter().find_map(|(base, bytes)| {
            if address >= *base && address + 4 <= base + bytes.len() as u64 {
                let offset = (address - base) as usize;
                Some(u32::from_le_bytes(
                    bytes[offset..offset + 4].try_into().ok()?,
                ))
            } else {
                None
            }
        })
    };
    let target = |address: u64, displacement: i64| (address as i64 + displacement) as u64;

    let mut starts: BTreeSet<u64> = BTreeSet::new();
    let mut covered: BTreeSet<u64> = BTreeSet::new();
    let mut bodies: Vec<FunctionBody> = Vec::new();
    let mut queue: VecDeque<u64> = VecDeque::new();
    queue.push_back(entry);
    while let Some(start) = queue.pop_front() {
        if !starts.insert(start) {
            continue;
        }
        let mut address = start;
        let mut end = start;
        while let Some(word) = word_at(address) {
            if !covered.insert(address) {
                break;
            }
            end = address + 4;
            let Ok(instruction) = decode(word, 0) else {
                break;
            };
            let mut falls_through = true;
            match &instruction {
                // A branch leaves: the target is the body. A call leaves and comes back:
                // the target is a body too, and the caller carries on after it.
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
                // Both arms are followed and the walk carries on: the fall-through is a
                // path like any other, and the target is a body in its own right.
                Arm64Instruction::BranchCondition { displacement, .. }
                | Arm64Instruction::CompareBranch { displacement, .. }
                | Arm64Instruction::CompareBranch32 { displacement, .. } => {
                    let to = target(address, *displacement);
                    if word_at(to).is_some() {
                        queue.push_back(to);
                    }
                }
                // A register holds the target and this walk cannot read a register - for
                // `ret`, that register is x30. The engine reports a call to an unnamed
                // address; it does not guess one here.
                Arm64Instruction::BranchRegister { .. }
                | Arm64Instruction::BranchLinkRegister { .. }
                | Arm64Instruction::Return
                | Arm64Instruction::Exception { .. } => falls_through = false,
                _ => {}
            }
            if !falls_through {
                break;
            }
            address += 4;
        }
        if end > start {
            let bytes = (start..end)
                .step_by(4)
                .filter_map(|address| word_at(address).map(|word| word.to_le_bytes()))
                .flatten()
                .collect();
            bodies.push(FunctionBody {
                name: format!("{start:#x}"),
                address: start,
                bytes,
            });
        }
    }
    bodies.sort_by_key(|body| body.address);
    bodies
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(vaddr: u64, words: &[u32]) -> Segment {
        Segment {
            vaddr,
            bytes: words.iter().flat_map(|word| word.to_le_bytes()).collect(),
            executable: true,
            writable: false,
            file_size: (words.len() * 4) as u64,
            align: 4,
        }
    }

    /// `b .+8` lands on a `ret`; the word after the branch is a separate body only
    /// because nothing falls into it from the branch itself.
    #[test]
    fn a_branch_names_its_target_as_a_body() {
        let words = [0x1400_0002, 0xd503_201f, 0xd65f_03c0];
        let bodies = entry_following_bodies(&[segment(0x1000, &words)], 0x1000);
        let starts: Vec<u64> = bodies.iter().map(|body| body.address).collect();
        assert_eq!(starts, vec![0x1000, 0x1008]);
        assert_eq!(
            bodies[0].bytes.len(),
            4,
            "the branch leaves, so its body is one word"
        );
        assert_eq!(
            bodies[1].bytes.len(),
            4,
            "and the ret is reached only by the branch"
        );
    }

    /// A conditional branch is two paths, and both are bodies: the target and the word
    /// that follows. Without following it, the second body is invisible.
    #[test]
    fn a_conditional_branch_names_both_paths() {
        // `cbz x0, .+8` at 0x1000, `ret` at 0x1004, `ret` at 0x1008.
        let words = [0xb400_0040, 0xd65f_03c0, 0xd65f_03c0];
        let bodies = entry_following_bodies(&[segment(0x1000, &words)], 0x1000);
        let starts: Vec<u64> = bodies.iter().map(|body| body.address).collect();
        assert_eq!(starts, vec![0x1000, 0x1008]);
        assert_eq!(
            bodies[0].bytes.len(),
            8,
            "the fall-through stays in the first body"
        );
    }

    /// A register branch names nothing: the walk stops, and the word after it is not
    /// invented as a body.
    #[test]
    fn a_register_branch_ends_the_walk() {
        let words = [0xd61f_0200, 0xd65f_03c0];
        let bodies = entry_following_bodies(&[segment(0x1000, &words)], 0x1000);
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].bytes.len(), 4);
    }
}
