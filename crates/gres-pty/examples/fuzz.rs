//! Cible de fuzzing de `gres-pty`, maison et déterministe : un terminal
//! servi à des clients hostiles (trames au hasard ou presque valides,
//! étiquettes inventées, poignées en trop) et à un clavier au hasard,
//! pendant un temps donné. Toute panique est un défaut, comme toute
//! réponse illisible, toute réponse qui ne correspond pas à sa demande,
//! toute sortie des bornes.
//!
//! Usage : `cargo run --release -p gres-pty --example fuzz -- [secondes]
//! [graine de départ]` ; un échec dit la graine qui le rejoue (`0 graine` :
//! ce seul cas).

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::time::{Duration, Instant};

use gres_essai::{Rng, failure, hostile};
use gres_pty::session::{CLIENT_TAG, CLIENTS_MAX};
use gres_pty::wire::{FRAME_MAX, HEADER, Reply, Request, VERSION};
use gres_pty::{Session, Winsize, bits};

/// Un cas : une session et une suite d'événements tirés au hasard.
fn case(rng: &mut Rng) {
    let mut session = Session::new();
    let mut tags = vec![0u64];
    let mut sink = |_: &[u8]| {};
    for _ in 0..rng.index(200) {
        match rng.index(8) {
            0..=4 => {
                let mut frame = vec![0u8; rng.index(FRAME_MAX + 4)];
                rng.fill(&mut frame);
                if frame.len() >= HEADER && rng.chance(3, 4) {
                    frame[0] = (rng.byte() & 0x0F) | if rng.chance(1, 4) { 0x80 } else { 0 };
                    frame[1] = VERSION;
                    frame[2] = 0;
                    frame[3] = 0;
                    if rng.chance(1, 2) {
                        let arg = hostile::absurd(rng, 9) as u32;
                        frame[4..8].copy_from_slice(&arg.to_le_bytes());
                    }
                    if rng.chance(1, 2) {
                        frame.truncate(HEADER + rng.index(24));
                    }
                }
                let tag = if rng.chance(1, 6) {
                    rng.next_u64()
                } else {
                    tags[rng.index(tags.len())]
                };
                let mut out = [0u8; FRAME_MAX];
                let served = session.serve(tag, &frame, rng.index(5), &mut out, &mut sink);
                let reply = Reply::decode(&out[..served.len]).expect("réponse illisible");
                if let Ok(request) = Request::decode(&frame) {
                    assert!(reply.answers(&request), "{request:?} → {reply:?}");
                }
                if let Some(attached) = served.attached {
                    assert!(attached.slot < CLIENTS_MAX && attached.tag & CLIENT_TAG != 0);
                    tags.push(attached.tag);
                }
            }
            5 => {
                let mut keys = vec![0u8; rng.index(64)];
                rng.fill(&mut keys);
                session.key(&keys, &mut sink);
            }
            6 => session.resize(Winsize {
                rows: rng.below(1000) as u16,
                cols: rng.below(1000) as u16,
                xpixel: 0,
                ypixel: 0,
            }),
            _ if rng.chance(1, 30) => session.hang_up(),
            _ => {}
        }
        session.take_notifications(|slot, b| {
            assert!(slot < CLIENTS_MAX && b & !bits::ALL == 0);
        });
        session.take_released(|r| assert!(r.slot < CLIENTS_MAX && r.bits & !bits::ALL == 0));
        assert!(session.clients() <= CLIENTS_MAX);
        assert!(session.discipline().consistent());
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let seconds: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(10);
    let first: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    // Zéro seconde : rejoue le seul cas de la graine donnée.
    if seconds == 0 {
        case(&mut Rng::new(first));
        println!("pty-fuzz : cas de graine {first} rejoué, aucun défaut");
        return;
    }
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut seed = first;
    while Instant::now() < end {
        for _ in 0..100 {
            let outcome = std::panic::catch_unwind(|| case(&mut Rng::new(seed)));
            if outcome.is_err() {
                eprintln!("{} ; rejouer : fuzz 0 {seed}", failure("pty-fuzz", seed));
                std::process::exit(1);
            }
            seed += 1;
        }
    }
    println!(
        "pty-fuzz : {} cas en {seconds} s, aucun défaut",
        seed - first
    );
}
