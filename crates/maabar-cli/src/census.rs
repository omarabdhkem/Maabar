//! Count the words of an image the engine's decoder refuses.
//!
//! One wall at a time is how a real image is brought up, but it is a slow way to
//! find out how many walls there are. This walks every word of every function
//! body and asks the engine's own `decode` about it, then prints what it refused,
//! grouped by word, with a count and the first address. It is a census, not a
//! plan: a body can hold a literal pool, and a data word is not an instruction,
//! so a refused word here is a candidate wall rather than a proven one.

use std::collections::BTreeMap;
use std::process::ExitCode;

/// One refused class: family and reason, and the bits that identify the class.
type Class = (String, u32);
/// What a class costs: count, first address, first symbol, example word.
type Evidence = (usize, u64, String, u32);

use maabar_core::Image;
use translation_core::arm64::decode;

/// The major family a word belongs to, from bits 28-25 of the encoding.
///
/// This is the top level of the architecture's own encoding table, so it is a
/// fact about the word rather than a guess about the instruction: a class here
/// says which part of the decoder has to grow, not which mnemonic it is.
fn family(word: u32) -> &'static str {
    match (word >> 25) & 0xf {
        0b1000 | 0b1001 => "data processing (immediate)",
        0b1010 | 0b1011 => "branch, exception or system",
        0b0100 | 0b0110 | 0b1100 | 0b1110 => "loads and stores",
        0b0101 | 0b1101 => "data processing (register)",
        0b0111 | 0b1111 => "data processing (SIMD and FP)",
        _ => "unallocated or reserved",
    }
}

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let Some(path) = arguments.next() else {
        eprintln!("usage: maabar-census <image.elf>");
        return ExitCode::FAILURE;
    };
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("{path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let image = match Image::parse(&bytes) {
        Ok(image) => image,
        Err(error) => {
            eprintln!("{path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let bodies = match image.function_bodies() {
        Ok(bodies) => bodies,
        Err(error) => {
            eprintln!("{path}: {error}");
            return ExitCode::FAILURE;
        }
    };

    let tsv = arguments.next().as_deref() == Some("--tsv");
    let mut words = 0usize;
    let mut refused = 0usize;
    let mut distinct: BTreeMap<u32, usize> = BTreeMap::new();
    // Grouped by encoding class rather than by exact word: the registers and
    // immediates inside a word differ from site to site, and a list of 4000
    // distinct words is not a list of 4000 problems.
    let mut reasons: BTreeMap<Class, Evidence> = BTreeMap::new();
    for body in &bodies {
        for (index, chunk) in body.bytes.as_chunks::<4>().0.iter().enumerate() {
            let word = u32::from_le_bytes(*chunk);
            words += 1;
            if let Err(error) = decode(word, index * 4) {
                refused += 1;
                let reason = match &error {
                    translation_core::TranslationError::UnsupportedInstruction { .. } => {
                        "unsupported instruction".to_owned()
                    }
                    translation_core::TranslationError::UnsupportedRegister {
                        register, ..
                    } => {
                        format!("unsupported register X{register}")
                    }
                    other => format!("{other:?}"),
                };
                let address = body.address + (index as u64) * 4;
                *distinct.entry(word).or_insert(0) += 1;
                let class = word >> 21;
                let entry = reasons
                    .entry((format!("{} ({reason})", family(word)), class))
                    .or_insert((0, address, body.name.clone(), word));
                entry.0 += 1;
            }
        }
    }

    if tsv {
        println!(
            "address\tword_hex\tfamily\tsymbol\tbits31_25\tbits24_21\tbits20_16\tbits15_10\tbits9_5\tbits4_0\treason"
        );
        for body in &bodies {
            for (index, chunk) in body.bytes.as_chunks::<4>().0.iter().enumerate() {
                let word = u32::from_le_bytes(*chunk);
                let reason = match decode(word, index * 4) {
                    Ok(_) => continue,
                    Err(translation_core::TranslationError::UnsupportedInstruction { .. }) => {
                        "unsupported instruction".to_owned()
                    }
                    Err(translation_core::TranslationError::UnsupportedRegister {
                        register,
                        ..
                    }) => {
                        format!("unsupported register X{register}")
                    }
                    Err(other) => format!("{other:?}"),
                };
                let address = body.address + (index as u64) * 4;
                println!(
                    "0x{address:x}\t0x{word:08x}\t{}\t{}\t{:07b}\t{:04b}\t{}\t{}\t{}\t{}\t{reason}",
                    family(word),
                    body.name,
                    (word >> 25) & 0x7f,
                    (word >> 21) & 0xf,
                    (word >> 16) & 0x1f,
                    (word >> 10) & 0x3f,
                    (word >> 5) & 0x1f,
                    word & 0x1f
                );
            }
        }
        return ExitCode::SUCCESS;
    }
    println!(
        "{} bodies, {words} words, {refused} refused ({:.2}%), {} distinct word(s), {} class(es)",
        bodies.len(),
        if words == 0 {
            0.0
        } else {
            refused as f64 / words as f64 * 100.0
        },
        distinct.len(),
        reasons.len()
    );
    let mut rows: Vec<(Class, Evidence)> = reasons.into_iter().collect();
    rows.sort_by_key(|(_, evidence)| std::cmp::Reverse(evidence.0));

    let mut by_family: BTreeMap<&str, usize> = BTreeMap::new();
    for ((class, _), (count, ..)) in &rows {
        *by_family.entry(class.as_str()).or_insert(0) += count;
    }
    println!();
    println!("by family:");
    let mut families: Vec<(&str, usize)> = by_family.into_iter().collect();
    families.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    for (family, count) in families {
        println!("{count:>6}  {family}");
    }
    println!();
    let total = refused;
    let mut shown = 0usize;
    let classes = rows.len();
    println!("class (bits 31..21)   count  example     first at    in");
    for ((class, prefix), (count, address, symbol, word)) in rows.into_iter().take(40) {
        shown += count;
        let mut name: String = symbol.chars().take(34).collect();
        if name.len() < symbol.len() {
            name.push('…');
        }
        println!(
            "{:011b}   {count:>6}  0x{word:08x}  0x{address:08x}  {class}, {name}",
            prefix
        );
    }
    println!(
        "the 40 classes above cover {shown} of {total} refused words in {classes} classes; \
         the rest are the long tail"
    );
    ExitCode::SUCCESS
}
