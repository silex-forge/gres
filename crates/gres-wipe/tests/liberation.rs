//! Ce que le tas reçoit quand un bloc effacé lui est rendu. Chaque fonction
//! remplit un bloc d'un motif, l'efface, puis le libère : l'allocateur
//! témoin (`spy`) note si le bloc lui arrive entièrement nul, capacité
//! comprise. C'est le seul moyen de regarder un bloc libéré sans
//! comportement indéfini.
//!
//! Cet essai ne montre pas que le compilateur aurait retiré une écriture
//! ordinaire à cet endroit : mesuré avec rustc 1.96.0, un `fill(0)` juste
//! avant une libération n'est pas retiré (il l'est sur la pile : c'est
//! l'essai `elimination`). Il montre que l'effacement couvre tout le bloc.
#![cfg(feature = "alloc")]
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

mod spy;

use std::hint::black_box;

use gres_wipe::{Wipe, Wiped};
use spy::{PAINTED, Spy, freed_zero};

#[global_allocator]
static HEAP: Spy = Spy;

const SECRET: u8 = 0xA5;

#[inline(never)]
fn wiped(size: usize) {
    let mut block = vec![SECRET; size];
    black_box(block.as_mut_slice());
    gres_wipe::wipe(&mut block);
}

#[test]
fn a_wiped_block_reaches_the_heap_zeroed() {
    let size = PAINTED + 1;
    wiped(size);
    assert_eq!(freed_zero(size), Some(true));
}

#[inline(never)]
fn wiped_words(size: usize) {
    let mut block = vec![0xA5A5_A5A5_u32; size / 4];
    black_box(block.as_mut_slice());
    gres_wipe::wipe_plain(&mut block);
}

#[test]
fn a_wiped_block_of_words_reaches_the_heap_zeroed() {
    let size = PAINTED + 4;
    wiped_words(size);
    assert_eq!(freed_zero(size), Some(true));
}

#[inline(never)]
fn guarded_vec(size: usize) {
    let mut block = Wiped::new(vec![SECRET; size]);
    black_box(block.expose_mut().as_mut_slice());
}

#[test]
fn a_guarded_vec_is_wiped_when_dropped() {
    let size = PAINTED + 2;
    guarded_vec(size);
    assert_eq!(freed_zero(size), Some(true));
}

#[inline(never)]
fn guarded_box() {
    let mut key = Wiped::new(Box::new([SECRET; PAINTED + 3]));
    black_box(key.expose_mut().as_mut_slice());
}

#[test]
fn a_guarded_boxed_key_is_wiped_when_dropped() {
    guarded_box();
    assert_eq!(freed_zero(PAINTED + 3), Some(true));
}

/// Un texte raccourci laisse sa fin derrière la longueur : effacer la
/// longueur ne suffit pas (le témoin voit le reste), la capacité si.
#[inline(never)]
fn shortened(size: usize, whole: bool) {
    let mut line = vec![SECRET; size];
    black_box(line.as_mut_slice());
    line.truncate(3);
    if whole {
        gres_wipe::wipe_vec(&mut line);
    } else {
        gres_wipe::wipe(&mut line);
    }
}

#[test]
fn wiping_the_length_leaves_the_tail_and_wiping_the_capacity_does_not() {
    shortened(PAINTED + 5, false);
    assert_eq!(freed_zero(PAINTED + 5), Some(false), "la fin est restée");
    shortened(PAINTED + 6, true);
    assert_eq!(freed_zero(PAINTED + 6), Some(true));
}

#[inline(never)]
fn spare_only(size: usize) {
    let mut line = vec![SECRET; size];
    black_box(line.as_mut_slice());
    line.truncate(3);
    gres_wipe::wipe_spare(&mut line);
    assert_eq!(line, [SECRET; 3], "le contenu ne change pas");
    line.as_mut_slice().wipe();
}

#[test]
fn wipe_spare_then_the_content_leaves_nothing() {
    let size = PAINTED + 7;
    spare_only(size);
    assert_eq!(freed_zero(size), Some(true));
}

#[inline(never)]
fn text(size: usize) {
    let mut phrase = String::with_capacity(size);
    phrase.extend(core::iter::repeat_n('x', size));
    black_box(phrase.as_mut_str());
    phrase.truncate(2);
    gres_wipe::wipe_string(&mut phrase);
    assert!(phrase.is_empty());
    assert_eq!(phrase.capacity(), size, "le bloc est gardé");
}

#[test]
fn wipe_string_wipes_the_whole_capacity() {
    let size = PAINTED + 8;
    text(size);
    assert_eq!(freed_zero(size), Some(true));
}

/// Grandir par `reserve` : l'ancien bloc est rendu nul, capacité entière
/// (la fin laissée par un raccourcissement comprise), et le contenu suit.
#[test]
fn reserve_wipes_the_block_it_leaves() {
    let size = PAINTED + 9;
    let mut line = vec![SECRET; size];
    line.truncate(size - 100);
    let before = line.as_ptr();
    gres_wipe::reserve(&mut line, 100);
    assert_eq!(line.as_ptr(), before, "assez de place : rien ne bouge");
    assert_eq!(freed_zero(size), None);
    gres_wipe::reserve(&mut line, 101);
    assert_eq!(freed_zero(size), Some(true), "ancien bloc effacé");
    assert_eq!(line, vec![SECRET; size - 100], "contenu gardé");
    assert!(line.capacity() >= size * 2, "au moins le double");
    assert!(line.capacity() - line.len() >= 101);
    // Bien plus que le double demandé : la demande l'emporte.
    let mut small = vec![SECRET; 4];
    gres_wipe::reserve(&mut small, 1000);
    assert!(small.capacity() >= 1004);
    assert_eq!(small, [SECRET; 4]);
}

/// Sans `reserve`, un vecteur qui grandit rend son ancien bloc tel quel :
/// la limite écrite dans la documentation, tenue par un essai.
#[test]
fn a_plain_push_leaves_the_old_block_as_it_was() {
    let size = PAINTED + 10;
    let mut line = vec![SECRET; size];
    line.push(SECRET);
    assert_eq!(freed_zero(size), Some(false));
}

/// Ce qu'on sort d'une garde n'est plus gardé : elle n'efface que le
/// remplaçant vide, et le bloc sorti est rendu tel quel. La limite écrite
/// dans la documentation de `Wiped`, tenue par un essai.
#[test]
fn what_is_taken_out_of_a_guard_is_no_longer_wiped() {
    let size = PAINTED + 11;
    let mut guard = Wiped::new(vec![SECRET; size]);
    let taken = core::mem::take(guard.expose_mut());
    drop(guard);
    assert_eq!(freed_zero(size), None, "la garde n'a rien rendu de ce bloc");
    drop(black_box(taken));
    assert_eq!(freed_zero(size), Some(false));
}
