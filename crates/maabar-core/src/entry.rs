//! The emulator's own entry stub over sealed executable code.
//!
//! The engine's block entry convention is documented as engine API: the guest
//! `X0..=X5` arrive in the System V argument registers, a [`GuestContext`]
//! pointer is the seventh argument, and the guest `X0` comes back in `rax`.
//! The emulator carries its own stub rather than reusing `proxy-bridge`'s,
//! because that one allocates guest memory per call and this one runs on the
//! address space the emulator already owns.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, STEP_BUDGET_FAULT,
};

use crate::state::GuestState;

/// Fault codes the engine stores in [`GuestContext::fault`] for the three
/// exception instructions.
///
/// The engine names these constants internally and exports only the memory and
/// step-budget ones, so the emulator mirrors the numbers here. The tests
/// `an_exit_status_comes_from_a_supervisor_call`, `a_breakpoint_is_reported`
/// and `a_halt_is_reported` measure them against a running block, which is what
/// keeps the mirror honest.
pub const EXCEPTION_FAULT: u64 = 4;
/// See [`EXCEPTION_FAULT`].
pub const BREAKPOINT_FAULT: u64 = 5;
/// See [`EXCEPTION_FAULT`].
pub const HALT_FAULT: u64 = 6;

/// How a translated block left early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The block ran to its return.
    None,
    /// A guest memory access or branch target was outside the address space.
    GuestFault,
    /// The block exhausted the step budget.
    StepBudget,
    /// The guest executed `SVC #imm` and the engine surfaced it.
    SupervisorCall,
    /// The guest executed `BRK #imm`.
    Breakpoint,
    /// The guest executed `HLT #imm`.
    Halt,
    /// The engine stored a fault code this emulator does not know.
    Unknown(u64),
}

impl Fault {
    fn from_code(code: u64) -> Self {
        match code {
            0 => Self::None,
            STEP_BUDGET_FAULT => Self::StepBudget,
            1 => Self::GuestFault,
            EXCEPTION_FAULT => Self::SupervisorCall,
            BREAKPOINT_FAULT => Self::Breakpoint,
            HALT_FAULT => Self::Halt,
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
    /// The immediate of the exception instruction that ended the block, when
    /// [`Fault::SupervisorCall`], [`Fault::Breakpoint`] or [`Fault::Halt`] is
    /// set.
    pub exception: u64,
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
        steps: MAX_EXECUTION_STEPS as u64,
        thread_pointer: state.thread_pointer,
        exception: 0,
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
            thread_pointer: context.thread_pointer,
        },
        fault: Fault::from_code(context.fault),
        exception: context.exception,
    }
}
