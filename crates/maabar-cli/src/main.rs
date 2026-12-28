//! Run one AArch64 ELF through the emulator.

use std::process::ExitCode;

use maabar_core::{
    run_image, AddressSpace, Fault, Image, MaabarError, RegionKind,
};

const USAGE: &str = "\
usage: maabar <image.elf> [--entry SYMBOL] [--arg N | --arg-symbol SYMBOL | --arg-tls]... [--layout]

Runs the image's function bodies as one translation unit through the engine.
With no --entry, the image's own entry point is used. --arg, --arg-symbol and
--arg-tls fill X0..X5 in the order they appear, up to six: --arg-symbol resolves
a name from the image's own symbol table and --arg-tls the initial thread's
thread pointer, the way a loader hands a guest an address.
--layout prints the address space the image produces and does not run it.";

enum Argument {
    Value(u64),
    Symbol(String),
    ThreadPointer,
}

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let mut image_path = None;
    let mut entry = None;
    let mut layout = false;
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
            "--arg-tls" => {
                if pending.len() == 6 {
                    return fail("at most six arguments fit in X0..X5");
                }
                pending.push(Argument::ThreadPointer);
            }
            "--layout" => layout = true,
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
    if layout {
        return match print_layout(&image) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => fail(&format!("{error}")),
        };
    }
    let mut registers = [0u64; 6];
    let mut thread_pointer = None;
    for (index, argument) in pending.into_iter().enumerate() {
        registers[index] = match argument {
            Argument::Value(value) => value,
            Argument::Symbol(name) => match image.symbol_address(&name) {
                Some(address) => address,
                None => return fail(&format!("no symbol named `{name}` in the image")),
            },
            Argument::ThreadPointer => match thread_pointer {
                Some(pointer) => pointer,
                None => match AddressSpace::from_image(&image) {
                    Ok(space) => match space.layout().tls {
                        Some(tls) => {
                            thread_pointer = Some(tls.thread_pointer);
                            tls.thread_pointer
                        }
                        None => return fail("the image declares no thread-local storage"),
                    },
                    Err(error) => return fail(&format!("{error}")),
                },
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
    if let Some(exception) = &run.exception {
        println!("exception: {exception}");
    }
    if let Some(fault) = run.guest_fault {
        println!("{fault}");
    } else if run.fault == Fault::GuestFault {
        println!("guest fault, address not located");
    }
    println!("x0 = {}", run.x0);
    match run.exit {
        Some(status) => {
            println!("exit {status}");
            ExitCode::from(status)
        }
        None => ExitCode::SUCCESS,
    }
}

fn print_layout(image: &Image) -> Result<(), MaabarError> {
    let space = AddressSpace::from_image(image)?;
    let layout = space.layout();
    println!("entry 0x{:x}", layout.entry);
    for region in &layout.regions {
        match region.kind {
            RegionKind::Image => println!(
                "  image 0x{:08x}..0x{:08x} {} {:>6} byte(s), segment(s) {}",
                region.base,
                region.end(),
                region.permissions(),
                region.size,
                region
                    .segments
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            RegionKind::ThreadLocal => println!(
                "  tls   0x{:08x}..0x{:08x} {} {:>6} byte(s), thread pointer 0x{:x}",
                region.base,
                region.end(),
                region.permissions(),
                region.size,
                layout.tls.map_or(0, |tls| tls.thread_pointer)
            ),
            RegionKind::Stack => println!(
                "  stack 0x{:08x}..0x{:08x} {} {:>6} byte(s), sp 0x{:x}",
                region.base,
                region.end(),
                region.permissions(),
                region.size,
                layout.stack_top
            ),
        }
    }
    println!(
        "  guard 0x{:08x}..0x{:08x} unmapped",
        layout.guard_base,
        layout.guard_base + layout.guard_size
    );
    if layout.merged > 0 {
        println!(
            "  {} segment(s) overlapped an earlier segment and were merged into it",
            layout.merged
        );
    }
    Ok(())
}

fn fail(message: &str) -> ExitCode {
    eprintln!("maabar: {message}");
    ExitCode::FAILURE
}
