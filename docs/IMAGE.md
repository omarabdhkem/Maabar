# The 5.1 MB image, read from the inside

What the emulator is being measured against is a static AArch64 musl binary: `hello_aarch64`,
5,130,736 bytes, built with

```sh
rustup target add aarch64-unknown-linux-musl
cat > hello.rs <<'RS'
fn main() { let v: u64 = (1..=10).sum(); println!("hello {v}"); std::process::exit(3); }
RS
rustc --target aarch64-unknown-linux-musl -C linker=rust-lld -C opt-level=1 hello.rs -o hello_aarch64
```

SHA-256 `6e0d1975b8304e80e39b5e2c3991090225f1bb290ec27b4b540138e0bf0f400d`. That recipe is what
reproduces the image every number in this document was measured on: the same size, the same hash,
and `hello 55` from a kernel. An earlier version of this section gave a different program
(`println!("hello from aarch64")`, no `opt-level`), which builds a 5,130,672-byte image that prints
different bytes - it is recorded here because a recipe that does not reproduce the image is a
number without a head. The `golden` test `the_record_is_what_a_kernel_still_does` checks the hash
against the ground-truth record, so a rebuilt image is reported as a different image.

It is not in this repository because it is five megabytes of somebody else's libc. Everything below
is read out of the file itself - its symbol table, its words and the census - not from memory of what
libc does.

## Status, 28 December 2026, engine `76d2f00`

The image does not print yet. Everything here was measured on the head named above, and the run repeats
exactly: two consecutive runs give the same line.

```
summary exit=none fault=GuestFault fault_address=0x7fff00001006 steps=3824 translations=19 entries=5 syscalls=4 out_bytes=0 err_bytes=0
```

Four supervisor calls are answered - `set_tid_address`, `ppoll`, and two `openat` calls for `/dev/null`
returning descriptors 3 and 4 - and the run stops on a data access six bytes past the end of the page
mapped above the initial stack pointer. The stack pointer is healthy throughout.

The stack-pointer ring now records writebacks as well, and it shows the frames going in and out cleanly:
`0x25e340` to `0x7ffefffffe40`, `0x25e3a4` to `0x7ffeffffffd0`, `0x25e468`, `0x25e474` to
`0x7fff00000000`. Nothing raises the stack pointer past the top of the stack.

The open question is one register. At the `ppoll` the guest has `X19 = 0x7ffeffffffb8`, a stack address,
where the loop at `0x25e358` uses `X19` as an index against the constant 24; the loop then steps by eight
through the argument block and off the end of the page. The auxiliary-vector walk leaves `X19` at zero and
the only calls between it and the poll setup are `bl 0x25e5b8`, whose whole body never touches `X19`, and
`bl 0x25e1d0`, which is a four-byte body that is nothing but `ret`.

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

## What moves the stack pointer, and what a scan for it has to include

A scan for words that write the stack pointer cannot look only for `rd == 31`. Three forms move it
without naming register 31 in that field:

- `sub sp, sp, #imm` and `add sp, sp, #imm`, where 31 is both `rd` and `rn`;
- `stp x29, x30, [sp, #-N]!` and `ldp x29, x30, [sp], #N`, the pre- and post-index pair forms, whose
  `rd` fields are 29 and 30 and which write the stack pointer through the addressing mode;
- `and sp, x0, #imm`, which is the stack-alignment instruction a real `_start` runs, and whose `rd` of
  31 means the stack pointer rather than the zero register.

The first form is the one an `rd == 31` scan finds. The other two are why a list built that way came
back short: `_start`'s own body ends with `ldp x29, x30, [sp], #16` at `0x2249d8`.

Two words on the print path that a first pass called read-modify-write are not: `0x88dffd08` is
`ldar w8, [x8]` and `0x089ffd28` is `stlrb w8, [x9]`, the acquire and release single-register forms.
Both are implemented on `0f7b102`, at every width, and `LDAPR` with them; the 64-bit RCpc encoding is
unallocated and refused by name. That leaves the SIMD move-immediate `0x6f00e400` as the only refusal
class on the direct path from `main` to `write`.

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
| `5a87ccc` | `0x264bf4` | `0xd50b7423` | branch, exception or system, class `11010101000` |
| `5dc0be3` | `0x264c1c` | `0xad820060` | loads and stores, class `10101101100` - the only word in it |
| `3df0c98` | `0x25e6b0` | `0xcb0103e1` | `static_init_tls`, register X31 where it means the stack pointer |
| `26357b3` | `0x265270` | `0xd51bd040` | `__set_thread_area`, the thread-pointer write |
| `e4b99da` | `0x25e4c4` | `svc #0`, call 96 | the run's first answered call, `set_tid_address` |
| `510476f` | - | guest fault, no address | the `br` dispatches; the fault's address is missing at the engine boundary |
| `6009909` | - | guest fault, no address, 553 steps | the guard, not the step budget |
| `5fe2379` | - | guest fault, no address, 553 steps | the guard is address-less by design; the interpreter replay does not fault at all |
| `663fb56` | `0x25e3d8` | `0xd63f0000`, `blr x0` | the body that died is `__libc_start_init`, which calls the init array through a register |
| `23f84a8` | `0x224b64` | `0x93407c02` | twelve bytes into `main`: musl's startup now runs |
| `6a042f8` | `0x26d0c4` | `0xc8a07c41` | `__aarch64_cas8_relax`, the image's first atomic |
| `422e431` | - | chain left at `0x40` | the CAS works; the chain then leaves translated code at an address in no region |
| `422e431` | `0x40` | data access at `0 + 0x40` | `SP` is zero across a `bl` to `__aarch64_cas8_relax`; `X29` holds a real stack address |
| `a73cc8a` | `0x40` | the same word at the same address | the variable shifts are not on this image's path |
| `0f7b102` | `0x40` | the same word at the same address | the stack pointer is zero on entry to the body after the call to `__aarch64_cas8_relax` (see STATE) |

## What is left, by size

At the census on `5dc0be3`: 4263 bodies, 74230 words, 2680 refused (3.61%), 1495 distinct words, 110
classes. The twelve largest classes account for 1439 of the refused words:

```text
   248  0x53087eda  data processing (immediate)
   236  0xd3483f0b  data processing (immediate)
   208  0xd37f1914  data processing (immediate)
   147  0x6f00e400  SIMD and FP
   116  0x7200035f  data processing (immediate)
    97  0x93407c02  data processing (immediate)
    75  0x3319199b  data processing (immediate)
    72  0xd50339bf  branch, exception or system
    72  0x39c0050c  loads and stores
    58  0x6f310484  SIMD and FP
    56  0x2f20a421  SIMD and FP
    54  0x2f08a484  SIMD and FP
```

Two classes the run met on its way are gone from that list: `10101101000` (the 128-bit pair, 272
words at `1fc66ae`) and `01111010010` (the register data-processing class, 103 words at `718a18c`).

The word the run stops on now is the smallest wall this image can present: class `10101101100`
holds exactly one word in the executable segments, `0xad820060`, and it appears once, at `0x264c1c`.
It is the indexed form of the pair whose offset form decodes two instructions earlier, `0xad010060`
at `0x264c18`.

The print path itself is cheap: `main`, `lang_start_internal`, the stdio impl and `write` hold about
thirty refused words between them. The heavy functions reachable from `main` are
`std::sys::pal::unix::...` (branch/system x21, data processing x17, x16, x5, x3, x2, x1) and
`__lock` / `__unlock` (loads and stores x8, x3) - the pthread and lock paths std touches while it
initialises, not while it prints.

## What a run costs at this head

Measured on `5a87ccc`, 9 repetitions each, on the machine this was written on; the absolute times
mean nothing on another machine, and the counts do:

| | median | what it is |
| --- | --- | --- |
| layout | 5.3 ms | parse the ELF, map the address space, build the code map of 4263 bodies |
| run | 70.6 ms | layout plus the run, until the engine refuses at `0x264bf4` |
| census | 19.5 ms | all 4263 bodies translated statically, the whole decode surface |

The run's counts at the moment it stopped: `bodies=4263 translations=4 entries=1 syscalls=0`. Four
call targets were translated and the emulator entered the engine once; the refusal is inside that
first entry, so nothing the guest asks for was ever answered. The code map is built before anything
runs, which is why its 4263 bodies are all there while the run has translated four.

Four engine batches have landed since the first baseline and the numbers have not moved: `4761edf`
measured 5.0 / 69.2 / 20.0, `718a18c` 5.0 / 71.1 / 20.9, `eed05d3` the same as `718a18c`, and
`5a87ccc` 5.3 / 70.6 / 19.5 - all with the same counts. The reason is the `entries` count. The run
never leaves its first entry into the engine, so a word decoded past the refusal costs nothing
measurable here; the cost of a batch shows up only when the run gets out of that entry and starts
translating bodies it had not reached.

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
