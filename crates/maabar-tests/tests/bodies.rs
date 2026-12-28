//! One body per address, and no body that runs into the next one.
//!
//! The engine's code map refuses two regions that overlap, and a real image's
//! symbol table asks for exactly that: a folded generic instantiation leaves
//! several function symbols at one address, and a declared size can run past the
//! address of the symbol that follows. Both are the loader's problem to settle,
//! and both are settled the same way a kernel settles them: the address is the
//! fact, and the size is a hint.

mod common;

use common::{Load, PF_R, PF_X, Sym, elf_with_symbols};

use maabar_core::Image;
use translation_core::CodeMap;

const CODE: [u8; 0x20] = [0xd6; 0x20]; // `ret` in every word

/// `ret`, `svc #0`, `ret`, `brk #7`, `ret`, then `ret` to the end.
const WITH_EXCEPTIONS: [u8; 0x20] = [
    0xc0, 0x03, 0x5f, 0xd6, // ret
    0x01, 0x00, 0x00, 0xd4, // svc #0
    0xc0, 0x03, 0x5f, 0xd6, // ret
    0xe0, 0x00, 0x20, 0xd4, // brk #7
    0xc0, 0x03, 0x5f, 0xd6, // ret
    0xc0, 0x03, 0x5f, 0xd6, //
    0xc0, 0x03, 0x5f, 0xd6, //
    0xc0, 0x03, 0x5f, 0xd6, //
];

fn code_load() -> Load<'static> {
    Load {
        vaddr: 0x2000,
        offset: 0x200,
        file_bytes: &CODE,
        memory_size: 0x20,
        flags: PF_R | PF_X,
        align: 0,
    }
}

fn exception_load() -> Load<'static> {
    Load {
        vaddr: 0x2000,
        offset: 0x200,
        file_bytes: &WITH_EXCEPTIONS,
        memory_size: 0x20,
        flags: PF_R | PF_X,
        align: 0,
    }
}

#[test]
fn two_symbols_at_one_address_are_one_body() {
    // A folded instantiation: two names, one address, one body of code.
    let bytes = elf_with_symbols(
        0x2000,
        &[code_load()],
        &[
            Sym {
                name: "first",
                value: 0x2000,
                size: 0x10,
            },
            Sym {
                name: "second",
                value: 0x2000,
                size: 0x10,
            },
        ],
    );
    let image = Image::parse(&bytes).expect("parse");
    let bodies = image.function_bodies().expect("bodies");
    assert_eq!(bodies.len(), 1, "one address is one body");
    assert_eq!(
        bodies[0].name, "first",
        "the first name in the table names it"
    );
    assert_eq!(bodies[0].bytes.len(), 0x10);
}

#[test]
fn a_declared_size_past_the_next_symbol_is_clamped_to_it() {
    // `wide` declares 0x40 bytes but `narrow` starts 0x10 after it: the address
    // wins, so the two bodies do not overlap and both fit the code map.
    let bytes = elf_with_symbols(
        0x2000,
        &[code_load()],
        &[
            Sym {
                name: "wide",
                value: 0x2000,
                size: 0x40,
            },
            Sym {
                name: "narrow",
                value: 0x2010,
                size: 0x10,
            },
        ],
    );
    let image = Image::parse(&bytes).expect("parse");
    let bodies = image.function_bodies().expect("bodies");
    assert_eq!(bodies.len(), 2);
    assert_eq!(
        bodies[0].bytes.len(),
        0x10,
        "wide stops where narrow starts"
    );
    assert_eq!(bodies[1].address, 0x2010);
    assert_eq!(bodies[1].bytes.len(), 0x10);

    let mut map = CodeMap::new();
    for body in &bodies {
        map.insert(body.address, body.bytes.clone())
            .unwrap_or_else(|error| panic!("{} at 0x{:x}: {error}", body.name, body.address));
    }
}

#[test]
fn an_image_with_aliases_and_wide_sizes_still_fits_the_code_map() {
    // The shape a real image has: an alias at one address and a declared size
    // that runs past the next symbol. Both are settled here, and the map takes
    // the result.
    let bytes = elf_with_symbols(
        0x2000,
        &[code_load()],
        &[
            Sym {
                name: "wide",
                value: 0x2000,
                size: 0x40,
            },
            Sym {
                name: "wide_alias",
                value: 0x2000,
                size: 0x40,
            },
            Sym {
                name: "narrow",
                value: 0x2010,
                size: 0x10,
            },
        ],
    );
    let image = Image::parse(&bytes).expect("parse");
    let bodies = image.function_bodies().expect("bodies");
    assert_eq!(bodies.len(), 2, "the alias is not a second body");
    let mut map = CodeMap::new();
    for body in &bodies {
        map.insert(body.address, body.bytes.clone())
            .expect("no overlap");
    }
}

#[test]
fn a_body_is_split_after_every_exception_instruction() {
    // A supervisor call is where the guest leaves translated code and comes
    // back, and the engine enters only an address the map holds. So the
    // instruction after each one starts a body of its own, named by its offset
    // into the function it came from.
    let bytes = elf_with_symbols(
        0x2000,
        &[exception_load()],
        &[Sym {
            name: "body",
            value: 0x2000,
            size: 0x20,
        }],
    );
    let image = Image::parse(&bytes).expect("parse");
    let bodies = image.function_bodies().expect("bodies");
    let segments: Vec<(String, u64, usize)> = bodies
        .iter()
        .map(|body| (body.name.clone(), body.address, body.bytes.len()))
        .collect();
    assert_eq!(
        segments,
        vec![
            ("body".to_owned(), 0x2000, 0x8),
            ("body+0x8".to_owned(), 0x2008, 0x8),
            ("body+0x10".to_owned(), 0x2010, 0x10),
        ],
        "a boundary after each of the two exception instructions, and none elsewhere"
    );
    let mut map = CodeMap::new();
    for body in &bodies {
        map.insert(body.address, body.bytes.clone())
            .unwrap_or_else(|error| panic!("{} at 0x{:x}: {error}", body.name, body.address));
    }
}

#[test]
fn a_body_with_no_exception_instruction_is_not_split() {
    let bytes = elf_with_symbols(
        0x2000,
        &[code_load()],
        &[Sym {
            name: "plain",
            value: 0x2000,
            size: 0x20,
        }],
    );
    let image = Image::parse(&bytes).expect("parse");
    let bodies = image.function_bodies().expect("bodies");
    assert_eq!(bodies.len(), 1, "nothing to split at");
    assert_eq!(bodies[0].bytes.len(), 0x20);
}
