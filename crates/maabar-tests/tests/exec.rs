//! `execve`: a process that runs another image in its own place.
//!
//! The first fixture asks for `/second` under the root it was given and, if the
//! call is refused, exits with the errno it got back. So a run that ends 42 ran the
//! second image (that image exits 42), a run that ends 0 ran the second image and
//! the second image read a file under the root, and a run that ends 2, 8 or 13 was
//! refused with that errno and the guest acted on it.
//!
//! The counters are the other half of it: a run that execs is one run of one
//! process, so the calls of both images are in the log in the order they happened.

mod common;

use common::guest;

use std::path::PathBuf;

use maabar_core::{Image, MaabarError, run_image, run_image_with_root};

/// A directory of this test's own, holding `files` by name.
fn root(label: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let directory =
        std::env::temp_dir().join(format!("maabar-exec-{}-{label}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("create the root");
    for (name, contents) in files {
        std::fs::write(directory.join(name), contents).expect("write the file");
    }
    directory
}

fn exec_fixture() -> Image {
    Image::parse(&guest("exec_second")).expect("parse")
}

#[test]
fn the_second_image_decides_the_exit() {
    let directory = root("exit", &[("second", &guest("exit_status"))]);
    let run = run_image_with_root(&exec_fixture(), None, [0; 6], Some(&directory))
        .expect("the run reaches the second image's own exit");
    assert_eq!(
        run.exit,
        Some(42),
        "the status is the second image's, not the first's"
    );
    assert_eq!(
        run.syscalls, 2,
        "the execve and the second image's exit, and nothing else"
    );
    assert_eq!(
        run.syscall_log
            .iter()
            .map(|call| call.number)
            .collect::<Vec<u64>>(),
        vec![221, 93],
        "the log runs across both images in the order the calls happened"
    );
}

#[test]
fn the_new_image_reads_under_the_root_it_inherited() {
    // The second image is the file-model fixture: it opens `/hello.txt` under the
    // root and writes what it read. A run that prints the file has shown that the
    // root outlived the image that was replaced, which is the whole of what a
    // process keeps across an exec.
    let directory = root(
        "inherit",
        &[
            ("hello.txt", b"from the second image\n"),
            ("second", &guest("file_read")),
        ],
    );
    let run = run_image_with_root(&exec_fixture(), None, [0; 6], Some(&directory))
        .expect("the run reaches the second image's own exit");
    assert_eq!(run.stdout, b"from the second image\n");
    assert_eq!(run.exit, Some(0), "the second image's every step succeeded");
    assert_eq!(
        run.syscalls, 5,
        "the execve, then the second image's openat, read, write and exit"
    );
}

#[test]
fn the_new_image_sees_the_guests_own_argv() {
    // The second image writes `argv[1]` and exits with `argc`, so the two halves of
    // the argument block are both read back: the guest's own word, and how many
    // words it passed. A block the emulator laid out for itself would say `maabar`
    // and 1.
    let directory = root("argv", &[("second", &guest("argv_echo"))]);
    let run = run_image_with_root(&exec_fixture(), None, [0; 6], Some(&directory))
        .expect("the run reaches the second image's own exit");
    assert_eq!(
        run.stdout, b"carried",
        "the word the guest put in argv[1], not one the emulator made up"
    );
    assert_eq!(run.exit, Some(2), "argc, as the fixture reports it");
}

#[test]
fn the_new_image_keeps_the_working_directory() {
    // The first image chdirs to `/sub` and then execs; the second opens `rel.txt`
    // by a relative path. It lands under `/sub` only if the directory survived the
    // exec, which is the one thing the process carries that no earlier test looked
    // at.
    let directory = root("cwd", &[("second", &guest("read_relative"))]);
    std::fs::create_dir_all(directory.join("sub")).expect("the subdirectory");
    std::fs::write(directory.join("sub").join("rel.txt"), b"under sub\n").expect("the file");
    let image = Image::parse(&guest("exec_after_chdir")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory))
        .expect("the run reaches the second image's own exit");
    assert_eq!(
        run.stdout, b"under sub\n",
        "a relative path resolved against the directory the first image set"
    );
    assert_eq!(run.exit, Some(0), "the second image's every step succeeded");
}

#[test]
fn a_descriptor_kept_across_an_exec_is_still_readable() {
    // The control for the close-on-exec test below: the same two images, the same
    // file, and an `openat` without the flag. The second image reads descriptor 3 and
    // prints what it read, so a run that prints the file has shown the descriptor
    // survived the exec.
    let directory = root(
        "keep",
        &[
            ("hello.txt", b"kept across the exec\n"),
            ("second", &guest("read_fd3")),
        ],
    );
    let image = Image::parse(&guest("exec_after_open_keep")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory))
        .expect("the run reaches the second image's own exit");
    assert_eq!(run.stdout, b"kept across the exec\n");
    assert_eq!(
        run.exit,
        Some(0),
        "the second image read and wrote the file"
    );
}

#[test]
fn a_descriptor_opened_close_on_exec_is_closed_by_the_exec() {
    // One flag apart from the test above. The file is there and the open succeeds;
    // what the second image finds is descriptor 3 gone, which it reports by exiting 7
    // and writing nothing.
    let directory = root(
        "cloexec",
        &[
            ("hello.txt", b"kept across the exec\n"),
            ("second", &guest("read_fd3")),
        ],
    );
    let image = Image::parse(&guest("exec_after_open_cloexec")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory))
        .expect("the run reaches the second image's own exit");
    assert_eq!(run.stdout, b"", "there was nothing to read");
    assert_eq!(
        run.exit,
        Some(7),
        "the read was refused, so the descriptor the exec was told to close is closed"
    );
    assert_eq!(
        run.syscall_log
            .iter()
            .filter(|call| call.number == 56)
            .count(),
        1,
        "the open itself succeeded: the exec is what closed the descriptor"
    );
}

#[test]
fn a_path_that_is_not_there_returns_enoent() {
    let directory = root("enoent", &[("hello.txt", b"nothing named second\n")]);
    let run = run_image_with_root(&exec_fixture(), None, [0; 6], Some(&directory))
        .expect("a refused exec returns to the guest");
    assert_eq!(run.exit, Some(2), "ENOENT, and the guest exited with it");
    assert_eq!(run.syscalls, 2, "the execve, then the guest's own exit");
}

#[test]
fn a_file_that_is_not_an_image_returns_enoexec() {
    let directory = root("enoexec", &[("second", b"this is not an ELF\n")]);
    let run = run_image_with_root(&exec_fixture(), None, [0; 6], Some(&directory))
        .expect("a refused exec returns to the guest");
    assert_eq!(run.exit, Some(8), "ENOEXEC, and the guest exited with it");
}

#[test]
fn an_image_for_another_machine_returns_enoexec() {
    // The header is an ELF header, but `e_machine` says x86-64. It is not a file
    // this emulator can run, and the guest is told so rather than the run stopping.
    let mut image = vec![0u8; 64];
    image[0..4].copy_from_slice(b"\x7fELF");
    image[4] = 2;
    image[5] = 1;
    image[18..20].copy_from_slice(&62u16.to_le_bytes());
    let directory = root("machine", &[("second", &image)]);
    let run = run_image_with_root(&exec_fixture(), None, [0; 6], Some(&directory))
        .expect("a refused exec returns to the guest");
    assert_eq!(run.exit, Some(8), "ENOEXEC");
}

#[test]
fn a_path_that_leaves_the_root_returns_eacces() {
    // The root holds a link to a file outside it. The last component is a symlink,
    // which the file model's rule refuses, so the exec is refused with EACCES and
    // the guest is the one that decides what to do about it.
    let directory = root("eacces", &[]);
    let outside = root("eacces-outside", &[("second", &guest("exit_status"))]);
    std::os::unix::fs::symlink(outside.join("second"), directory.join("second"))
        .expect("link to the file outside the root");
    let run = run_image_with_root(&exec_fixture(), None, [0; 6], Some(&directory))
        .expect("a refused exec returns to the guest");
    assert_eq!(run.exit, Some(13), "EACCES");
}

#[test]
fn a_guest_with_no_root_is_refused_by_name() {
    // Nothing to exec under, so the call is refused rather than answered with an
    // errno: the guest has no files at all, which is not a fact about its path.
    let error = run_image(&exec_fixture(), None, [0; 6]).expect_err("no root, no exec");
    let MaabarError::UnimplementedSyscall { number, detail, .. } = &error else {
        panic!("expected a refusal, got {error:?}");
    };
    assert_eq!(*number, 221);
    let detail = detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("execve") && detail.contains("no root"),
        "the refusal names the call and the reason: {detail}"
    );
}

#[test]
fn the_first_image_can_be_run_without_ever_execing() {
    // A control for the loop: an image that never asks for another one still ends
    // where it always did, with its own status and its own call count.
    let directory = root("control", &[("second", &guest("exit_status"))]);
    let image = Image::parse(&guest("exit_status")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("run");
    assert_eq!(run.exit, Some(42));
    assert_eq!(run.syscalls, 1, "the exit, and no exec");
}

/// A run stopped by the step ceiling says so, and is not a finished run.
///
/// The ceiling exists because a guest loop never ends, and the only view of one is
/// the trace a stopped run carries. That makes the distinction load-bearing: a run
/// the ceiling ended must not read as a run that finished with a short trace, which
/// is why it has its own field and its own line in the CLI rather than reusing the
/// stop path. This proves the field on a fixture that would otherwise finish: with
/// a ceiling of one step it cannot, and nothing else about the run looks complete.
#[test]
fn a_run_stopped_by_the_step_ceiling_says_so() {
    let image = Image::parse(&guest("write_hello")).expect("parse");
    let stopped = maabar_core::run_image_with_step_ceiling(
        &image,
        None,
        [0; 6],
        &[],
        None,
        &[],
        None,
        maabar_core::syscall::Permissions::none(),
        &[],
        false,
        1,
    )
    .expect("a ceiling is not an error");
    assert!(stopped.ceiling_reached, "the ceiling is what ended it");
    assert_eq!(stopped.step_ceiling, Some(1), "the run carries the ceiling");
    assert_eq!(stopped.exit, None, "and it did not finish");
    assert_eq!(stopped.stdout, Vec::<u8>::new(), "nothing was written");
    // The same fixture with no ceiling finishes, so the ceiling is what ended the
    // run above rather than the guest stopping on its own.
    let finished = run_image(&image, None, [0; 6]).expect("run");
    assert!(!finished.ceiling_reached);
    assert_eq!(finished.exit, Some(0));
}
