//! Guest state at every boundary.
//!
//! The emulator, not the engine, owns the canonical guest state: it hands the
//! engine a starting state and takes back the state the engine leaves behind,
//! whichever of the two execution paths ran.

use translation_core::{ExecutionState, Nzcv};

/// Guest general-purpose registers `X0..=X30`.
pub const GUEST_REGISTERS: usize = 31;

/// The guest register file, stack pointer and condition flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestState {
    /// `X0..=X30`.
    pub registers: [u64; GUEST_REGISTERS],
    /// Stack pointer.
    pub sp: u64,
    /// Condition flags packed as `N=bit 3`, `Z=bit 2`, `C=bit 1`, `V=bit 0`.
    pub flags: u64,
    /// This thread's `TPIDR_EL0`.
    pub thread_pointer: u64,
}

impl GuestState {
    /// State for an entry: `X0..=X5` from `arguments`, the rest zero, `SP` at
    /// the top of the guest stack, flags clear.
    #[must_use]
    pub fn at_entry(stack_pointer: u64, arguments: [u64; 6]) -> Self {
        let mut registers = [0u64; GUEST_REGISTERS];
        registers[..arguments.len()].copy_from_slice(&arguments);
        Self {
            registers,
            sp: stack_pointer,
            flags: 0,
            thread_pointer: 0,
        }
    }

    /// The same state with `TPIDR_EL0` set.
    #[must_use]
    pub fn with_thread_pointer(mut self, thread_pointer: u64) -> Self {
        self.thread_pointer = thread_pointer;
        self
    }

    /// Guest `X0`.
    #[must_use]
    pub fn x0(&self) -> u64 {
        self.registers[0]
    }

    /// Guest `X30`, the link register.
    #[must_use]
    pub fn link_register(&self) -> u64 {
        self.registers[30]
    }

    /// The condition flags as the engine's `Nzcv`.
    #[must_use]
    pub fn nzcv(&self) -> Nzcv {
        Nzcv {
            n: self.flags & 0b1000 != 0,
            z: self.flags & 0b0100 != 0,
            c: self.flags & 0b0010 != 0,
            v: self.flags & 0b0001 != 0,
        }
    }

    /// Take the state the interpreter finished with.
    #[must_use]
    pub fn from_execution_state(state: ExecutionState) -> Self {
        Self {
            registers: state.registers,
            sp: state.sp,
            flags: pack(state.flags),
            thread_pointer: 0,
        }
    }
}

fn pack(flags: Nzcv) -> u64 {
    u64::from(flags.n) << 3 | u64::from(flags.z) << 2 | u64::from(flags.c) << 1 | u64::from(flags.v)
}
