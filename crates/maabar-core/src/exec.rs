//! The execution loop.
//!
//! One run is: take the image's function bodies, hand them to the engine as one
//! translation unit entered at the requested symbol, translate the unit, and
//! call it. When the engine refuses a word or a register, the emulator names the
//! symbol and the offset, then asks the interpreter backend for the same unit
//! and runs that instead. Both paths are compared on the guest `X0` they leave.
//!
//! A translated block that faults leaves a fault code and no address, so a guest
//! fault is located by running the same unit again through the interpreter on a
//! fresh address space and taking the address from its error. The emulator
//! reports a located fault with its address and a fault it could not reproduce
//! without one; it never guesses.

use std::fmt;
use std::sync::Arc;

use translation_core::arm64::ExceptionKind;
use translation_core::{
    ExecutableCode, InterpreterBackend, ReferenceInterpreter, TranslationError, TranslationUnit,
    TranslatorBackend, UnitBody, MAX_EXECUTION_STEPS,
};

use crate::elf::{FunctionBody, Image};
use crate::entry::{call_translated, Fault};
use crate::error::MaabarError;
use crate::report::{Exception, Refusal};
use crate::space::AddressSpace;
use crate::state::GuestState;

/// Which engine backend produced the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// The translator lowered the unit to x86_64 and the emulator called it.
    Translator,
    /// The engine's bounded reference interpreter executed the unit.
    Interpreter,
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
    /// Bodies that made up the unit, by symbol.
    pub bodies: Vec<String>,
    /// Which backend ran it.
    pub backend: Backend,
    /// Guest `X0` on exit.
    pub x0: u64,
    /// Guest state on exit.
    pub state: GuestState,
    /// How the run left, for the translated path; [`Fault::None`] for the
    /// interpreter, which returns an error instead of a fault code.
    pub fault: Fault,
    /// The refusal that sent the run to the interpreter, if any.
    pub refusal: Option<Refusal>,
    /// Size of the translated x86_64 block, when one was produced.
    pub block_bytes: usize,
    /// Where a translated guest fault happened, when the interpreter reproduced
    /// it. `None` when the run did not fault, or when the fault could not be
    /// located.
    pub guest_fault: Option<GuestFault>,
    /// The exception instruction the run stopped on, when it stopped on one.
    pub exception: Option<Exception>,
    /// The status a guest asked for with `exit` or `exit_group`.
    pub exit: Option<u8>,
}

impl Run {
    /// Whether the interpreter ran this unit because the translator refused it.
    #[must_use]
    pub fn fell_back(&self) -> bool {
        self.refusal.is_some()
    }
}

/// Run an image, entered at `entry_symbol` or at the image's own entry point.
///
/// # Errors
///
/// Returns [`MaabarError`] when the image cannot be mapped, the entry symbol is
/// missing, both engine backends refuse the same body, or execution fails.
pub fn run_image(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
) -> Result<Run, MaabarError> {
    run_image_with_budget(image, entry_symbol, arguments, MAX_EXECUTION_STEPS)
}

/// Run an image with an explicit interpreter step budget.
///
/// # Errors
///
/// As [`run_image`].
pub fn run_image_with_budget(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    step_budget: usize,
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
    let unit_bodies: Vec<UnitBody<'_>> = bodies
        .iter()
        .map(|body| UnitBody {
            address: body.address,
            code: body.bytes.as_slice(),
        })
        .collect();
    let unit = TranslationUnit::new(&unit_bodies, entry_address);
    let body_names: Vec<String> = bodies.iter().map(|body| body.name.clone()).collect();

    match TranslatorBackend::new().translate_unit(&unit) {
        Ok(block) => {
            let Some(code) = block.code() else {
                return Err(MaabarError::WrongRepresentation {
                    kind: "interpreted",
                });
            };
            let executable = ExecutableCode::from_code(code)?;
            let state = GuestState::at_entry(space.stack_pointer(), arguments)
                .with_thread_pointer(thread_pointer(&space));
            let run = call_translated(&executable, &state, space.memory_mut());
            let guest_fault = match run.fault {
                Fault::GuestFault => localise(image, entry_address, arguments, step_budget),
                Fault::None
                | Fault::StepBudget
                | Fault::SupervisorCall
                | Fault::Breakpoint
                | Fault::Halt
                | Fault::Unknown(_) => None,
            };
            let (exception, exit) = match exception_kind(run.fault) {
                Some(kind) => {
                    let exception = attribute_exception(&bodies, kind, run.exception as u16);
                    let exit = dispatch(&exception, &run.state)?;
                    (Some(exception), exit)
                }
                None => (None, None),
            };
            Ok(Run {
                entry,
                entry_address,
                bodies: body_names,
                backend: Backend::Translator,
                x0: run.x0,
                state: run.state,
                fault: run.fault,
                refusal: None,
                block_bytes: code.len(),
                guest_fault,
                exception,
                exit,
            })
        }
        Err(error @ (TranslationError::UnsupportedInstruction { .. }
        | TranslationError::UnsupportedRegister { .. })) => {
            let refusal = attribute(&bodies, &error);
            let interpreted = InterpreterBackend::new().translate_unit(&unit);
            let interpreted = match interpreted {
                Ok(interpreted) => interpreted,
                Err(second) => {
                    return Err(MaabarError::Refused {
                        symbol: refusal.symbol.clone(),
                        guest_address: refusal.guest_address(),
                        error: second,
                    });
                }
            };
            let Some(plan) = interpreted.execution_plan() else {
                return Err(MaabarError::WrongRepresentation { kind: "native" });
            };
            let plan: Arc<ReferenceInterpreter> = Arc::clone(plan);
            let state = match plan.execute_with_state(arguments, space.memory_mut(), step_budget) {
                Ok(state) => state,
                Err(TranslationError::MemoryOutOfBounds { address, width }) => {
                    return Err(MaabarError::GuestMemoryFault { address, width });
                }
                Err(TranslationError::GuestException { kind, immediate }) => {
                    let exception = attribute_exception(&bodies, kind, immediate);
                    let exit = dispatch(&exception, &GuestState::at_entry(0, arguments))?;
                    return Ok(Run {
                        entry,
                        entry_address,
                        bodies: body_names,
                        backend: Backend::Interpreter,
                        x0: 0,
                        state: GuestState::at_entry(space.stack_pointer(), arguments)
                            .with_thread_pointer(thread_pointer(&space)),
                        fault: Fault::None,
                        refusal: Some(refusal),
                        block_bytes: 0,
                        guest_fault: None,
                        exception: Some(exception),
                        exit,
                    });
                }
                Err(error) => return Err(MaabarError::Engine(error)),
            };
            Ok(Run {
                entry,
                entry_address,
                bodies: body_names,
                backend: Backend::Interpreter,
                x0: state.result,
                state: GuestState::from_execution_state(state),
                fault: Fault::None,
                refusal: Some(refusal),
                block_bytes: 0,
                guest_fault: None,
                exception: None,
                exit: None,
            })
        }
        Err(error) => Err(MaabarError::Engine(error)),
    }
}

/// The initial thread's `TPIDR_EL0`, which is the thread-local block's end.
fn thread_pointer(space: &AddressSpace) -> u64 {
    space.layout().tls.map_or(0, |tls| tls.thread_pointer)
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
        // exit and exit_group: the status is the low byte of X0, as the kernel
        // takes it, and the run ends here.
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
fn attribute_exception(
    bodies: &[FunctionBody],
    kind: ExceptionKind,
    immediate: u16,
) -> Exception {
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
        _ => (
            matches.first().map(|(body, _)| body.name.clone()),
            None,
        ),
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

/// Name the body a refused word or register belongs to.
///
/// The engine's refusal carries a body-relative offset and no body identity, so
/// the emulator matches it back against its own bodies: by word and offset for
/// an unsupported instruction, by offset alone for an unsupported register. One
/// match is the answer; several matches are reported as candidates rather than
/// resolved by picking the first.
fn attribute(bodies: &[FunctionBody], error: &TranslationError) -> Refusal {
    let (word, offset, register) = match error {
        TranslationError::UnsupportedInstruction { word, offset } => (Some(*word), *offset, None),
        TranslationError::UnsupportedRegister { register, offset } => (None, *offset, Some(*register)),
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
