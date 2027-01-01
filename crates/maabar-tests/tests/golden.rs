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
//!
//! The gate has three lines, and they answer different questions:
//!
//! - `the_real_image_still_does_what_its_record_says`: our run against our
//!   record. Consistency.
//! - `the_real_image_matches_what_a_kernel_does`: our run against what the
//!   ground truth says a kernel does. Correctness, as far as a file can carry
//!   it.
//! - `the_record_is_what_a_kernel_still_does`: the record against a kernel that
//!   is actually running. Whether the record itself has drifted.
//!
//! The third line exists because the first two are green together in exactly
//! the case that matters: when the run and the record move together, and when
//! the file standing in for the kernel is stale.

use std::path::{Path, PathBuf};

use maabar_core::{Fault, Image, run_image};
use sha2::{Digest, Sha256};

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

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn ground_truth_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("golden")
        .join("hello_aarch64.ground-truth.txt")
}

/// One `name=value` line out of the ground-truth file.
fn truth_field(name: &str) -> String {
    let path = ground_truth_path();
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    text.lines()
        .find_map(|line| line.strip_prefix(&format!("{name}=")))
        .unwrap_or_else(|| panic!("{} has no {name}= line", path.display()))
        .to_owned()
}

/// Where a kernel implementation of AArch64 user mode might be.
///
/// `MAABAR_QEMU` first, then the two names the static builds carry, on `PATH`,
/// then beside the image, which is where a person who downloads one tends to
/// leave it.
fn kernel(image: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("MAABAR_QEMU") {
        candidates.push(PathBuf::from(path));
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&paths) {
            for name in ["qemu-aarch64-static", "qemu-aarch64"] {
                candidates.push(directory.join(name));
            }
        }
    }
    if let Some(directory) = image.parent() {
        for name in ["qemu-aarch64-static", "qemu-aarch64"] {
            candidates.push(directory.join(name));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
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

    let expected_stdout = truth_field("stdout");
    let expected_exit = truth_field("exit");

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

/// The third gate line: the record itself, against a kernel that is running.
///
/// The two tests above answer different questions. One holds our run to our
/// record; the other holds our run to a file that says what a kernel does. Both
/// stay green when the run and the record move together, and both stay green
/// when the file standing in for the kernel is stale - which is the state this
/// tree was in for hours, with a record that said 27 where a kernel said 55.
///
/// So this line does not read the ground truth's answer, it runs the
/// implementation the ground truth names and compares what that implementation
/// does with what the record claims. A record that has drifted away from the
/// kernel is red here and nowhere else.
///
/// The kernel is not in the repository either, so it is found rather than
/// assumed: `MAABAR_QEMU`, then `qemu-aarch64-static` or `qemu-aarch64` on
/// `PATH`, then either name beside the image. When the image is present and no
/// kernel is, this fails rather than skipping: a check that quietly stops
/// happening is the failure this line exists to catch.
#[test]
fn the_record_is_what_a_kernel_still_does() {
    let path = image_path();
    let Ok(bytes) = std::fs::read(&path) else {
        eprintln!(
            "no image at {}: the record was not compared with a kernel",
            path.display()
        );
        return;
    };
    let Some(kernel) = kernel(&path) else {
        panic!(
            "the image at {} is present, so the record has to be compared with a kernel, and no \
             kernel implementation was found. Set MAABAR_QEMU, or put qemu-aarch64-static on PATH \
             (or beside the image). qemu-aarch64 7.2.0 is a download, not a package: \
             https://github.com/multiarch/qemu-user-static/releases/download/v7.2.0-1/qemu-aarch64-static.tar.gz",
            path.display()
        );
    };

    // The image the record belongs to. A rebuilt image is a different image,
    // and it says so here instead of arriving as a run that changed its mind.
    assert_eq!(
        sha256_hex(&bytes),
        truth_field("image_sha256"),
        "the image at {} is not the one the record was measured on",
        path.display()
    );

    // The implementation the record names, asked what it is.
    let version = std::process::Command::new(&kernel)
        .arg("--version")
        .output()
        .expect("run the kernel's --version");
    let mut reported = String::from_utf8_lossy(&version.stdout).into_owned();
    reported.push_str(&String::from_utf8_lossy(&version.stderr));
    let first = reported.lines().next().unwrap_or_default();
    let named = truth_field("implementation");
    assert!(
        first.starts_with(&named),
        "the kernel at {} reports {first:?}, and the record was measured against {named:?}",
        kernel.display()
    );

    // What that kernel does with the same image.
    let output = std::process::Command::new(&kernel)
        .arg(&path)
        .output()
        .expect("run the image through the kernel");
    let kernel_stdout = hex(&output.stdout);
    let kernel_exit = output
        .status
        .code()
        .map_or_else(|| "none".to_owned(), |code| code.to_string());

    assert_eq!(
        kernel_stdout,
        truth_field("stdout"),
        "the kernel's bytes are not what the ground truth records for this image"
    );
    assert_eq!(
        kernel_exit,
        truth_field("exit"),
        "the kernel's exit status is not what the ground truth records"
    );

    // And the record itself, which is the line this test exists for.
    let record_path = golden_path("hello_aarch64");
    let record = std::fs::read_to_string(&record_path)
        .unwrap_or_else(|error| panic!("read {}: {error}", record_path.display()));
    let recorded = |name: &str| {
        record
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name}=")))
            .unwrap_or_else(|| panic!("{} has no {name}= line", record_path.display()))
            .to_owned()
    };
    assert_eq!(
        kernel_stdout,
        recorded("stdout"),
        "the record's bytes are not what a kernel writes for the same image"
    );
    assert_eq!(
        kernel_exit,
        recorded("exit"),
        "the record's exit status is not what a kernel gives for the same image"
    );
}
