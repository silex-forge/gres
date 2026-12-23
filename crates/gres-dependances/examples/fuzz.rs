//! Cible de fuzzing de `gres-dependances`, maison et déterministe (aucune
//! dépendance tierce) : des manifestes, des Cargo.toml, des Cargo.lock, des
//! expressions SPDX et des sorties de `git` mutés au hasard, pendant un
//! temps donné. Toute panique est un défaut ; tout manifeste accepté doit
//! tenir ses invariants et se réécrire sans rien perdre.
//!
//! Usage : `cargo run --release -p gres-dependances --example fuzz --
//! [secondes] [graine de départ]` ; un échec dit la graine qui le rejoue
//! (`0 graine` : ce seul cas).

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::time::{Duration, Instant};

use gres_dependances::git::{parse_ls_remote, version_key};
use gres_dependances::manifest::{parse, rewrite_pin, valid_sha};
use gres_dependances::{cargo, ordre, spdx};
use gres_essai::{Rng, failure, hostile};

const MANIFEST: &str = "format = 1
licence_depot = \"MIT OR Apache-2.0\"

[[dependance]]
nom = \"gres\"
url = \"https://github.com/silex-forge/gres\"
sha = \"a01418032cce52f65f500a68e2e8333540590ce4\"
version = \"0.4.1\"
licence = \"MIT OR Apache-2.0\"
nature = \"frere\"
chemins = [\"Cargo.toml\", \"services/x/Cargo.toml\"]

[[dependance]]
nom = \"rtw89\"
url = \"https://github.com/torvalds/linux\"
sha = \"fe3fe12750159b33dbc098e8ad13940f06a5123c\"
version = \"6.12\"
licence = \"GPL-2.0 OR BSD-3-Clause\"
nature = \"porte\"
chemins = [\"crates/quartz-rtw89\"]
correctifs = \"patches\"
";

const CARGO: &str = "[workspace.dependencies]
a = { git = \"https://github.com/silex-forge/gres\", rev = \"a01418032cce52f65f500a68e2e8333540590ce4\", features = [\"x\", \"y\"] }
b = { git = \"https://github.com/silex-forge/onyx.git\", tag = \"v0.13.0\", default-features = false }
c = { path = \"../c\" }
";

const LOCK: &str = "[[package]]
name = \"a\"
source = \"git+https://github.com/silex-forge/gres?rev=a01418032cce52f65f500a68e2e8333540590ce4#a01418032cce52f65f500a68e2e8333540590ce4\"
";

const GIT: &str = "a01418032cce52f65f500a68e2e8333540590ce4\tHEAD
159406444110e37f00109ae46b7d62cbb376e1b3\trefs/tags/v1.0.0
a01418032cce52f65f500a68e2e8333540590ce4\trefs/tags/v1.0.0^{}
";

/// Mute `base` : coupures, octets changés, insertions de ponctuation, retraits.
fn mutate(rng: &mut Rng, base: &str) -> String {
    let mut bytes = base.as_bytes().to_vec();
    for _ in 0..rng.index(8) {
        match rng.index(4) {
            0 => bytes = hostile::truncated(rng, &bytes),
            1 if !bytes.is_empty() => {
                let at = rng.index(bytes.len());
                bytes[at] = rng.byte();
            }
            2 if !bytes.is_empty() => {
                let at = rng.index(bytes.len());
                bytes.insert(at, b"\"[]={}#\n \\\t,"[rng.index(12)]);
            }
            _ if !bytes.is_empty() => {
                let at = rng.index(bytes.len());
                bytes.remove(at);
            }
            _ => {}
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Un cas : tout ce que la brique lit, sur une entrée hostile.
fn case(rng: &mut Rng) {
    let text = mutate(rng, MANIFEST);
    if let Ok(manifest) = parse(&text) {
        assert!(!manifest.dependencies.is_empty());
        for dep in &manifest.dependencies {
            assert!(
                valid_sha(&dep.sha)
                    && !dep.name.starts_with('-')
                    && dep.url.starts_with("https://")
            );
            assert!(spdx::parse(&dep.licence).is_ok());
            // Réécrire vers un SHA valide garde un manifeste lisible, autrement identique.
            let rewritten = rewrite_pin(
                &text,
                &dep.name,
                "0123456789abcdef0123456789abcdef01234567",
                "9.9.9",
            )
            .unwrap();
            let again = parse(&rewritten).unwrap();
            assert_eq!(again.dependencies.len(), manifest.dependencies.len());
            let changed = again
                .dependencies
                .iter()
                .find(|d| d.name == dep.name)
                .unwrap();
            assert_eq!(changed.sha, "0123456789abcdef0123456789abcdef01234567");
        }
    }
    let cargo_text = mutate(rng, CARGO);
    if let Ok(deps) = cargo::scan_manifest(&cargo_text) {
        for dep in deps {
            let _ = cargo::normalize_url(&dep.url);
            let _ = cargo::rewrite_pin(
                &cargo_text,
                &dep.url,
                "0123456789abcdef0123456789abcdef01234567",
            );
        }
    }
    for source in cargo::lock_sources(&mutate(rng, LOCK)) {
        assert!(valid_sha(&source.sha));
    }
    let _ = spdx::parse(&mutate(
        rng,
        "(MIT OR Apache-2.0) AND GPL-2.0 WITH Classpath-exception-2.0",
    ));
    let _ = version_key(&mutate(rng, "v10.20.30"));
    let git = mutate(rng, GIT);
    for r in parse_ls_remote(git.as_bytes()) {
        assert!(valid_sha(&r.sha) && !r.name.starts_with('-'));
    }
    let mut raw = vec![0u8; rng.index(400)];
    rng.fill(&mut raw);
    let _ = parse_ls_remote(&raw);
    let mut graph = ordre::Graph::new();
    for _ in 0..rng.index(12) {
        let from = format!("d{}", rng.index(6));
        let to = format!("d{}", rng.index(6));
        graph.entry(to.clone()).or_default();
        graph.entry(from).or_default().insert(to);
    }
    if let Ok(order) = ordre::order(&graph) {
        // Chaque dépôt vient après ses dépendances (hors auto-référence, refusée).
        for (node, deps) in &graph {
            let at = order.iter().position(|n| n == node).unwrap();
            assert!(
                deps.iter()
                    .all(|d| order.iter().position(|n| n == d).unwrap() < at)
            );
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let seconds: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(10);
    let first: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    // Zéro seconde : rejoue le seul cas de la graine donnée.
    if seconds == 0 {
        case(&mut Rng::new(first));
        println!("dependances-fuzz : cas de graine {first} rejoué, aucun défaut");
        return;
    }
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut seed = first;
    let mut cases = 0u64;
    while Instant::now() < end {
        for _ in 0..200 {
            let outcome = std::panic::catch_unwind(|| case(&mut Rng::new(seed)));
            if outcome.is_err() {
                eprintln!("{}", failure("dependances-fuzz", seed));
                std::process::exit(1);
            }
            seed += 1;
            cases += 1;
        }
    }
    println!("dependances-fuzz : {cases} cas, aucun défaut");
}
