//! Run one AArch64 ELF through the emulator.

use std::process::ExitCode;

use maabar_core::{run_image, Image};

const USAGE: &str = "\
usage: maabar <image.elf> [--entry SYMBOL] [--arg N | --arg-symbol SYMBOL]...

Runs the image's function bodies as one translation unit through the engine.
With no --entry, the image's own entry point is used. --arg and --arg-symbol
fill X0..X5 in the order they appear, up to six: --arg-symbol resolves a name
from the image's own symbol table, the way a loader hands a guest an address.";

enum Argument {
    Value(u64),
    Symbol(String),
}

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let mut image_path = None;
    let mut entry = None;
    let mut pending: Vec<Argument> = Vec::new();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--entry" => match arguments.next() {
                Some(symbol) => entry = Some(symbol),
                None => return fail("--entry needs a symbol name"),
            },
            "--arg" => {
                if pending.len() == 6 {
                    return fail("at most six arguments fit in X0..X5");
                }
                let Some(value) = arguments.next() else {
                    return fail("--arg needs a number");
                };
                match value.parse::<u64>() {
                    Ok(value) => pending.push(Argument::Value(value)),
                    Err(_) => return fail(&format!("`{value}` is not a number")),
                }
            }
            "--arg-symbol" => {
                if pending.len() == 6 {
                    return fail("at most six arguments fit in X0..X5");
                }
                match arguments.next() {
                    Some(symbol) => pending.push(Argument::Symbol(symbol)),
                    None => return fail("--arg-symbol needs a symbol name"),
                }
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other if image_path.is_none() => image_path = Some(other.to_owned()),
            other => return fail(&format!("unexpected argument `{other}`")),
        }
    }
    let Some(image_path) = image_path else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let bytes = match std::fs::read(&image_path) {
        Ok(bytes) => bytes,
        Err(error) => return fail(&format!("{image_path}: {error}")),
    };
    let image = match Image::parse(&bytes) {
        Ok(image) => image,
        Err(error) => return fail(&format!("{image_path}: {error}")),
    };
    let mut registers = [0u64; 6];
    for (index, argument) in pending.into_iter().enumerate() {
        registers[index] = match argument {
            Argument::Value(value) => value,
            Argument::Symbol(name) => match image.symbol_address(&name) {
                Some(address) => address,
                None => return fail(&format!("no symbol named `{name}` in the image")),
            },
        };
    }
    let run = match run_image(&image, entry.as_deref(), registers) {
        Ok(run) => run,
        Err(error) => return fail(&format!("{error}")),
    };
    println!(
        "entry {} at 0x{:x}, unit of {} bodies: {}",
        run.entry,
        run.entry_address,
        run.bodies.len(),
        run.bodies.join(", ")
    );
    if let Some(refusal) = &run.refusal {
        println!("refused: {refusal}");
        if refusal.is_ambiguous() {
            println!("  ambiguous: also in {}", refusal.candidates.join(", "));
        }
    }
    match run.backend {
        maabar_core::Backend::Translator => {
            println!(
                "backend translator, {} bytes of x86_64, fault {:?}",
                run.block_bytes, run.fault
            );
        }
        maabar_core::Backend::Interpreter => println!("backend interpreter"),
    }
    println!("x0 = {}", run.x0);
    ExitCode::SUCCESS
}

fn fail(message: &str) -> ExitCode {
    eprintln!("maabar: {message}");
    ExitCode::FAILURE
}
