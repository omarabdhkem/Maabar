//! The execution loop.
//!
//! One run is: take the image's function bodies, hand them to the engine as one
//! translation unit entered at the requested symbol, translate the unit, and
//! call it. When the engine refuses a word, the emulator names the symbol and
//! the offset, then asks the interpreter backend for the same unit and runs
//! that instead. Both paths are compared on the guest `X0` they leave.

use std::sync::Arc;

use translation_core::{
    ExecutableCode, InterpreterBackend, ReferenceInterpreter, TranslationError, TranslationUnit,
    TranslatorBackend, UnitBody, MAX_EXECUTION_STEPS,
};

use crate::elf::{FunctionBody, Image};
use crate::entry::{call_translated, Fault};
use crate::error::MaabarError;
use crate::report::Refusal;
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
/// missing, the engine refuses for a reason other than an unsupported word, or
/// execution fails.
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
            let state = GuestState::at_entry(space.stack_pointer(), arguments);
            let run = call_translated(&executable, &state, space.memory_mut());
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
            })
        }
        Err(TranslationError::UnsupportedInstruction { word, offset }) => {
            let refusal = attribute(&bodies, word, offset);
            let interpreted = InterpreterBackend::new().translate_unit(&unit)?;
            let Some(plan) = interpreted.execution_plan() else {
                return Err(MaabarError::WrongRepresentation { kind: "native" });
            };
            let plan: Arc<ReferenceInterpreter> = Arc::clone(plan);
            let state = plan.execute_with_state(arguments, space.memory_mut(), step_budget)?;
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
            })
        }
        Err(error) => Err(MaabarError::Engine(error)),
    }
}

/// Name the body a refused word belongs to.
///
/// The engine's refusal carries a body-relative offset and no body identity, so
/// the emulator matches the word back against its own bodies. One match is the
/// answer; several matches are reported as candidates rather than resolved by
/// picking the first.
fn attribute(bodies: &[FunctionBody], word: u32, offset: usize) -> Refusal {
    let matches: Vec<&FunctionBody> = bodies
        .iter()
        .filter(|body| {
            body.bytes
                .get(offset..offset + 4)
                .is_some_and(|bytes| u32::from_le_bytes(bytes.try_into().expect("4 bytes")) == word)
        })
        .collect();
    let (symbol, address) = match matches.first() {
        Some(body) => (body.name.clone(), body.address),
        None => (format!("<unknown body at +{offset}>"), 0),
    };
    Refusal {
        symbol,
        address,
        word,
        offset,
        candidates: matches.iter().map(|body| body.name.clone()).collect(),
    }
}
