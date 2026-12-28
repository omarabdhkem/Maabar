//! The golden run: the real image's own record, compared on every run.
//!
//! A transcript in a document is a record; this is a gate. The file holds what
//! the image did - steps, translations, entries, the ordered calls with their
//! arguments and answers, the exact bytes, the exit status - and a change that
//! moves any of it fails here instead of being noticed weeks later.
//!
//! The image is 5.1 MB and is not in the repository, so the comparison is made
//! when the image is there and says so plainly when it is not. It never passes
//! quietly on an absent image.
//!
//! To change the record, run with `MAABAR_GOLDEN_UPDATE=1`, read the diff, and
//! say in the commit message what moved and why. A golden file regenerated to
//! make a run pass is a rubber stamp and worth nothing.

use std::path::{Path, PathBuf};

use maabar_core::{Fault, Image, run_image};

fn image_path() -> PathBuf {
    std::env::var_os("MAABAR_IMAGE")
        .map_or_else(|| PathBuf::from("/tmp/probe/hello_aarch64"), PathBuf::from)
}

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("golden")
        .join(format!("{name}.txt"))
}

/// The record, in a shape a person can read in a diff.
fn record(image: &Image) -> String {
    let run = run_image(image, None, [0; 6]).expect("the image runs to its own exit");
    let mut text = String::new();
    text.push_str(&format!("steps={}\n", run.steps));
    text.push_str(&format!("translations={}\n", run.translations));
    text.push_str(&format!("entries={}\n", run.engine_entries));
    text.push_str(&format!("syscalls={}\n", run.syscalls));
    text.push_str(&format!(
        "exit={}\n",
        run.exit
            .map_or_else(|| "none".to_owned(), |status| status.to_string())
    ));
    text.push_str(&format!("fault={}\n", fault_name(run.fault)));
    text.push_str(&format!("stdout={}\n", hex(&run.stdout)));
    text.push_str(&format!("stderr={}\n", hex(&run.stderr)));
    for call in &run.syscall_log {
        let [a, b, c, d, e, f] = call.arguments;
        text.push_str(&format!(
            "call={}(0x{a:x},0x{b:x},0x{c:x},0x{d:x},0x{e:x},0x{f:x})->0x{:x}\n",
            call.number, call.result
        ));
    }
    text
}

fn fault_name(fault: Fault) -> &'static str {
    match fault {
        Fault::None => "none",
        Fault::GuestFault => "guest-fault",
        Fault::StepBudget => "step-budget",
        Fault::SupervisorCall => "supervisor-call",
        Fault::Breakpoint => "breakpoint",
        Fault::Halt => "halt",
        Fault::CallTarget => "call-target",
        Fault::Unknown(_) => "unknown",
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn compare(name: &str, path: &Path, required: bool) {
    let Ok(bytes) = std::fs::read(path) else {
        assert!(
            !required,
            "the image at {} is built by scripts/build-guest.sh, like every other \n             fixture, so the suite has to have run it first",
            path.display()
        );
        eprintln!(
            "no image at {}: {name}'s golden run was not compared",
            path.display()
        );
        return;
    };
    let image = Image::parse(&bytes).expect("the image parses");
    let actual = record(&image);
    let golden = golden_path(name);

    if std::env::var_os("MAABAR_GOLDEN_UPDATE").is_some() {
        std::fs::write(&golden, &actual).expect("write the record");
        eprintln!(
            "wrote {} - read the diff before committing it",
            golden.display()
        );
        return;
    }

    let expected = std::fs::read_to_string(&golden)
        .unwrap_or_else(|error| panic!("read {}: {error}", golden.display()));
    if actual != expected {
        let difference: Vec<String> = actual
            .lines()
            .zip(expected.lines())
            .filter(|(actual, expected)| actual != expected)
            .map(|(actual, expected)| format!("  run:    {actual}\n  record: {expected}"))
            .collect();
        panic!(
            "the run no longer matches {}\n{}",
            golden.display(),
            if difference.is_empty() {
                "  the line counts differ; one side has lines the other does not".to_owned()
            } else {
                difference.join("\n")
            }
        );
    }
}

/// What a kernel implementation does with the same image: the correctness
/// check, separate from the consistency check above it.
///
/// The two are reported apart on purpose. A run that changes our behaviour and
/// our record together looks green on consistency while the number stays wrong,
/// which is exactly what happened before the `extr` fix: the record said 27
/// because we said 27.
#[test]
fn the_real_image_matches_what_a_kernel_does() {
    let path = image_path();
    let Ok(bytes) = std::fs::read(&path) else {
        eprintln!(
            "no image at {}: the kernel comparison was not made",
            path.display()
        );
        return;
    };
    let image = Image::parse(&bytes).expect("the image parses");
    let run = run_image(&image, None, [0; 6]).expect("the image runs to its own exit");

    let truth = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("golden")
        .join("hello_aarch64.ground-truth.txt");
    let text = std::fs::read_to_string(&truth)
        .unwrap_or_else(|error| panic!("read {}: {error}", truth.display()));
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(&format!("{name}=")))
            .unwrap_or_else(|| panic!("{} has no {name}= line", truth.display()))
            .to_owned()
    };
    let expected_stdout = field("stdout");
    let expected_exit = field("exit");

    assert_eq!(
        hex(&run.stdout),
        expected_stdout,
        "the bytes differ from what the kernel writes for the same image"
    );
    assert_eq!(
        run.exit
            .map_or_else(|| "none".to_owned(), |status| status.to_string()),
        expected_exit,
        "the exit status differs from what the kernel gives for the same image"
    );
}

/// The image in this repository, compared wherever the suite runs.
#[test]
fn the_minimal_image_still_does_what_its_record_says() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("guest")
        .join("bin")
        .join("golden_min.elf");
    compare("golden_min", &path, true);
}

/// The real image, compared where it is present and said to be absent where it
/// is not. It is 5.1 MB and not in the repository, so this test is a gate only
/// on a machine that has it.
#[test]
fn the_real_image_still_does_what_its_record_says() {
    let path = image_path();
    compare("hello_aarch64", &path, false);
}
