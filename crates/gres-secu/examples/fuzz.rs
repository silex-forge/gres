//! Cible de fuzzing de `gres-secu`, maison et déterministe (aucune
//! dépendance tierce) : des programmes de lecture tirés au hasard sur des
//! octets tirés au hasard, pendant un temps donné. Toute panique est un
//! défaut ; chaque refus doit laisser le curseur en place.
//!
//! Usage : `cargo run --release -p gres-secu --example fuzz -- [secondes]
//! [graine de départ]` ; un échec dit la graine qui le rejoue (`0 graine` :
//! ce seul cas).

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::time::{Duration, Instant};

use gres_essai::{Rng, failure, hostile};
use gres_secu::{
    Budget, Depth, Reader, Span, align_up, aligned, array_at, first_overlap, slice, u64_be_at,
    utf8, utf16_le, utf16_to_utf8, utf16_until_nul,
};

/// Un cas : tout ce que la brique offre, sur une entrée hostile.
fn case(rng: &mut Rng) {
    let mut bytes = vec![0u8; rng.index(300)];
    rng.fill(&mut bytes);
    let mut reader = Reader::new(&bytes);
    for _ in 0..rng.index(40) {
        let before = reader;
        let n = if rng.chance(1, 4) {
            hostile::absurd(rng, 64) as usize
        } else {
            rng.index(20)
        };
        let refused = match rng.index(9) {
            0 => reader.u8().is_err(),
            1 => reader.u16_be().is_err(),
            2 => reader.u32_le().is_err(),
            3 => reader.u64_be().is_err(),
            4 => reader.bytes(n).is_err(),
            5 => reader.skip(n).is_err(),
            6 => reader.sub(n).is_err(),
            7 => reader.tag(&bytes[..n.min(bytes.len())]).is_err(),
            _ => reader.array::<5>().is_err(),
        };
        if refused {
            assert_eq!(reader, before, "un refus a déplacé le curseur");
        }
        assert!(reader.position() <= bytes.len());
        assert_eq!(reader.remaining() + reader.position(), bytes.len());
    }
    let at = hostile::absurd(rng, 64);
    let len = hostile::absurd(rng, 64);
    if let Ok(part) = slice(&bytes, at, len) {
        assert_eq!(part.len() as u64, len);
    }
    let _ = array_at::<7>(&bytes, at as usize);
    let _ = u64_be_at(&bytes, rng.index(310));
    let _ = aligned(at, len);
    let _ = align_up(at, len);
    let mut spans = [Span::new(0, 0).unwrap(); 6];
    for span in &mut spans {
        if let Ok(s) = Span::new(rng.below(100), rng.below(30)) {
            *span = s;
        }
    }
    if let Some((i, j)) = first_overlap(&spans) {
        assert!(i < j && spans[i].overlaps(&spans[j]));
    }
    let _ = Span::inclusive(at, len);
    let mut units = [0u16; 64];
    if let Ok(count) = utf16_le(&bytes[..bytes.len().min(128)], &mut units) {
        let mut out = [0u8; 96];
        if let Ok(text) = utf16_to_utf8(utf16_until_nul(&units[..count]), &mut out) {
            assert!(text.len() <= 96);
        }
    }
    let _ = utf8(&bytes, rng.index(300));
    let mut budget = Budget::new(rng.below(50));
    while budget.take(rng.below(7)).is_ok() && budget.left() > 0 {}
    let mut depth = Depth::new(rng.below(8) as u32);
    while let Ok(next) = depth.enter() {
        depth = next;
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let seconds: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(10);
    let first: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    // Zéro seconde : rejoue le seul cas de la graine donnée.
    if seconds == 0 {
        case(&mut Rng::new(first));
        println!("secu-fuzz : cas de graine {first} rejoué, aucun défaut");
        return;
    }
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut seed = first;
    while Instant::now() < end {
        for _ in 0..1000 {
            let outcome = std::panic::catch_unwind(|| case(&mut Rng::new(seed)));
            if outcome.is_err() {
                eprintln!("{} ; rejouer : fuzz 0 {seed}", failure("secu-fuzz", seed));
                std::process::exit(1);
            }
            seed += 1;
        }
    }
    println!(
        "secu-fuzz : {} cas en {seconds} s, aucun défaut",
        seed - first
    );
}
