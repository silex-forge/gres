//! `Vec`, `String`, `Box` (fonctionnalité `alloc`) : l'effacement porte sur
//! la **capacité**, pas sur la longueur. Ce qu'un retour arrière, un
//! `truncate` ou un `clear` ont laissé derrière la longueur est encore dans
//! le bloc ; l'effacer demande d'écrire dans de la mémoire peut-être jamais
//! initialisée, ce que `raw.rs` fait sans la lire.
//!
//! Les éléments d'un vecteur effacé d'un coup sont `Copy` (octets, entiers,
//! glyphes) : rien n'est détruit, rien n'est relu. Un `Vec<String>` ou un
//! `Vec<Vec<u8>>` n'ont donc **pas** d'effacement ici : chaque élément tient
//! son propre bloc, à effacer d'abord, un par un, par l'appelant.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use crate::{Wipe, raw};

/// Met à zéro toute la capacité de `values` et le vide ; le bloc est gardé.
/// Les éléments sont `Copy` : aucune destruction n'est sautée, et le zéro
/// n'est jamais relu comme un `T` (bourrage compris, tout est écrit).
///
/// ```
/// let mut line = b"phrase tapee".to_vec();
/// line.truncate(3); // « ase tapee » est encore dans le bloc
/// gres_wipe::wipe_vec(&mut line);
/// assert!(line.is_empty());
/// ```
pub fn wipe_vec<T: Copy>(values: &mut Vec<T>) {
    values.clear();
    raw::zero_uninit(values.spare_capacity_mut());
}

/// Met à zéro le reste de la capacité, au-delà de la longueur : la fin
/// qu'un contenu plus court ou un retour arrière ont laissée. Le contenu
/// lui-même ne change pas.
pub fn wipe_spare<T>(values: &mut Vec<T>) {
    raw::zero_uninit(values.spare_capacity_mut());
}

/// Met à zéro toute la capacité de `text` et le vide ; le bloc est gardé.
pub fn wipe_string(text: &mut String) {
    let mut bytes = core::mem::take(text).into_bytes();
    wipe_vec(&mut bytes);
    // Un vecteur vide est de l'UTF-8 valable : `text` retrouve son bloc.
    *text = String::from_utf8(bytes).unwrap_or_default();
}

/// Réserve la place de `additional` éléments de plus. Si elle manque, le
/// contenu passe dans un bloc neuf (au moins deux fois plus grand) et
/// l'ancien est mis à zéro, capacité entière, avant d'être libéré : une
/// saisie qui grandit ne laisse pas son début dans le tas rendu. Sans
/// besoin, rien ne bouge.
pub fn reserve<T: Copy>(values: &mut Vec<T>, additional: usize) {
    if values.capacity().saturating_sub(values.len()) >= additional {
        return;
    }
    let want = values
        .len()
        .saturating_add(additional)
        .max(values.capacity().saturating_mul(2));
    let mut grown = Vec::with_capacity(want);
    grown.extend_from_slice(values);
    core::mem::swap(values, &mut grown);
    // `grown` tient maintenant l'ancien bloc.
    wipe_vec(&mut grown);
}

impl<T: Copy> Wipe for Vec<T> {
    fn wipe(&mut self) {
        wipe_vec(self);
    }
}

impl Wipe for String {
    fn wipe(&mut self) {
        wipe_string(self);
    }
}

impl<W: Wipe + ?Sized> Wipe for Box<W> {
    fn wipe(&mut self) {
        (**self).wipe();
    }
}
