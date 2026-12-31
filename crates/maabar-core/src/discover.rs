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
//!
//! What the walk is for, stated so nobody adds a fifth arm to it: it covers the entry
//! point, every direct branch target reachable from it, and the words in between. It is
//! the cheap half, and it gets a binary started. Everything else - a call through a
//! register, a dispatch table, a return address the image does not name - is discovered
//! at the refusal site, where the runtime already knows the exact address it is missing.
//! A case that lazy discovery handles by construction does not belong here.

use std::collections::{BTreeSet, VecDeque};

use translation_core::arm64::{Arm64Instruction, decode};

use crate::elf::{FunctionBody, Segment};

/// Every body reachable from `entry` by decoding and following direct branches.
///
/// Bodies are returned in address order, each one running from its first word to the word
/// before whichever comes first: the next body's start, a terminator (`ret`, `br`), or a
/// word that does not decode. A start is kept even when another body's straight-line run
/// passed through it, because the dispatcher can only enter an address the map holds a
/// body at - a branch into the middle of a run is how a cold path is written.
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
    let mut visited: BTreeSet<u64> = BTreeSet::new();
    let mut queue: VecDeque<u64> = VecDeque::new();
    queue.push_back(entry);
    while let Some(start) = queue.pop_front() {
        if !starts.insert(start) {
            continue;
        }
        let mut address = start;
        while let Some(word) = word_at(address) {
            if !visited.insert(address) {
                break;
            }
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
                // path like any other, and the target is a body in its own right. `tbz`
                // and `tbnz` are in this arm because a real image uses them: the musl
                // fixture's first stop was a `tbz` at `0x101048c` naming `0x10104a0`,
                // which this walk dropped while it was missing from the list.
                Arm64Instruction::BranchCondition { displacement, .. }
                | Arm64Instruction::CompareBranch { displacement, .. }
                | Arm64Instruction::CompareBranch32 { displacement, .. }
                | Arm64Instruction::TestBitBranch { displacement, .. } => {
                    let to = target(address, *displacement);
                    if word_at(to).is_some() {
                        queue.push_back(to);
                    }
                }
                // A register holds the target and this walk cannot read a register - for
                // `ret`, that register is x30. The engine reports a call to an unnamed
                // address; it does not guess one here.
                // A register call names no callee, but it does come back: the word after
                // it is reachable, so it is a start even though this body ends here. The
                // engine hands the run back at that address when the callee is the last
                // body it can enter, and `run_chain` writes the callee's return value into
                // X0 only when the chain ends (runtime.rs:830) - so an address that is not
                // an entry drops it, which is how the musl fixture printed its line and
                // exited 1 instead of 42.
                Arm64Instruction::BranchLinkRegister { .. } => {
                    let returns_to = address + 4;
                    if word_at(returns_to).is_some() {
                        queue.push_back(returns_to);
                    }
                    falls_through = false;
                }
                Arm64Instruction::BranchRegister { .. }
                | Arm64Instruction::Return
                | Arm64Instruction::Exception { .. } => falls_through = false,
                _ => {}
            }
            if !falls_through {
                break;
            }
            address += 4;
        }
    }

    // A start is a start even when another body's straight-line run passed through it: a
    // branch into the middle of a run is how a cold path and a size-class helper are
    // written, and the dispatcher can only enter an address the map holds a body at. So
    // each start is walked again for its own extent, which ends at the next start, at a
    // terminator, or at a word that does not decode - whichever comes first.
    let ordered: Vec<u64> = starts.iter().copied().collect();
    let mut bodies: Vec<FunctionBody> = Vec::new();
    for (index, start) in ordered.iter().copied().enumerate() {
        let next_start = ordered.get(index + 1).copied();
        let mut address = start;
        let mut end = start;
        while let Some(word) = word_at(address) {
            if Some(address) == next_start {
                break;
            }
            end = address + 4;
            let Ok(instruction) = decode(word, 0) else {
                break;
            };
            if matches!(
                instruction,
                // A `b` leaves and does not come back, so the words after it are not
                // this body's: they are dead unless something else names them. A call
                // and a conditional branch both come back, so the run carries on.
                Arm64Instruction::Branch { .. }
                    | Arm64Instruction::BranchRegister { .. }
                    | Arm64Instruction::BranchLinkRegister { .. }
                    | Arm64Instruction::Return
                    | Arm64Instruction::Exception { .. }
            ) {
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

    /// `tbz` is a direct branch like `cbz`: its target is a body. Without this arm the
    /// walk silently drops the target and the dispatcher refuses it at run time, which is
    /// how the musl fixture stopped.
    #[test]
    fn a_test_bit_branch_names_its_target() {
        // `tbz w2, #2, .+8` at 0x1000, `ret` at 0x1004, `ret` at 0x1008.
        let words = [0x3610_0040, 0xd65f_03c0, 0xd65f_03c0];
        let bodies = entry_following_bodies(&[segment(0x1000, &words)], 0x1000);
        let starts: Vec<u64> = bodies.iter().map(|body| body.address).collect();
        assert_eq!(starts, vec![0x1000, 0x1008]);
    }

    /// A start another body's straight-line run passed through is still a body. The musl
    /// fixture's second stop was exactly this: a `cbz` fell through a run that a `tbz`
    /// had already walked, and the map held no body where the dispatcher had to enter.
    #[test]
    fn a_start_inside_a_run_gets_its_own_body() {
        // `cbz x0, .+8` at 0x1000, `nop` at 0x1004, `ret` at 0x1008.
        let words = [0xb400_0040, 0xd503_201f, 0xd65f_03c0];
        let bodies = entry_following_bodies(&[segment(0x1000, &words)], 0x1000);
        let starts: Vec<u64> = bodies.iter().map(|body| body.address).collect();
        assert_eq!(starts, vec![0x1000, 0x1008]);
        assert_eq!(
            bodies[0].bytes.len(),
            8,
            "the first body stops where the second starts"
        );
        assert_eq!(bodies[1].bytes.len(), 4);
    }

    /// A `blr` comes back, so the word after it is a body even though the walk cannot
    /// name the callee. Without it the return address is a gap, and the engine hands the
    /// run back there with the callee's return value already dropped.
    #[test]
    fn a_register_call_comes_back_to_a_body() {
        // `blr x21` at 0x1000, `ret` at 0x1004.
        let words = [0xd63f_02a0, 0xd65f_03c0];
        let bodies = entry_following_bodies(&[segment(0x1000, &words)], 0x1000);
        let starts: Vec<u64> = bodies.iter().map(|body| body.address).collect();
        assert_eq!(starts, vec![0x1000, 0x1004]);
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
