# The 5.1 MB image, read from the inside

What the emulator is being measured against is a static AArch64 musl binary: `hello_aarch64`,
5,130,736 bytes, built with

```sh
rustup target add aarch64-unknown-linux-musl
printf 'fn main(){println!("hello from aarch64");}\n' > hello.rs
rustc --target aarch64-unknown-linux-musl -C target-feature=+crt-static \
      -C linker=rust-lld -C link-arg=-static hello.rs -o hello_aarch64
```

It is not in this repository because it is five megabytes of somebody else's libc. Everything below
is read out of the file itself - its symbol table, its words and the census - not from memory of what
libc does.

## Where the print actually goes

Two facts about the syscalls, both read from the symbol table and the words:

- `writev` (call 66) appears in exactly one function, `__stdio_write` (0x261d88), and
  `__stdio_write` is **not reachable from `main`** by any chain of direct calls. libc's stdio is not
  how this program prints.
- `write` (call 64) appears in exactly one function, `write` (0x266128), and that one **is**
  reachable from `main` by direct calls, three frames deep:

  ```text
  main (0x224b58)
    -> std::rt::lang_start_internal (0x240bc8)
      -> std::sys::stdio::unix::Stderr's impl (0x2484e0)
        -> write (0x266128) -> svc #0, call 64
  ```

What a static walk cannot show is the last hop from Rust's printing machinery to `write`: `_print`
(0x241efc) is a symbol in the image, and from it 178 functions are reachable by direct call, but
`write` is not one of them. That call is indirect, so the claim this document supports is narrower
than "the print goes through `write`": the only function that can carry the bytes is the `write` at
0x266128, because it holds the only call 64 site, and it is reachable from `main`; how std reaches it
is not visible in the call graph.

Two things follow either way, and both were wrong assumptions at some point:

- the bytes leave when the guest calls `write`, not when the process exits - `Stdout` in Rust's std
  is a `LineWriter`, which flushes at the newline, and the code that would buffer to exit is the
  libc stdio path this program does not reach;
- `ioctl` answering `ENOTTY` does not make this program buffer to the end, for the same reason.

## The syscalls on libc's own startup path

Read off each function's words, in address order. A static listing, not a proven execution order:
`_start` ends in a computed branch, so the call graph cannot be walked from it.

```text
_start              0x224950    28  -
__libc_start_main   0x25e428    84  -
__init_libc         0x25e1d4   472  ppoll (73), openat (56)
__init_tp           0x25e47c   144  set_tid_address (96)
static_init_tls     0x25e5b8   432  mmap (222)
__init_ssp          0x25e1d0     4  -
libc_start_init     0x25e3ac    64  -
main                0x224b58    64  -
__stdio_write       0x261d88   252  writev (66)   [unreachable from main]
fflush              0x261f84   372  -
__stdio_exit        0x26217c    84  -
exit                0x25e8e8    36  -
_Exit               0x25e90c    32  exit_group (94), exit (93)
abort               0x25e7fc   124  rt_sigaction (134), tgkill (130), rt_sigprocmask (135)
```

Every one of those is answered by the emulator except `tgkill`, which refuses by number.

## The decode walls, in the order they were measured

Each is the first word the engine refused on that head, with the address it was refused at.

| head | address | word | family |
| --- | --- | --- | --- |
| `f3139b0` | `0x25e440` | `0x8b21cc42` | ADD extended register |
| `f3139b0` | `0x25e464` | `0x10fffc43` | ADR |
| `f3139b0` | `0x25e2c0` | `0x385ff001` | unscaled byte load |
| `821e798` | `0x264b30` | `0x4e010c20` | three-same SIMD data processing |
| `aff6bca` | `0x264b84` | `0x3d800000` | SIMD&FP byte load/store |
| `1fc66ae` | `0x264ba4` | `0xad010000` | loads and stores, class `10101101000` |
| `4761edf` | `0x264ba4` | `0xad010000` | the same word at the same address as `1fc66ae` |
| `718a18c` | `0x264bc0` | `0x7a402820` | data processing (register), class `01111010010` |
| `eed05d3` | `0x264bc0` | `0x7a402820` | the same word at the same address as `718a18c` |

## What is left, by size

At the census on `eed05d3`: 4263 bodies, 74230 words, 2875 refused (3.87%), 1643 distinct words, 112
classes. The twelve largest classes account for 1523 of the refused words:

```text
   248  0x53087eda  data processing (immediate)
   236  0xd3483f0b  data processing (immediate)
   208  0xd37f1914  data processing (immediate)
   147  0x6f00e400  SIMD and FP
   116  0x7200035f  data processing (immediate)
   103  0x7a421a82  data processing (register)
    97  0x93407c02  data processing (immediate)
    91  0xfa4a2120  data processing (register)
    75  0x3319199b  data processing (immediate)
    72  0xd50339bf  branch, exception or system
    72  0x39c0050c  loads and stores
    58  0x6f310484  SIMD and FP
```

The pair class the run met first, `10101101000`, is gone from that list: 272 words at `1fc66ae`,
none refused here. The image still stops on `0x7a402820`, in the `103` line above, before any of
this is reached a second time.

The print path itself is cheap: `main`, `lang_start_internal`, the stdio impl and `write` hold about
thirty refused words between them. The heavy functions reachable from `main` are
`std::sys::pal::unix::...` (branch/system x21, data processing x17, x16, x5, x3, x2, x1) and
`__lock` / `__unlock` (loads and stores x8, x3) - the pthread and lock paths std touches while it
initialises, not while it prints.

## What a run costs at this head

Measured on `eed05d3`, 9 repetitions each, on the machine this was written on; the absolute times
mean nothing on another machine, and the counts do:

| | median | what it is |
| --- | --- | --- |
| layout | 5.0 ms | parse the ELF, map the address space, build the code map of 4263 bodies |
| run | 71.1 ms | layout plus the run, until the engine refuses at `0x264bc0` |
| census | 20.9 ms | all 4263 bodies translated statically, the whole decode surface |

The run's counts at the moment it stopped: `bodies=4263 translations=4 entries=1 syscalls=0`. Four
call targets were translated and the emulator entered the engine once; the refusal is inside that
first entry, so nothing the guest asks for was ever answered. The code map is built before anything
runs, which is why its 4263 bodies are all there while the run has translated four.

Two engine batches have landed since the first baseline and the numbers have not moved: `4761edf`
measured 5.0 / 69.2 / 20.0 with the same counts, `718a18c` and `eed05d3` measure the same as each
other. The reason is the `entries` count. The run never leaves its first entry into the engine, so a
word decoded past the refusal costs nothing measurable here; the cost of a batch shows up only when
the run gets out of that entry and starts translating bodies it had not reached.

`entries` counts the emulator's own entries into the engine - once for the process and once for every
supervisor call it came back from - and is not a count of translated blocks entered. A unit chains
its blocks without returning to the emulator and the engine reports no count for that, so the only
block-level number available from outside is the number of bodies in the code map.

```sh
scripts/measure-image.sh /path/to/hello_aarch64
```

## Reproducing

```sh
scripts/probe-real-image.sh /path/to/hello_aarch64
```

prints the census and then where the run stops, in one command.
