//! Run one AArch64 ELF through the emulator.

use std::process::ExitCode;

use maabar_core::{
    AddressSpace, Fault, Image, MaabarError, Permissions, RegionKind, interpret_image,
    run_image_watching_with_argv, run_image_with_step_ceiling,
};

const USAGE: &str = "\
usage: maabar <image.elf> [--entry SYMBOL] [--arg N | --arg-symbol SYMBOL | --arg-tls]...
              [--slot SLOT=SYMBOL]... [--root DIR] [--no-network] [--layout] [--stats]
              [--guest-output] [--arg-string VALUE]... [--trace N]
              [--peek ADDRESS]...

Runs the image's function bodies as one translation unit through the engine.
With no --entry, the image's own entry point is used. --arg, --arg-symbol and
--arg-tls fill X0..X5 in the order they appear, up to six: --arg-symbol resolves
a name from the image's own symbol table and --arg-tls the initial thread's
thread pointer, the way a loader hands a guest an address.
--slot fills a slot in the code map: the address of the object named on the left
holds the address of the symbol on the right, which is what makes a PLT-shaped
call resolve. --layout prints the address space the image produces and does not
run it. --arg-string gives the guest a word of its own argument vector, in order:
the first becomes argv[0], the rest follow, and no --arg-string leaves the
emulator's default of one word naming itself. --guest-output writes the guest's
own stdout and stderr to the host's streams
after the summary, so what the program said is quoted rather than counted.
--stats prints one line of counts for the run - bodies in the code map,
targets translated, times the emulator entered the engine, supervisor calls
answered, guest steps - and leaves the rest of the report as it is. --trace keeps the
last N body entries the engine made and prints them oldest first; it records entries
into translated units, not guest calls. --peek reads eight bytes of guest memory at an
address when the run ends, which is the only way to see what a store left behind.
--interpret runs the image through the reference interpreter alone and reports
where it stops; the interpreter has no supervisor-call layer, so it stops at the
image's first svc.
--diverge replays the last body the run entered on both the translated path and
the reference interpreter and reports the first instruction where they differ.
It is the *last* body only, replayed for up to 512 instructions, so it says
nothing about anything that ran earlier in the run: a defect inside a library
body is long past by the time the run ends, and no setting of this flag will
find it. Read a clean --diverge as 'the tail agreed', never as 'the run agreed'.
--root gives the guest a directory: an openat of a path under it opens the host
file, O_DIRECTORY opens a listing for getdents64, and a path that would leave the
root - through .., or through a link - is refused by name. Without --root the
guest has no files at all: its three streams and /dev/null, and a refusal for
everything else.";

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
    let mut stats = false;
    // The guest's own bytes, written to the host's streams at the end of the run.
    // Without it a run that printed nothing and a run whose output went nowhere
    // look the same, which is how 101 bytes of busybox's stderr were reported as
    // a count and then guessed at.
    let mut guest_output = false;
    // The argument vector the guest starts with. Without it a program that
    // dispatches on its own name cannot be exercised at all: busybox with no
    // arguments is busybox being told nothing.
    let mut guest_argv: Vec<Vec<u8>> = Vec::new();
    let mut trace = None;
    let mut watch: Option<u8> = None;
    let mut diverge = false;
    let mut network = true;
    let mut interpret = false;
    let mut peeks: Vec<u64> = Vec::new();
    let mut pending: Vec<Argument> = Vec::new();
    let mut slot_names: Vec<(String, String)> = Vec::new();
    let mut root: Option<std::path::PathBuf> = None;
    // A ceiling on the steps a run may take, off unless asked for. It is not on by
    // default because a legitimate run's length is not something this command can
    // bound: busybox starting up is millions of steps and a program that reads a big
    // file is more. A ceiling that guessed would truncate a real run and report it as
    // a stop, which is the failure this option exists to avoid.
    let mut max_steps: Option<usize> = None;
    // A wall-clock bound for a hand run. A run that never returns has no stop reason at
    // all, so the only thing that can be said about it is where it was when the clock ran
    // out; this is the flag that makes that a report instead of a kill.
    let mut max_seconds: Option<u64> = None;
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
            "--slot" => match arguments.next() {
                Some(pair) => match pair.split_once('=') {
                    Some((slot, target)) if !slot.is_empty() && !target.is_empty() => {
                        slot_names.push((slot.to_owned(), target.to_owned()));
                    }
                    _ => return fail(&format!("`{pair}` is not SLOT=SYMBOL")),
                },
                None => return fail("--slot needs SLOT=SYMBOL"),
            },
            "--peek" => match arguments.next() {
                Some(value) => match u64::from_str_radix(value.trim_start_matches("0x"), 16) {
                    Ok(address) => peeks.push(address),
                    Err(_) => return fail(&format!("`{value}` is not an address")),
                },
                None => return fail("--peek needs an address"),
            },
            "--root" => match arguments.next() {
                Some(directory) => root = Some(std::path::PathBuf::from(directory)),
                None => return fail("--root needs a directory"),
            },
            "--diverge" => diverge = true,
            "--no-network" => network = false,
            "--interpret" => interpret = true,
            "--watch" => match arguments.next() {
                Some(value) => match value.parse::<u8>() {
                    Ok(register) if register < 32 => watch = Some(register),
                    _ => return fail(&format!("`{value}` is not a guest register 0..31")),
                },
                None => return fail("--watch needs a register number"),
            },
            "--layout" => layout = true,
            "--stats" => stats = true,
            "--guest-output" => guest_output = true,
            "--max-seconds" => match arguments.next() {
                Some(value) => match value.parse::<u64>() {
                    Ok(seconds) => max_seconds = Some(seconds),
                    Err(_) => return fail("--max-seconds needs a whole number of seconds"),
                },
                None => return fail("--max-seconds needs a number of seconds"),
            },
            "--max-steps" => match arguments.next() {
                Some(value) => match value.parse::<usize>() {
                    Ok(steps) if steps > 0 => max_steps = Some(steps),
                    _ => return fail(&format!("`{value}` is not a positive number of steps")),
                },
                None => return fail("--max-steps needs a number of steps"),
            },
            "--arg-string" => match arguments.next() {
                Some(value) => guest_argv.push(value.into_bytes()),
                None => {
                    eprintln!("--arg-string needs a value");
                    return ExitCode::from(2);
                }
            },
            "--trace" => match arguments.next() {
                Some(value) => match value.parse::<usize>() {
                    Ok(capacity) if capacity > 0 => trace = Some(capacity),
                    _ => return fail(&format!("`{value}` is not a positive number of entries")),
                },
                None => return fail("--trace needs a number of entries"),
            },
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
        return match print_layout(&image, &guest_argv) {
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
    let mut slots = Vec::with_capacity(slot_names.len());
    for (slot_name, target_name) in &slot_names {
        let Some(address) = image.symbol_address(slot_name) else {
            return fail(&format!("no symbol named `{slot_name}` in the image"));
        };
        let Some(target) = image.symbol_address(target_name) else {
            return fail(&format!("no symbol named `{target_name}` in the image"));
        };
        slots.push((address, target));
    }
    if interpret {
        let outcome = match interpret_image(&image, entry.as_deref(), registers) {
            Ok(outcome) => outcome,
            Err(error) => return fail(&error.to_string()),
        };
        eprintln!(
            "interpreted from 0x{:x}: stopped {} exception {:?} sp 0x{:x}",
            outcome.entry, outcome.stopped, outcome.exception, outcome.sp
        );
        for (index, value) in outcome.registers.iter().enumerate() {
            if *value != 0 {
                eprintln!("  x{index} = 0x{value:x}");
            }
        }
        return ExitCode::SUCCESS;
    }
    let permissions = if network {
        Permissions::network()
    } else {
        Permissions::none()
    };
    if let Some(seconds) = max_seconds {
        maabar_core::exec::set_deadline(Some(
            std::time::Instant::now() + std::time::Duration::from_secs(seconds),
        ));
    }
    let outcome = match max_steps {
        Some(ceiling) => run_image_with_step_ceiling(
            &image,
            entry.as_deref(),
            registers,
            &slots,
            trace,
            &peeks,
            root.as_deref(),
            permissions,
            &guest_argv,
            diverge,
            ceiling,
        ),
        None => run_image_watching_with_argv(
            &image,
            entry.as_deref(),
            registers,
            &slots,
            trace,
            &peeks,
            watch,
            diverge,
            root.as_deref(),
            permissions,
            &guest_argv,
        ),
    };
    let run = match outcome {
        Ok(run) => run,
        Err(error) => {
            // A stop must not hide what the guest wrote. The bytes ride on the
            // error because a run that ends here never produces a report, and a
            // stop that drops them reports a program that printed as one that
            // did not.
            if let MaabarError::UnimplementedSyscall { stdout, stderr, .. } = &error {
                use std::io::Write as _;
                if !stdout.is_empty() {
                    eprintln!(
                        "the guest wrote {} byte(s) to stdout before the stop",
                        stdout.len()
                    );
                    let _ = std::io::stdout().write_all(stdout);
                    let _ = std::io::stdout().flush();
                }
                if !stderr.is_empty() {
                    let _ = std::io::stderr().write_all(stderr);
                    let _ = std::io::stderr().flush();
                }
            }
            // A refused run still has a cost, and it is the one worth recording:
            // the counts are what the run got through before the engine stopped it.
            if stats
                && let MaabarError::Refused {
                    bodies,
                    translations,
                    engine_entries,
                    syscalls,
                    ..
                } = &error
            {
                eprintln!(
                    "bodies={bodies} translations={translations} entries={engine_entries} syscalls={syscalls}"
                );
            }
            // The same shape as the summary a finished run prints, so a refused run is
            // read the same way: what stopped it, where, and how far it got. Steps and
            // the guest's bytes used to read `unknown` here, because a refused run
            // never returned to report them; they are carried on the error now, and a
            // count is printed where the count is known.
            if let MaabarError::Refused {
                refusal,
                translations,
                engine_entries,
                syscalls,
                steps,
                out_bytes,
                err_bytes,
                ..
            } = &error
            {
                let word = refusal
                    .word
                    .map_or_else(|| "none".to_owned(), |word| format!("0x{word:08x}"));
                let guest = refusal.address.map_or_else(
                    || "none".to_owned(),
                    |address| format!("0x{:x}", address + refusal.offset as u64),
                );
                let symbol = refusal.symbol.as_deref().unwrap_or("unknown");
                if refusal.candidates.len() > 1 {
                    eprintln!(
                        "the word is in {} bodies: {}",
                        refusal.candidates.len(),
                        refusal.candidates.join(", ")
                    );
                }
                if let MaabarError::Refused {
                    syscall_numbers,
                    trace,
                    ..
                } = &error
                {
                    let calls: Vec<String> = syscall_numbers.iter().map(u64::to_string).collect();
                    eprintln!("syscalls answered: {}", calls.join(", "));
                    let bodies: Vec<String> =
                        trace.iter().map(|body| format!("0x{body:x}")).collect();
                    eprintln!("bodies entered: {}", bodies.join(", "));
                }
                // The engine names itself here too. This line is the one a
                // refusal is quoted from, so a run that stops on an
                // instruction is exactly the run whose provenance matters.
                eprintln!(
                    "{}",
                    refused_summary(
                        &word,
                        &guest,
                        symbol,
                        *steps,
                        *translations,
                        *engine_entries,
                        *syscalls,
                        *out_bytes,
                        *err_bytes,
                    )
                );
            }
            return fail(&format!("{error}"));
        }
    };
    // The guest's bytes go to the host's own streams and nothing else does, so
    // `maabar image > out` gives exactly what the guest wrote. Everything the
    // emulator says about the run goes to stderr.
    //
    // `--guest-output` writes the same bytes again after the summary instead,
    // and the two must not both run: a run that passed the flag wrote the
    // guest's `hi` twice, once here and once below, and the summary beside it
    // counted three bytes. One writer, chosen by the flag.
    use std::io::Write as _;
    if !guest_output {
        if !run.stdout.is_empty() {
            let _ = std::io::stdout().write_all(&run.stdout);
            let _ = std::io::stdout().flush();
        }
        if !run.stderr.is_empty() {
            let _ = std::io::stderr().write_all(&run.stderr);
            let _ = std::io::stderr().flush();
        }
    }
    // What the run has to say about itself, on the emulator's stream rather than the
    // guest's: a capability it was not granted and a call refused because of it. A
    // refusal that only reaches the guest as an errno leaves the next person deciding
    // whether the engine is broken.
    for note in &run.notes {
        eprintln!("{note}");
    }
    if stats {
        // One line, key=value, for scripts: everything here is counted, not
        // estimated. `entries` is the emulator's own side of the traffic - one
        // per call target it entered and one per supervisor call it came back
        // from - and not a count of translated blocks, which the engine does not
        // report.
        eprintln!(
            "bodies={} translations={} entries={} syscalls={} steps={}",
            run.bodies.len(),
            run.translations,
            run.engine_entries,
            run.syscalls,
            run.steps
        );
    }
    eprintln!(
        "entry {} at 0x{:x}, code map of {} bodies: {}",
        run.entry,
        run.entry_address,
        run.bodies.len(),
        run.bodies.join(", ")
    );
    eprintln!(
        "runtime translated {} target(s), fault {:?}",
        run.translations, run.fault
    );
    if let Some(exception) = &run.exception {
        eprintln!("exception: {exception}");
    }
    if let Some(report) = &run.divergence {
        match &report.found {
            Some(point) => {
                eprintln!(
                    "divergence in body 0x{:x} at instruction {}: pc 0x{:x} word 0x{:08x}",
                    report.body, point.instruction, point.pc, point.word
                );
                for (index, (translated, interpreted)) in point
                    .translated
                    .iter()
                    .zip(point.interpreted.iter())
                    .enumerate()
                {
                    if translated != interpreted {
                        eprintln!(
                            "  x{index}: translated 0x{translated:x} interpreted 0x{interpreted:x}"
                        );
                    }
                }
                if point.translated_sp != point.interpreted_sp {
                    eprintln!(
                        "  sp: translated 0x{:x} interpreted 0x{:x}",
                        point.translated_sp, point.interpreted_sp
                    );
                }
                if point.translated_flags != u64::from(point.interpreted_flags) {
                    eprintln!(
                        "  flags: translated 0x{:x} interpreted 0x{:x}",
                        point.translated_flags, point.interpreted_flags
                    );
                }
            }
            None => eprintln!(
                "no divergence in body 0x{:x}: the two paths agree",
                report.body
            ),
        }
    }
    if let Some(address) = run.chain_exit {
        eprintln!(
            "the run ended with a guest fault carrying an address: 0x{address:x} \
             (a branch to an address no body starts at, or a memory access the guest could not make)"
        );
    }
    for (index, (before, after)) in run.sp_by_entry.iter().enumerate() {
        eprintln!("entry {index}: sp 0x{before:x} -> 0x{after:x}");
    }
    for (address, value) in &run.peeks {
        match value {
            Some(value) => eprintln!("peek 0x{address:x} = 0x{value:x}"),
            None => eprintln!("peek 0x{address:x} = not mapped"),
        }
    }
    for call in &run.syscall_log {
        let [a, b, c, d, e, f] = call.arguments;
        let name = maabar_core::syscall::call(call.number)
            .map(|call| call.name.to_owned())
            .unwrap_or_else(|| format!("call {}", call.number));
        eprintln!(
            "syscall {name}(0x{a:x}, 0x{b:x}, 0x{c:x}, 0x{d:x}, 0x{e:x}, 0x{f:x}) -> 0x{:x}",
            call.result
        );
        // What the guest had at the call and what it got back, for the registers the
        // code around the call depends on, plus anything else that moved.
        eprintln!(
            "  at call:   x19=0x{:x} x5=0x{:x} x0=0x{:x} x21=0x{:x}",
            call.before[19], call.before[5], call.before[0], call.before[21]
        );
        eprintln!(
            "  at resume: x19=0x{:x} x5=0x{:x} x0=0x{:x} x21=0x{:x}",
            call.after[19], call.after[5], call.after[0], call.after[21]
        );
        let moved: Vec<String> = (0..31)
            .filter(|index| call.before[*index] != call.after[*index])
            .map(|index| {
                format!(
                    "x{index} 0x{:x} -> 0x{:x}",
                    call.before[index], call.after[index]
                )
            })
            .collect();
        if !moved.is_empty() {
            eprintln!("  moved: {}", moved.join(", "));
        }
    }
    for (index, window) in run.register_windows.iter().enumerate() {
        if window.is_empty() {
            continue;
        }
        eprintln!("watched register writes before call {index}:");
        for (pc, value) in window {
            eprintln!("  0x{pc:x} value=0x{value:x}");
        }
    }
    if !run.register_history.is_empty() {
        eprintln!("writes to the watched register, oldest first:");
        for (pc, value) in &run.register_history {
            eprintln!("  0x{pc:x} value=0x{value:x}");
        }
    }
    if !run.sp_history.is_empty() {
        eprintln!("stack pointer writes, oldest first:");
        for (pc, sp) in &run.sp_history {
            eprintln!("  0x{pc:x} sp=0x{sp:x}");
        }
    }
    if !run.trace.is_empty() {
        eprintln!("bodies entered, oldest first:");
        for entry in &run.trace {
            eprintln!("  {entry}");
        }
    }
    if let Some(fault) = run.guest_fault {
        eprintln!("{fault}");
    } else if run.fault == Fault::GuestFault {
        // A guest fault without an address is either a run that fell off the end of a
        // body or one that used its whole step allowance. The count tells them apart.
        eprintln!(
            "guest fault, address not located, after {} step(s)",
            run.steps
        );
    }
    eprintln!("x0 = {}", run.x0);
    if run.fault == Fault::GuestFault {
        // Every register at the stop, because a fault with no instruction named needs
        // the state to be read rather than guessed at.
        for (index, value) in run.state.registers.iter().enumerate() {
            eprintln!("  x{index} = 0x{value:x}");
        }
        eprintln!("  sp = 0x{:x}", run.state.sp);
        eprintln!("  tp = 0x{:x}", run.state.thread_pointer);
    }
    if run.syscalls > 0 {
        eprintln!("syscalls answered: {}", run.syscalls);
    }
    // What the run forked, in the order it forked it. A run that became two processes
    // and a run that never did look the same in the summary otherwise, and the child's
    // status is the only place a parent's wait gets its answer from.
    for (pid, status) in &run.children {
        match status {
            Some(status) => eprintln!("child {pid} exited {status}"),
            None => eprintln!("child {pid} did not exit"),
        }
    }
    // One line that a reader can use to disbelieve the run: how it ended, where,
    // and how many bytes each stream carried. A run that prints nothing and a run
    // that never got to print look the same without it.
    let ended = match run.exit {
        Some(status) => format!("exit={status}"),
        None => format!("exit=none fault={:?}", run.fault),
    };
    let fault_address = match (&run.guest_fault, run.chain_exit) {
        (Some(fault), _) => format!("0x{:x}", fault.address),
        (None, Some(address)) => format!("0x{address:x}"),
        (None, None) => "none".to_owned(),
    };
    // Why the run ended, in one line and in the emulator's own words: an exit
    // status, a fault, or neither - which means the engine's call returned
    // without either, and that is a different fact from a clean exit. The
    // program counter is printed with it because "returned" from where is the
    // first question the answer raises.
    let reason = match (run.exit, run.fault) {
        (Some(_), _) => "exit",
        (None, Fault::None) => "returned",
        (None, _) => "fault",
    };
    // The link register at the end is the closest thing to a return address the
    // context carries: the engine's call returns when a unit returns, and where
    // it returned to is the question "returned" raises. A zero here is a return
    // to an address nothing is mapped at, which a kernel would fault on.
    eprintln!("ended lr=0x{:x} reason={reason}", run.state.registers[30]);
    eprintln!(
        "summary {ended} engine={} fault_address={fault_address} steps={} translations={} entries={} syscalls={} out_bytes={} err_bytes={}",
        translation_core::ENGINE_COMMIT,
        run.steps,
        run.translations,
        run.engine_entries,
        run.syscalls,
        run.stdout.len(),
        run.stderr.len(),
    );
    if guest_output {
        use std::io::Write;
        let mut out = std::io::stdout();
        out.write_all(&run.stdout).expect("host stdout");
        out.flush().expect("host stdout");
        let mut err = std::io::stderr();
        err.write_all(&run.stderr).expect("host stderr");
        err.flush().expect("host stderr");
    }
    match run.exit {
        Some(status) => {
            eprintln!("exit {status}");
            ExitCode::from(status)
        }
        None if run.ceiling_reached => {
            // A run the ceiling ended did not finish, and saying so in the same words
            // as any other stop would let a hang read as a completed run with a short
            // trace. The reason is its own line, with the ceiling and the steps it
            // reached, and the trace printed beside it is the last entries before the
            // stop - which is the only view of a guest loop there is.
            eprintln!(
                "stopped by --max-steps {}: the run did not finish, and what follows is the last of it",
                run.step_ceiling.unwrap_or(0)
            );
            ExitCode::FAILURE
        }
        None => {
            // A run that never reached `exit` is a run the emulator stopped, and
            // reporting that as success would make `maabar image > out` look like
            // a clean run with no output. The guest's own status is the only
            // success this command has.
            eprintln!("no exit: the run ended on {:?}", run.fault);
            ExitCode::FAILURE
        }
    }
}

/// Print the address space the image produces.
///
/// It builds the space the same way the run does, arguments included: a layout
/// that says `argc 1` while the run has three is a second path, and a second
/// path is where the next surprise comes from.
fn print_layout(image: &Image, argv: &[Vec<u8>]) -> Result<(), MaabarError> {
    let space = if argv.is_empty() {
        AddressSpace::from_image(image)?
    } else {
        AddressSpace::from_image_with_arguments(
            image,
            argv,
            &[],
            std::str::from_utf8(&argv[0]).unwrap_or("maabar"),
        )?
    };
    let layout = space.layout();
    eprintln!("entry 0x{:x}", layout.entry);
    for region in &layout.regions {
        match region.kind {
            RegionKind::Image => eprintln!(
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
            RegionKind::ThreadLocal => eprintln!(
                "  tls   0x{:08x}..0x{:08x} {} {:>6} byte(s), thread pointer 0x{:x}",
                region.base,
                region.end(),
                region.permissions(),
                region.size,
                layout.tls.map_or(0, |tls| tls.thread_pointer)
            ),
            RegionKind::Arguments => eprintln!(
                "  args  0x{:08x}..0x{:08x} {} {:>6} byte(s), the entry stack pointer",
                region.base,
                region.end(),
                region.permissions(),
                region.size
            ),
            RegionKind::Stack => eprintln!(
                "  stack 0x{:08x}..0x{:08x} {} {:>6} byte(s), sp 0x{:x}",
                region.base,
                region.end(),
                region.permissions(),
                region.size,
                layout
                    .entry_block
                    .as_ref()
                    .map_or(layout.stack_top, |block| block.address)
            ),
        }
    }
    if let Some(block) = layout.entry_block.as_ref() {
        eprintln!(
            "  entry 0x{:08x}..0x{:08x} argc {}, argv[0] {:?} at 0x{:x}, envp empty, auxv at 0x{:x} (pagesz {}, phdr 0x{:x}, entry 0x{:x})",
            block.address,
            block.end,
            block.argc,
            block.name,
            block.argv0,
            block.auxv,
            block.pagesz,
            block.phdr,
            layout.entry
        );
    }
    eprintln!(
        "  guard 0x{:08x}..0x{:08x} unmapped",
        layout.guard_base,
        layout.guard_base + layout.guard_size
    );
    if layout.merged > 0 {
        eprintln!(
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

/// The summary line a refused run prints, in the same shape a finished run uses.
///
/// A function rather than a format string at the call site because the line is
/// the one a refusal is quoted from, and a count that is known must not be
/// printed as `unknown`: the run's steps and the bytes on each stream are carried
/// on `MaabarError::Refused` and this is where they are said out loud.
#[allow(clippy::too_many_arguments)]
fn refused_summary(
    word: &str,
    guest: &str,
    symbol: &str,
    steps: usize,
    translations: usize,
    entries: usize,
    syscalls: usize,
    out_bytes: usize,
    err_bytes: usize,
) -> String {
    format!(
        "summary exit=none engine={} fault=Refused word={word} guest={guest} symbol={symbol} \
         steps={steps} translations={translations} entries={entries} syscalls={syscalls} \
         out_bytes={out_bytes} err_bytes={err_bytes}",
        translation_core::ENGINE_COMMIT,
    )
}

#[cfg(test)]
mod tests {
    use super::refused_summary;

    /// A refused run reports what it cost. It used to print `steps=unknown` and
    /// `err_bytes=unknown` for both, because the error did not carry them.
    #[test]
    fn a_refused_run_reports_its_steps_and_bytes() {
        let line = refused_summary("0x00000000", "0x1000", "0x1000", 7241, 20, 21, 20, 0, 3);
        assert!(line.contains("steps=7241"), "{line}");
        assert!(line.contains("err_bytes=3"), "{line}");
        assert!(
            !line.contains("unknown"),
            "a known count is not reported as unknown: {line}"
        );
    }
}
