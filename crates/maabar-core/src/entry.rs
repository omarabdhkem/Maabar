//! The emulator's own entry stub over sealed executable code.
//!
//! The engine's block entry convention is documented as engine API: the guest
//! `X0..=X5` arrive in the System V argument registers, a [`GuestContext`]
//! pointer is the seventh argument, and the guest `X0` comes back in `rax`.
//! The emulator carries its own stub rather than reusing `proxy-bridge`'s,
//! because that one allocates guest memory per call and this one runs on the
//! address space the emulator already owns.

use translation_core::{ExecutableCode, GuestContext, GuestMemory, STEP_BUDGET_FAULT};

use crate::state::GuestState;

/// How a translated block left early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The block ran to its return.
    None,
    /// A guest memory access or branch target was outside the address space.
    GuestFault,
    /// The block exhausted the step budget.
    StepBudget,
    /// The engine stored a fault code this emulator does not know.
    Unknown(u64),
}

impl Fault {
    fn from_code(code: u64) -> Self {
        match code {
            0 => Self::None,
            STEP_BUDGET_FAULT => Self::StepBudget,
            1 => Self::GuestFault,
            other => Self::Unknown(other),
        }
    }
}

/// What one call into translated code left behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeRun {
    /// Guest `X0` as the block returned it.
    pub x0: u64,
    /// Guest state the block wrote back.
    pub state: GuestState,
    /// How the block left.
    pub fault: Fault,
}

type RawEntry = unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64;

/// Call a sealed block with `state` and return the state it leaves.
///
/// The block must have been translated against `memory`, and `memory` must
/// outlive the call: the block holds its address for the duration.
pub fn call_translated(
    code: &ExecutableCode,
    state: &GuestState,
    memory: &mut GuestMemory,
) -> NativeRun {
    // SAFETY: the pointer comes from a sealed `ExecutableCode`, whose bytes the
    // engine generated for this exact entry convention, and the signature
    // below is that convention.
    let entry: RawEntry = unsafe { std::mem::transmute(code.as_ptr()) };
    let mut context = GuestContext {
        registers: state.registers,
        sp: state.sp,
        flags: state.flags,
        fault: 0,
        memory: memory as *mut GuestMemory,
    };
    let registers = context.registers;
    // SAFETY: every argument is a plain integer or a pointer to `context`,
    // which is live for the call, and the block's contract is the one the
    // engine documents.
    let x0 = unsafe {
        entry(
            registers[0], registers[1], registers[2], registers[3], registers[4], registers[5],
            &mut context,
        )
    };
    NativeRun {
        x0,
        state: GuestState {
            registers: context.registers,
            sp: context.sp,
            flags: context.flags,
        },
        fault: Fault::from_code(context.fault),
    }
}
