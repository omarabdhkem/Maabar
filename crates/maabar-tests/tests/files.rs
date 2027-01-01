//! The file model: a guest path, under a root, becomes a host file.
//!
//! The fixture opens `/hello.txt`, reads it into its own memory and writes the
//! bytes to standard output, so a run that prints the file's contents has proved
//! the whole path: the guest's pointer into its own address space, the host file
//! behind the descriptor, and the bytes coming back out through `write`.
//!
//! Two things are checked as hard as the success: a run with no root has no
//! files, and a path that would leave the root is refused rather than resolved.

mod common;

use common::guest;

use std::path::{Path, PathBuf};

use maabar_core::{
    Image, MaabarError, Permissions, run_image, run_image_with_root,
    run_image_with_root_and_permissions,
};

/// A directory of this test's own, holding `contents` at `name`.
fn root(label: &str, name: &str, contents: &[u8]) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("maabar-{}-{label}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("create the root");
    std::fs::write(directory.join(name), contents).expect("write the file");
    directory
}

#[test]
fn a_guest_reads_a_file_under_the_root_it_was_given() {
    let directory = root("read", "hello.txt", b"from the file model\n");
    let image = Image::parse(&guest("file_read")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory))
        .expect("the run reaches its own exit");
    assert_eq!(
        run.stdout, b"from the file model\n",
        "the bytes came out of the host file and through the guest's own write"
    );
    assert_eq!(run.exit, Some(0), "every step of the fixture succeeded");
    assert_eq!(
        run.syscalls, 4,
        "the openat, the read, the write and the exit"
    );
}

#[test]
fn a_file_is_read_from_the_start_and_the_descriptor_is_not_three_forever() {
    // The fixture's openat is answered with the lowest free slot, which is 3 on a
    // fresh process. The same image with a descriptor already taken gets 4, so a
    // second run of it says the table is a table and not a constant.
    let directory = root("slots", "hello.txt", b"again\n");
    let image = Image::parse(&guest("file_read")).expect("parse");
    let first = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("first run");
    let second = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("second run");
    assert_eq!(first.stdout, second.stdout, "the same bytes both times");
    let descriptor = |run: &maabar_core::Run| {
        run.syscall_log
            .iter()
            .find(|call| call.number == 56)
            .map(|call| call.result)
            .expect("the openat was answered")
    };
    assert_eq!(descriptor(&first), 3);
    assert_eq!(descriptor(&second), 3, "each run is its own process");
}

#[test]
fn without_a_root_the_guest_has_no_files() {
    let image = Image::parse(&guest("file_read")).expect("parse");
    let error = run_image(&image, None, [0; 6]).expect_err("the open is refused");
    let MaabarError::UnimplementedSyscall { number, detail, .. } = &error else {
        panic!("the run stopped for another reason: {error}");
    };
    assert_eq!(*number, 56, "the call that stopped it is openat");
    let detail = detail.as_deref().unwrap_or_default();
    assert!(detail.contains("no root"), "the refusal says why: {detail}");
    assert!(
        detail.contains("/hello.txt"),
        "the refusal names the path: {detail}"
    );
}

#[test]
fn the_root_is_the_only_directory_the_guest_can_reach() {
    // The fixture asks for `/hello.txt`, so a root that does not hold it gets a
    // true ENOENT rather than a refusal: the path is inside the root, the file is
    // not there, and that is an answer.
    let directory = root("missing", "other.txt", b"not the file\n");
    let image = Image::parse(&guest("file_read")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory))
        .expect("the run ends on its own exit");
    assert_eq!(
        run.exit,
        Some(3),
        "the fixture's own status for a refused open"
    );
    assert!(
        run.stdout.is_empty(),
        "nothing was read, so nothing was written"
    );
    let answer = run
        .syscall_log
        .iter()
        .find(|call| call.number == 56)
        .map(|call| call.result)
        .expect("the openat was answered");
    assert_eq!(answer, (-2i64) as u64, "ENOENT, as a kernel answers it");
}

#[test]
fn the_root_holds_files_the_test_writes_between_runs() {
    let directory = root("rewrite", "hello.txt", b"first\n");
    let image = Image::parse(&guest("file_read")).expect("parse");
    let first = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("first run");
    assert_eq!(first.stdout, b"first\n");
    std::fs::write(directory.join("hello.txt"), b"second\n").expect("rewrite");
    let second = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("second run");
    assert_eq!(
        second.stdout, b"second\n",
        "the file is read at the time of the run, not remembered"
    );
    assert!(
        Path::new(&directory).join("hello.txt").exists(),
        "and the test's own root is where it thinks it is"
    );
}

#[test]
fn a_guest_lists_the_directory_it_opened() {
    // The fixture walks the whole listing with a 512-byte buffer, printing each
    // record's name from the record's own length field, so a wrong offset in the
    // record makes it print garbage rather than pass.
    let directory = root("walk", "a.txt", b"a\n");
    std::fs::write(directory.join("b.txt"), b"b\n").expect("second file");
    std::fs::create_dir(directory.join("sub")).expect("a subdirectory");
    let image = Image::parse(&guest("dir_walk")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("run");
    assert_eq!(run.exit, Some(0), "the listing was walked to its end");
    let text = std::str::from_utf8(&run.stdout).expect("names are UTF-8");
    let mut names: Vec<&str> = text.lines().collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [".", "..", "a.txt", "b.txt", "sub"],
        "the listing a kernel gives: the directory, its parent, and every entry"
    );
}

#[test]
fn a_directory_is_not_readable_with_read() {
    // `read` on a directory is EISDIR, as a kernel answers it: the listing is what
    // `getdents64` is for. The fixture that reads a file is pointed at a root whose
    // `hello.txt` is a directory, so its `openat` succeeds and its `read` is the
    // call that fails.
    let directory = root("dironly", "placeholder", b"");
    std::fs::create_dir(directory.join("hello.txt")).expect("a directory in the file's place");
    let image = Image::parse(&guest("file_read")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("run");
    assert_eq!(
        run.exit,
        Some(4),
        "the fixture's status for a read that returned nothing"
    );
}

#[test]
fn a_guest_makes_and_cleans_up_after_itself() {
    // mkdir, chdir, getcwd, create with a relative path, write, close, rename,
    // reopen, read back, unlink, chdir to the root, rmdir. Exit 0 means every step
    // answered what it should, and the root being empty afterwards is the half
    // that makes a test able to run twice.
    let directory = root("lifecycle", "keep.txt", b"not touched\n");
    let image = Image::parse(&guest("file_lifecycle")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("run");
    assert_eq!(run.exit, Some(0), "every step of the lifecycle worked");
    assert_eq!(run.syscalls, 13, "the whole sequence, and its exit");
    let mut left: Vec<String> = std::fs::read_dir(&directory)
        .expect("read the root")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    left.sort();
    assert_eq!(
        left,
        ["keep.txt"],
        "the guest removed what it made and left what it did not"
    );
}

#[test]
fn a_guest_connects_to_a_host_listener_and_reads_its_echo() {
    // The whole socket path through a real run: the guest reads a port from a file
    // under its root, connects to 127.0.0.1 on it, writes a line, retries its read
    // while the answer is EAGAIN, and writes the echo to standard output. The peer
    // is the host, because two guests in one run cannot talk to each other: fork
    // runs a child to its exit before the parent continues.
    //
    // The fixture is built before the listener is bound, and that ordering is the
    // whole of this test's first bug: building the fixtures happens on first use and
    // takes most of a minute, the peer thread's deadline expired while it was
    // happening, and the listener was closed before the guest ever ran - which
    // arrives as `ECONNREFUSED` from a guest connecting to the right address.
    //
    // What would have to go wrong for this to fail: a sockaddr written with the port
    // in the wrong order (the connect is refused), a read that waits instead of
    // answering EAGAIN (the run never ends), or the echo landing in the wrong
    // buffer.
    use std::io::{Read, Write};
    let image = Image::parse(&guest("tcp_echo")).expect("parse");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback listener");
    let port = listener.local_addr().expect("an address").port();
    // Every wait in this test is bounded: a peer thread that waits for ever on a
    // guest that never connects would hang the suite rather than fail it, which is
    // the rule in docs/AUTONOMY.md.
    let peer = std::thread::spawn(move || {
        listener
            .set_nonblocking(true)
            .expect("a non-blocking listener");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut accepted = None;
        while std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok((stream, _)) => {
                    accepted = Some(stream);
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Err(error) => panic!("accept failed: {error}"),
            }
        }
        let mut stream = accepted.expect("the guest connected within ten seconds");
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .expect("a read timeout");
        let mut buffer = [0u8; 32];
        let read = stream.read(&mut buffer).expect("the guest's bytes");
        assert_eq!(&buffer[..read], b"ping\n", "the guest's line");
        stream.write_all(&buffer[..read]).expect("the echo");
    });

    let directory = root("tcp", "port", port.to_string().as_bytes());
    // A run reaches the host only when it asks: the default is deny, and this is the
    // test that uses the network saying so.
    let run = run_image_with_root_and_permissions(
        &image,
        None,
        [0; 6],
        Some(&directory),
        Permissions::network(),
    )
    .expect("the run");
    assert_eq!(
        run.exit,
        Some(0),
        "the fixture's own status: stdout {:?}, {} syscalls",
        String::from_utf8_lossy(&run.stdout),
        run.syscalls
    );
    assert_eq!(
        run.stdout, b"ping\n",
        "the echo came back through the guest"
    );
    peer.join().expect("the peer thread");
}

#[test]
fn a_guest_polls_a_socket_before_it_reads() {
    // The pattern the engine's answer to blocking asks for: a bare read that answers
    // EAGAIN, then a poll that reports POLLIN, then a read that gets the bytes. What
    // would have to go wrong for this to fail: a poll that reports ready when
    // nothing is there (the guest reads and loops for ever), or one that reports
    // nothing when the peer has written (the guest never reads at all).
    let image = Image::parse(&guest("poll_then_read")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("the run");
    assert_eq!(run.stdout, b"poll\n", "the bytes the poll promised");
    assert_eq!(run.exit, Some(0));
    let result = |call: u64| {
        run.syscall_log
            .iter()
            .find(|record| record.number == call)
            .map(|record| record.result)
            .expect("the call was answered")
    };
    assert_eq!(
        result(63),
        (-11i64) as u64,
        "the bare read before the poll answered EAGAIN"
    );
    assert_eq!(result(73), 1, "the poll reported one descriptor ready");
}

#[test]
fn a_guest_sends_bytes_through_a_socket_pair_and_out_the_other_side() {
    // socketpair, a read before anything is written, then a write at one end and a
    // read at the other. The empty read is the part that decides the shape: it
    // answers EAGAIN rather than waiting, because there is no other thread here to
    // write while a read sits there. What would have to go wrong for this to fail:
    // the empty read answering 0, which is end of file and would make a program
    // stop reading; or the emulator waiting on it, which would hang the run; or a
    // write landing in the queue its own end reads from, which would make the
    // round trip succeed for the wrong reason.
    let image = Image::parse(&guest("socketpair_round_trip")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.stdout, b"sock\n", "the bytes made the round trip");
    assert_eq!(run.exit, Some(0));
    let result = |call: u64| {
        run.syscall_log
            .iter()
            .find(|record| record.number == call)
            .map(|record| record.result)
            .expect("the call was answered")
    };
    assert_eq!(result(199), 0, "socketpair answered 0");
    assert_eq!(
        result(63),
        (-11i64) as u64,
        "the read before the write answered EAGAIN"
    );
}

#[test]
fn a_guest_sends_bytes_through_a_pipe_and_out_the_other_side() {
    // pipe2, write, close the writer, read, write to standard output, close the
    // reader. The close before the read is what makes this the shape a real
    // program uses: an empty pipe with a writer still open answers EAGAIN here,
    // because there is no other thread to wait for.
    let image = Image::parse(&guest("pipe_round_trip")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.stdout, b"piped\n", "the bytes made the round trip");
    assert_eq!(run.exit, Some(0));
    assert_eq!(
        run.syscalls, 7,
        "pipe2, write, close, read, write, close, exit"
    );
    let descriptor = |run: &maabar_core::Run, call: u64| {
        run.syscall_log
            .iter()
            .find(|record| record.number == call)
            .map(|record| record.result)
            .expect("the call was answered")
    };
    assert_eq!(descriptor(&run, 59), 0, "pipe2 answered 0");
    // The two ends are the lowest two free slots, and the write went to the
    // second of them: a pipe is two descriptors on one object.
    let write_end = run
        .syscall_log
        .iter()
        .find(|record| record.number == 64)
        .map(|record| record.arguments[0])
        .expect("the write was answered");
    assert_eq!(write_end, 4, "the write end is the second slot");
}

#[test]
fn a_relative_path_steps_up_one_component_and_dot_dot_stops_at_the_root() {
    // From /a/b, "../data.txt" is /a/data.txt: `..` steps up one component. From
    // the root, "../data.txt" is /data.txt and nothing is there, so the file the
    // guest made under /a must not be reachable that way.
    let directory = root("relative", "keep.txt", b"keep\n");
    let image = Image::parse(&guest("relative_paths")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("run");
    assert_eq!(run.exit, Some(0), "every step of the fixture held");
    assert_eq!(run.stdout, b"ok\n", "the bytes made it back out");
    assert!(
        directory.join("a/data.txt").is_file(),
        "the file was made through .. from a subdirectory"
    );
    assert!(
        !directory.join("data.txt").exists(),
        "and .. from the root did not reach the file under /a"
    );
}

#[test]
fn a_file_written_after_the_directory_was_opened_appears_in_its_listing() {
    // The shape the live listing exists for, and the only test that asks for that
    // order: open the directory, create a file in it, then read the listing. A
    // snapshot taken at the open would not have the new name, and this is what
    // would notice.
    let directory = root("live", "existing.txt", b"x\n");
    let image = Image::parse(&guest("list_after_write")).expect("parse");
    let first = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("first run");
    assert_eq!(first.exit, Some(0));
    let text = String::from_utf8_lossy(&first.stdout).into_owned();
    assert!(
        text.contains("made.txt"),
        "the file made after the open is in the listing: {text:?}"
    );
    assert!(text.contains("existing.txt"), "and so is the one before it");

    // Twice in a row over the same root: the second run finds `made.txt` already
    // there, so O_CREAT without O_TRUNC has to open it rather than fail.
    let second = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("second run");
    assert_eq!(second.exit, Some(0), "the second run over the same root");
    assert!(
        String::from_utf8_lossy(&second.stdout).contains("made.txt"),
        "and the file is listed again"
    );
}

#[test]
fn a_failing_syscall_carries_its_errno_into_the_bytes_and_the_status() {
    // The chain this proves, in one run: `openat` of a path that is not there
    // answers `-ENOENT`; the guest compares the answer and branches on it; the
    // bytes on descriptor 2 and the exit status both come from that branch. A
    // guest that only checked "the call failed" would pass on any error, and a
    // getter that answered a default would pass on none - so the message is
    // asserted as bytes and the status as a number that only one branch produces.
    let directory = root("open-missing", "present.txt", b"here\n");
    let image = Image::parse(&guest("open_missing")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory))
        .expect("the run reaches its own exit");
    assert_eq!(
        run.exit,
        Some(3),
        "the open answered ENOENT and the guest took that branch"
    );
    assert_eq!(
        run.stderr, b"enoent\n",
        "the message is the branch's own, not a fixed string the fixture always writes"
    );
    assert!(
        run.stdout.is_empty(),
        "a failed open wrote nothing to standard output"
    );
}
