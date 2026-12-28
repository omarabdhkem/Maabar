//! The execution loop.
//!
//! One run is: hand the image's function bodies to the engine as a code map,
//! let the engine's runtime enter the unit at the requested symbol, and read
//! back what the chain left. The runtime translates a call target when it first
//! executes and caches it, so a body the chain never reaches is never translated
//! and a body the engine refuses costs only the call that reaches it.
//!
//! A block that leaves early leaves a fault code and no address, so a guest
//! fault is located by running the same unit again through the interpreter on a
//! fresh address space, and an exception instruction is located by matching its
//! encoding against the emulator's own bodies. The emulator reports what it
//! located and says so plainly when it could not locate it; it never guesses.

use std::fmt;
use std::sync::Arc;

use translation_core::arm64::ExceptionKind;
use translation_core::{
    CodeMap, GuestContext, InterpreterBackend, ReferenceInterpreter, TranslationError,
    TranslationRuntime, TranslationUnit, UnitBody, MAX_EXECUTION_STEPS,
};

use crate::elf::{FunctionBody, Image};
use crate::error::MaabarError;
use crate::report::{Exception, Refusal};
use crate::space::AddressSpace;
use crate::state::GuestState;

/// Fault code the engine stores for `SVC #imm`.
///
/// The engine names these constants internally and exports only the memory and
/// step-budget ones, so the emulator mirrors the numbers here. The tests
/// `an_exit_status_comes_from_a_supervisor_call`, `a_breakpoint_is_reported`
/// and `a_halt_is_reported` measure them against a running block, which is what
/// keeps the mirror honest.
pub const EXCEPTION_FAULT: u64 = 4;
/// See [`EXCEPTION_FAULT`]: the code for `BRK #imm`.
pub const BREAKPOINT_FAULT: u64 = 5;
/// See [`EXCEPTION_FAULT`]: the code for `HLT #imm`.
pub const HALT_FAULT: u64 = 6;

/// How a run left the translated code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The chain ran to its end.
    None,
    /// A guest memory access or branch target was outside the address space.
    GuestFault,
    /// The chain exhausted the step budget.
    StepBudget,
    /// The guest executed `SVC #imm` and the engine surfaced it.
    SupervisorCall,
    /// The guest executed `BRK #imm`.
    Breakpoint,
    /// The guest executed `HLT #imm`.
    Halt,
    /// A call target could not be translated: the engine refused it, or the
    /// address is outside every region the map holds.
    CallTarget,
    /// The engine stored a fault code this emulator does not know.
    Unknown(u64),
}

impl Fault {
    fn from_code(code: u64) -> Self {
        match code {
            0 => Self::None,
            translation_core::GUEST_MEMORY_FAULT => Self::GuestFault,
            translation_core::STEP_BUDGET_FAULT => Self::StepBudget,
            translation_core::CALL_TARGET_FAULT => Self::CallTarget,
            EXCEPTION_FAULT => Self::SupervisorCall,
            BREAKPOINT_FAULT => Self::Breakpoint,
            HALT_FAULT => Self::Halt,
            other => Self::Unknown(other),
        }
    }
}

/// A guest memory fault the emulator could put an address on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestFault {
    /// Guest address of the access that faulted.
    pub address: u64,
    /// Width of the access in bytes.
    pub width: usize,
}

impl fmt::Display for GuestFault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "guest fault at 0x{:x}, {} byte(s)",
            self.address, self.width
        )
    }
}

/// The result of one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Symbol the run was entered at.
    pub entry: String,
    /// Guest address of that symbol.
    pub entry_address: u64,
    /// Bodies the code map carried, by symbol.
    pub bodies: Vec<String>,
    /// Guest `X0` on exit.
    pub x0: u64,
    /// Guest state on exit.
    pub state: GuestState,
    /// How the run left.
    pub fault: Fault,
    /// Where a guest fault happened, when the interpreter reproduced it.
    pub guest_fault: Option<GuestFault>,
    /// The exception instruction the run stopped on, when it stopped on one.
    pub exception: Option<Exception>,
    /// The status a guest asked for with `exit` or `exit_group`.
    pub exit: Option<u8>,
    /// How many call targets the runtime translated, which is a cache miss
    /// count: a second run of the same image translates nothing new.
    pub translations: usize,
}

/// Run an image, entered at `entry_symbol` or at the image's own entry point.
///
/// # Errors
///
/// Returns [`MaabarError`] when the image cannot be mapped, the entry symbol is
/// missing, a body cannot go into the code map, a call target is refused by the
/// engine, or the guest asks for a supervisor call the emulator does not answer.
pub fn run_image(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
) -> Result<Run, MaabarError> {
    run_image_with_slots(image, entry_symbol, arguments, &[])
}

/// Run an image with the code map's slots filled in.
///
/// A slot is an address whose contents the engine resolves statically: a
/// `ldr` through a page address computed by `adrp` and `add`, followed by a
/// branch through the register it loaded, is how a PLT stub calls a function it
/// does not name. The engine reads the target from the map rather than from
/// guest memory, so a loader that fills the slot in the map is what makes that
/// call resolve. Without it the call is refused, because a target that arrives
/// in a register at run time is not something the engine resolves.
///
/// # Errors
///
/// As [`run_image`].
pub fn run_image_with_slots(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    slots: &[(u64, u64)],
) -> Result<Run, MaabarError> {
    let bodies = image.function_bodies()?;
    if bodies.is_empty() {
        return Err(MaabarError::NoFunctionBodies);
    }
    let entry_address = match entry_symbol {
        Some(name) => image
            .symbol_address(name)
            .ok_or_else(|| MaabarError::NoSuchSymbol {
                name: name.to_owned(),
            })?,
        None => image.entry,
    };
    let entry = bodies
        .iter()
        .find(|body| body.address == entry_address)
        .map(|body| body.name.clone())
        .unwrap_or_else(|| format!("0x{entry_address:x}"));

    let mut space = AddressSpace::from_image(image)?;
    let mut map = CodeMap::new();
    for body in &bodies {
        map.insert(body.address, body.bytes.clone())
            .map_err(|error| MaabarError::CodeMap {
                address: body.address,
                error,
            })?;
    }
    let mut map = map;
    for (address, target) in slots {
        map.insert_slot(*address, *target);
    }
    let runtime = TranslationRuntime::new(map);
    let thread_pointer = space.layout().tls.map_or(0, |tls| tls.thread_pointer);
    let mut registers = [0u64; 31];
    registers[..arguments.len()].copy_from_slice(&arguments);
    let mut context = GuestContext {
        registers,
        sp: space.stack_pointer(),
        flags: 0,
        fault: 0,
        memory: space.memory_mut(),
        steps: MAX_EXECUTION_STEPS as u64,
        thread_pointer,
        exception: 0,
    };
    runtime.call(entry_address, &mut context);
    // The guest's X0, not the runtime's return value: a chain that leaves on a
    // fault returns zero there, while the guest's own register still holds what
    // it had when the instruction stopped it.
    let x0 = context.registers[0];
    let state = GuestState {
        registers: context.registers,
        sp: context.sp,
        flags: context.flags,
        thread_pointer: context.thread_pointer,
    };
    let fault = Fault::from_code(context.fault);
    let body_names: Vec<String> = bodies.iter().map(|body| body.name.clone()).collect();
    let translations = runtime.translations();

    let (guest_fault, exception, exit) = match fault {
        Fault::GuestFault => (
            localise(image, entry_address, arguments, MAX_EXECUTION_STEPS),
            None,
            None,
        ),
        Fault::SupervisorCall | Fault::Breakpoint | Fault::Halt => {
            let kind = exception_kind(fault).expect("the three exception faults");
            let exception = attribute_exception(&bodies, kind, context.exception as u16);
            let exit = dispatch(&exception, &state)?;
            (None, Some(exception), exit)
        }
        Fault::CallTarget => {
            let error = runtime
                .refusal()
                .unwrap_or(TranslationError::CallTargetOutsideImage { target: 0 });
            return Err(match &error {
                TranslationError::UnsupportedInstruction { .. }
                | TranslationError::UnsupportedRegister { .. }
                | TranslationError::IndirectCall { .. } => {
                    let refusal = attribute(&bodies, &error);
                    MaabarError::Refused {
                        symbol: refusal.symbol.clone(),
                        guest_address: refusal.guest_address(),
                        error,
                    }
                }
                _ => MaabarError::Engine(error),
            });
        }
        Fault::None | Fault::StepBudget | Fault::Unknown(_) => (None, None, None),
    };

    Ok(Run {
        entry,
        entry_address,
        bodies: body_names,
        x0,
        state,
        fault,
        guest_fault,
        exception,
        exit,
        translations,
    })
}

/// The exception kind a fault code names, if it names one.
fn exception_kind(fault: Fault) -> Option<ExceptionKind> {
    match fault {
        Fault::SupervisorCall => Some(ExceptionKind::SupervisorCall),
        Fault::Breakpoint => Some(ExceptionKind::Breakpoint),
        Fault::Halt => Some(ExceptionKind::Halt),
        _ => None,
    }
}

/// Answer a supervisor call, or refuse it by number.
///
/// The engine answers nothing: it surfaces the request and leaves the guest
/// register file as it stood, so the emulator decides what a call means. Two
/// calls are implemented, and they are the two that do not need the guest to
/// continue afterwards: `exit` (93) and `exit_group` (94), both of which end the
/// run with the status in `X0`.
///
/// Every other call needs the address of the instruction after the `svc`, and
/// the engine does not report it, so the emulator refuses the call by number
/// instead of guessing where to resume. `docs/ENGINE-FINDINGS.md` records the
/// gap.
fn dispatch(exception: &Exception, state: &GuestState) -> Result<Option<u8>, MaabarError> {
    if exception.kind != ExceptionKind::SupervisorCall {
        return Ok(None);
    }
    let number = state.registers[8];
    match number {
        93 | 94 => Ok(Some((state.registers[0] & 0xff) as u8)),
        _ => Err(MaabarError::UnimplementedSyscall {
            number,
            site: match (&exception.symbol, exception.address) {
                (Some(symbol), Some(address)) => format!("{symbol} (0x{address:x})"),
                (Some(symbol), None) => format!("{symbol}, address not unique"),
                _ => "a body the emulator could not attribute".to_owned(),
            },
        }),
    }
}

/// Attribute an exception instruction to a body by matching its encoding.
///
/// The engine reports the kind and the immediate but not the address, so the
/// emulator builds the word the instruction must be and looks for it in its own
/// bodies. One match is the answer; several are reported as candidates, because
/// picking the first would be a guess.
fn attribute_exception(bodies: &[FunctionBody], kind: ExceptionKind, immediate: u16) -> Exception {
    let word = Exception {
        kind,
        immediate,
        symbol: None,
        address: None,
        candidates: Vec::new(),
    }
    .word();
    let matches: Vec<(&FunctionBody, usize)> = bodies
        .iter()
        .flat_map(|body| {
            body.bytes
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(_, chunk)| u32::from_le_bytes(**chunk) == word)
                .map(move |(index, _)| (body, index * 4))
        })
        .collect();
    let (symbol, address) = match matches.as_slice() {
        [(body, offset)] => (Some(body.name.clone()), Some(body.address + *offset as u64)),
        _ => (matches.first().map(|(body, _)| body.name.clone()), None),
    };
    Exception {
        kind,
        immediate,
        symbol,
        address,
        candidates: matches
            .iter()
            .map(|(body, _)| body.name.clone())
            .collect(),
    }
}

/// Name the body a refused word, register or indirect call belongs to.
///
/// The engine's refusal carries a body-relative offset and no body identity, so
/// the emulator matches it back against its own bodies: by word and offset for
/// an unsupported instruction, by offset alone for a register or a call through
/// one. One match is the answer; several are reported as candidates rather than
/// resolved by picking the first.
fn attribute(bodies: &[FunctionBody], error: &TranslationError) -> Refusal {
    let (word, offset, register) = match error {
        TranslationError::UnsupportedInstruction { word, offset } => (Some(*word), *offset, None),
        TranslationError::UnsupportedRegister { register, offset } => {
            (None, *offset, Some(*register))
        }
        TranslationError::IndirectCall {
            register, offset, ..
        } => (None, *offset, Some(*register)),
        _ => (None, 0, None),
    };
    let matches: Vec<&FunctionBody> = bodies
        .iter()
        .filter(|body| {
            let Some(bytes) = body.bytes.get(offset..offset + 4) else {
                return false;
            };
            match word {
                Some(word) => u32::from_le_bytes(bytes.try_into().expect("4 bytes")) == word,
                None => true,
            }
        })
        .collect();
    let (symbol, address, word) = match matches.first() {
        Some(body) => (
            body.name.clone(),
            body.address,
            u32::from_le_bytes(
                body.bytes[offset..offset + 4]
                    .try_into()
                    .expect("4 bytes matched above"),
            ),
        ),
        None => (format!("<unknown body at +{offset}>"), 0, 0),
    };
    Refusal {
        symbol,
        address,
        word,
        register,
        offset,
        candidates: matches.iter().map(|body| body.name.clone()).collect(),
    }
}

/// Find the guest address of a fault the translated block reported without one.
///
/// The engine's guest-fault code carries no address, so the emulator runs the
/// same unit through the reference interpreter on a fresh address space and
/// takes the address from the interpreter's own error. `None` means the
/// interpreter did not reproduce a memory fault, and the emulator reports the
/// fault without an address rather than inventing one.
fn localise(
    image: &Image,
    entry_address: u64,
    arguments: [u64; 6],
    step_budget: usize,
) -> Option<GuestFault> {
    let bodies = image.function_bodies().ok()?;
    let unit_bodies: Vec<UnitBody<'_>> = bodies
        .iter()
        .map(|body| UnitBody {
            address: body.address,
            code: body.bytes.as_slice(),
        })
        .collect();
    let unit = TranslationUnit::new(&unit_bodies, entry_address);
    let interpreted = InterpreterBackend::new().translate_unit(&unit).ok()?;
    let plan: Arc<ReferenceInterpreter> = Arc::clone(interpreted.execution_plan()?);
    let mut space = AddressSpace::from_image(image).ok()?;
    match plan.execute_with_state(arguments, space.memory_mut(), step_budget) {
        Err(TranslationError::MemoryOutOfBounds { address, width }) => {
            Some(GuestFault { address, width })
        }
        _ => None,
    }
}
