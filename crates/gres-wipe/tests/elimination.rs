//! L'effacement n'est pas retiré par le compilateur, là où un `fill(0)`
//! l'est. L'essai compile la sonde `tests/sonde/sonde.rs` (qui inclut le
//! `raw.rs` de la brique tel quel) avec le `rustc` du dépôt, optimisée
//! (`opt-level = 3`), et lit le code intermédiaire de LLVM **après**
//! optimisation.
//!
//! Ce que cela prouve, pour ce compilateur et cette cible : sur une clé de
//! pile qui n'est plus lue, le `fill(0)` du témoin a disparu (aucune
//! écriture de zéro ne reste), et les écritures de la brique sont toutes
//! là, volatiles, une par octet ou par mot de la zone (comptées), suivies
//! de la barrière, alors même que l'optimiseur voit tout le code (la brique
//! est fondue dans l'appelant, comme sous LTO).
//!
//! Ce que cela ne prouve pas : le code machine lui-même (LLVM s'engage à
//! garder une écriture volatile jusqu'au bout ; l'assembleur de la sonde a
//! été relu à la main, voir le CHANGELOG de la 0.7.0, pas par cet essai),
//! un autre compilateur, une autre cible, ni que la zone couverte est la
//! bonne (ce sont les essais `wipe`, `liberation` et `heap`).
//!
//! Hors Miri : l'essai lance un compilateur.
#![cfg(not(miri))]
#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::path::Path;
use std::process::Command;

/// Le code intermédiaire optimisé de la sonde. Un fichier de sortie par
/// essai (`tag`) : les essais tournent en même temps.
fn optimised_probe(tag: &str) -> String {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sonde/sonde.rs");
    let output = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sonde-{tag}.ll"));
    let rustc = Command::new("rustc")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--crate-name",
            "sonde",
        ])
        .args([
            "-C",
            "opt-level=3",
            "--emit=llvm-ir",
            "--cap-lints",
            "allow",
            "-o",
        ])
        .arg(&output)
        .arg(&source)
        .output()
        .expect("rustc se lance");
    assert!(
        rustc.status.success(),
        "la sonde ne compile pas : {}",
        String::from_utf8_lossy(&rustc.stderr)
    );
    std::fs::read_to_string(&output).expect("code intermédiaire lu")
}

/// Les instructions de la fonction `name` de la sonde.
fn body<'a>(ir: &'a str, name: &str) -> Vec<&'a str> {
    let symbol = format!("5sonde{}{name}", name.len());
    let lines: Vec<&str> = ir
        .lines()
        .skip_while(|line| !(line.starts_with("define ") && line.contains(&symbol)))
        .take_while(|line| *line != "}")
        .collect();
    assert!(!lines.is_empty(), "fonction `{name}` absente de la sonde");
    lines
}

/// Une écriture de zéro, volatile ou non, sous toutes les formes que LLVM
/// lui donne : `store … 0, ptr …`, `store <16 x i8> zeroinitializer, ptr …`
/// (vecteur ou tableau), ou un `memset` de valeur nulle.
fn writes_zero(line: &str) -> bool {
    let line = line.trim_start();
    let store = line.starts_with("store ")
        && (line.contains(" 0, ptr ") || line.contains(" zeroinitializer, ptr "));
    let memset = line.contains("@llvm.memset") && line.contains(", i8 0, ");
    store || memset
}

/// Toute écriture en mémoire, quelle qu'en soit la valeur.
fn writes(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("store ")
        || ["@llvm.memset", "@llvm.memcpy", "@llvm.memmove"]
            .iter()
            .any(|call| line.contains(call))
}

/// Ce que la fonction écrit encore après avoir lu sa clé (l'appel à `sum`
/// de la sonde).
fn writes_after_the_read<'a>(body: &[&'a str]) -> Vec<&'a str> {
    let read = body
        .iter()
        .position(|line| line.contains(" call ") && line.contains("5sonde3sum"))
        .expect("la sonde lit sa clé par `sum`");
    body[read + 1..]
        .iter()
        .copied()
        .filter(|line| writes(line))
        .collect()
}

/// Octets écrits par une écriture volatile de zéro (`i8` : 1, `i64` : 8).
fn volatile_bytes(line: &str) -> usize {
    let line = line.trim_start();
    if line.starts_with("store volatile i8 0, ptr ") {
        1
    } else if line.starts_with("store volatile i64 0, ptr ") {
        8
    } else {
        0
    }
}

/// Le témoin : son `fill(0)` a été retiré, et plus rien n'est écrit après
/// la lecture de la clé, sous quelque forme que ce soit. S'il ne l'est
/// plus, les essais de ce fichier ne montrent plus rien, et celui-ci échoue
/// pour le dire.
#[test]
fn the_plain_fill_is_removed() {
    let ir = optimised_probe("temoin");
    let naive = body(&ir, "naive");
    let left = writes_after_the_read(&naive);
    assert!(left.is_empty(), "le témoin n'a pas été optimisé : {left:?}");
    let zeroes: Vec<_> = naive.iter().filter(|line| writes_zero(line)).collect();
    assert!(
        zeroes.is_empty(),
        "le témoin écrit encore des zéros : {zeroes:?}"
    );
}

/// L'essai de l'essai : le témoin ne passe pas à tort si un LLVM futur
/// garde le `fill(0)` sous une autre forme qu'aujourd'hui.
#[test]
fn a_fill_kept_under_any_shape_is_seen() {
    for kept in [
        "  store i8 0, ptr %key, align 8",
        "  store i64 0, ptr %0, align 8",
        "  store <16 x i8> zeroinitializer, ptr %key, align 8",
        "  store [67 x i8] zeroinitializer, ptr %key, align 8",
        "  store volatile i64 0, ptr %key, align 8",
        "  call void @llvm.memset.p0.i64(ptr align 8 %key, i8 0, i64 67, i1 false)",
        "  tail call void @llvm.memset.inline.p0.i64(ptr %key, i8 0, i64 67, i1 false)",
    ] {
        assert!(writes_zero(kept), "écriture de zéro non reconnue : {kept}");
        let body = [
            "define i8 @_ZN5sonde5naive17hE(i8 %seed) {",
            "  call void @llvm.memset.p0.i64(ptr %key, i8 %seed, i64 67, i1 false)",
            "  %sum = call fastcc i8 @_ZN5sonde3sum17hE(ptr %key)",
            kept,
            "  ret i8 %sum",
        ];
        assert_eq!(writes_after_the_read(&body), [kept]);
    }
    // Une écriture d'une autre valeur après la lecture se voit aussi ; le
    // remplissage d'avant la lecture, non.
    let body = [
        "  call void @llvm.memset.p0.i64(ptr %key, i8 %seed, i64 67, i1 false)",
        "  %sum = tail call i8 @_ZN5sonde3sum17hE(ptr %key)",
        "  call void @llvm.memcpy.p0.p0.i64(ptr %key, ptr @zeros, i64 67, i1 false)",
        "  store i8 %x, ptr %key, align 1",
    ];
    assert_eq!(writes_after_the_read(&body).len(), 2);
    assert!(!writes_zero(body[0]) && !writes_zero("  %a = load i8, ptr %key, align 1"));
    // Ce que l'essai de la brique compte, et rien d'autre.
    assert_eq!(volatile_bytes("  store volatile i64 0, ptr %a, align 8"), 8);
    assert_eq!(volatile_bytes("  store volatile i8 0, ptr %a, align 1"), 1);
    assert_eq!(volatile_bytes("  store i64 0, ptr %a, align 8"), 0);
    assert_eq!(
        volatile_bytes("  store volatile <16 x i8> zeroinitializer, ptr %a"),
        0
    );
}

/// La brique, dans les trois découpages (mots seuls ; mots et fin ; début,
/// mots et fin) : chaque octet de la zone est écrit par une écriture
/// volatile, aucune écriture de zéro n'est ordinaire, et la barrière suit.
#[test]
fn every_wiped_byte_is_a_volatile_write_followed_by_the_fence() {
    let ir = optimised_probe("brique");
    for (name, bytes) in [("wiped_words", 64), ("wiped_tail", 67), ("wiped_head", 66)] {
        let wiped = body(&ir, name);
        // Une seule suite d'instructions, sans saut : tout ce qui est écrit
        // ici s'exécute, et le compte ci-dessous est celui des octets.
        assert!(
            !wiped
                .iter()
                .any(|line| line.trim_start().starts_with("br ")),
            "{name} : la sonde n'est plus déroulée, le compte ne vaut rien"
        );
        for line in wiped.iter().filter(|line| writes_zero(line)) {
            assert!(
                volatile_bytes(line) > 0,
                "{name} : écriture de zéro ordinaire, ou d'une forme non comptée : {line}"
            );
        }
        let written: usize = wiped.iter().map(|line| volatile_bytes(line)).sum();
        assert_eq!(written, bytes, "{name} : octets écrits en volatile");
        let last = wiped
            .iter()
            .rposition(|line| writes_zero(line))
            .expect("une écriture");
        let fence = wiped
            .iter()
            .rposition(|line| line.trim_start().starts_with("fence "))
            .expect("la barrière est là");
        assert!(
            fence > last,
            "{name} : la barrière suit la dernière écriture"
        );
    }
}
