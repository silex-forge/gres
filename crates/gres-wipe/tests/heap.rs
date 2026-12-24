//! `WipeOnFree` posé comme allocateur du programme d'essai, au-dessus de
//! l'allocateur témoin (`spy`) : tout bloc rendu arrive nul au témoin, sans
//! qu'aucun code n'efface rien lui-même.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

mod spy;

use std::hint::black_box;

use gres_wipe::WipeOnFree;
use spy::{BARE, PAINTED, Spy, freed_zero};

#[global_allocator]
static HEAP: WipeOnFree<Spy> = WipeOnFree::new(Spy);

const SECRET: u8 = 0xA5;

#[inline(never)]
fn forgotten(size: usize) {
    let mut block = vec![SECRET; size];
    black_box(block.as_mut_slice());
}

#[test]
fn every_freed_block_is_wiped_first() {
    let size = PAINTED;
    forgotten(size);
    assert_eq!(freed_zero(size), Some(true));
}

/// Un bloc dont la capacité n'a jamais été remplie : il est effacé en
/// entier sans être lu. Sous Miri, le témoin relit chaque octet : un seul
/// resté non initialisé serait une erreur.
#[test]
fn a_partly_uninitialised_block_is_wiped_without_being_read() {
    let size = BARE;
    let mut block: Vec<u8> = Vec::with_capacity(size);
    block.extend_from_slice(b"debut");
    drop(block);
    assert_eq!(freed_zero(size), Some(true));
}

/// Un vecteur qui grandit rend son ancien bloc : il passe par `dealloc`,
/// donc effacé (agrandissement jamais délégué tel quel à l'allocateur du
/// dessous).
#[test]
fn a_block_left_by_a_growth_is_wiped() {
    let size = PAINTED + 1;
    let mut line = vec![SECRET; size];
    line.push(SECRET);
    assert_eq!(freed_zero(size), Some(true));
    assert_eq!(line, vec![SECRET; size + 1], "contenu gardé");
}

/// Un bloc demandé nul l'est : la demande descend telle quelle (le témoin
/// peint d'octets non nuls les blocs demandés sans cette exigence).
#[test]
fn a_zeroed_allocation_is_zeroed() {
    let block = vec![0_u8; PAINTED + 2];
    assert!(black_box(&block).iter().all(|&byte| byte == 0));
}

#[test]
fn the_wrapped_allocator_is_reachable() {
    let _: &Spy = HEAP.inner();
}

/// Blocs de toutes petites tailles et de tous alignements : l'effacement
/// reste dans le bloc (Miri le vérifie, et l'allocateur du système s'en
/// apercevrait).
#[test]
fn small_blocks_of_every_size_and_alignment_are_freed_cleanly() {
    for size in 1..=40 {
        drop(black_box(vec![SECRET; size]));
        drop(black_box(vec![0xA5A5_u16; size]));
        drop(black_box(vec![u64::MAX; size]));
        drop(black_box(vec![u128::MAX; size]));
    }
}
