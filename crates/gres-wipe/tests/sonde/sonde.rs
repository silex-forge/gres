//! Sonde de l'essai `elimination` : compilée seule par `rustc`, optimisée,
//! avec le fichier `raw.rs` de la brique inclus tel quel (tout est donc
//! visible de l'optimiseur, comme sous LTO). Des fonctions de même forme :
//! une clé sur la pile, lue, puis mise à zéro, plus jamais lue. `naive`
//! écrit par `fill(0)`, les autres par la brique.
//!
//! La clé est alignée sur un mot : l'optimiseur connaît alors le découpage
//! (début octet par octet, mots, fin octet par octet) et déroule tout, ce
//! qui permet à l'essai de compter les octets écrits.
#![no_std]

#[path = "../../src/raw.rs"]
mod raw;

/// Une clé de 67 octets, alignée sur huit.
#[repr(align(8))]
struct Key([u8; 67]);

#[inline(never)]
fn sum(key: &Key) -> u8 {
    key.0.iter().fold(0, |sum, &byte| sum.wrapping_add(byte))
}

/// Le témoin.
#[inline(never)]
pub fn naive(seed: u8) -> u8 {
    let mut key = Key([seed; 67]);
    let sum = sum(&key);
    key.0.fill(0);
    sum
}

/// Huit mots : 64 octets.
#[inline(never)]
pub fn wiped_words(seed: u8) -> u8 {
    let mut key = Key([seed; 67]);
    let sum = sum(&key);
    raw::zero_plain(&mut key.0[..64]);
    sum
}

/// Huit mots puis trois octets de fin : 67 octets.
#[inline(never)]
pub fn wiped_tail(seed: u8) -> u8 {
    let mut key = Key([seed; 67]);
    let sum = sum(&key);
    raw::zero_plain(&mut key.0);
    sum
}

/// Sept octets de début, sept mots, trois octets de fin : 66 octets.
#[inline(never)]
pub fn wiped_head(seed: u8) -> u8 {
    let mut key = Key([seed; 67]);
    let sum = sum(&key);
    raw::zero_plain(&mut key.0[1..]);
    sum
}
