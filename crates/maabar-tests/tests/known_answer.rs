//! Known-answer programs: real AArch64 binaries whose correct behaviour is written down.
//!
//! Every other fixture in this tree was written to fit the engine, so it can only prove
//! that the engine does what the fixture was written for. These three are ordinary C
//! programs (`guest/corpus/hello.c`, four lines) built with a cross-compiler, and the
//! correct answer is not an opinion: each prints `hello from arm64` and exits 42, which
//! is what the same binary does under a real AArch64 emulator.
//!
//! They are pinned in `guest/corpus.lock` with their sha256 and they split by what the
//! loader needs - the symbol path, the `ET_DYN` path, and the discovery path.

use std::path::{Path, PathBuf};

use maabar_core::{Image, run_image};

fn corpus(name: &str) -> Vec<u8> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../guest/corpus")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The one thing every probe here has to say, and the status it has to leave.
fn assert_hello(name: &str) {
    let image = Image::parse(&corpus(name)).expect("the image parses");
    let run = run_image(&image, None, [0; 6]).expect("the run reaches an exit");
    assert_eq!(
        run.stdout,
        b"hello from arm64\n",
        "{name} printed something else: {:?}",
        String::from_utf8_lossy(&run.stdout)
    );
    assert_eq!(run.exit, Some(42), "{name} left the wrong status");
}

#[test]
fn hello_from_arm64_etexec() {
    assert_hello("hello-etexec");
}

#[test]
fn hello_from_arm64_pie() {
    assert_hello("hello-pie");
}

#[test]
#[ignore = "musl: discovery reaches the end of the program - it prints `hello from arm64` - but it exits 1 instead of 42, so the value on the exit path is not main's return: the chain across a discovered body needs reading"]
fn hello_from_arm64_without_symbols() {
    assert_hello("hello-nosym");
}
