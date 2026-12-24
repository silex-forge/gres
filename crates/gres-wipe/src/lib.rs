//! Effacement non éliminable de la mémoire sensible (phrases, clés, saisie,
//! contenu déchiffré) : la seule brique de Silex qui écrit en volatile.
//!
//! Un `fill(0)` sur un tampon qui n'est plus lu ensuite est une écriture
//! morte : le compilateur a le droit de la retirer, et le fait (l'essai
//! `tests/elimination.rs` le montre). Ici chaque zéro est une **écriture
//! volatile**, que le compilateur ne peut ni retirer ni fusionner, suivie
//! d'une barrière (`compiler_fence`) qui l'empêche de déplacer après elle
//! une lecture ou une écriture de la zone.
//!
//! - [`wipe`] (octets) et [`wipe_plain`] (entiers : pixels, mots) effacent
//!   une tranche sur place ;
//! - [`Wipe`] est le trait de ce qui sait s'effacer, [`Wiped`] la garde qui
//!   efface à la libération, d'une valeur possédée ou d'un emprunt ;
//! - [`WipeOnFree`] enveloppe un allocateur : chaque bloc rendu est effacé ;
//! - avec `alloc` : [`wipe_vec`] et [`wipe_string`] (la **capacité** entière,
//!   pas seulement la longueur), [`wipe_spare`] (ce qui traîne derrière la
//!   longueur) et [`reserve`] (grandir sans laisser l'ancien bloc en clair).
//!
//! # Ce que la brique ne fait pas
//!
//! - Elle n'efface que la zone qu'on lui montre : une copie faite ailleurs
//!   (déplacement d'un tableau sur la pile, registre, variable temporaire du
//!   compilateur, tampon d'un appelé) lui échappe. Un secret de taille fixe
//!   se garde donc sur le tas (`Wiped<Box<[u8; N]>>`), où le déplacer ne
//!   copie qu'un pointeur.
//! - Un `Vec` ou une `String` qui grandit par `push` rend son ancien bloc
//!   tel quel : passer par [`reserve`] avant, ou par [`WipeOnFree`].
//! - Une garde [`Wiped`] n'efface qu'à sa libération : `mem::forget`, une
//!   panique sous `panic = "abort"`, ou un contenu sorti par `mem::take` lui
//!   échappent (détail dans sa documentation).
//! - Un `Vec` d'éléments non `Copy` (`Vec<String>`) n'a pas d'effacement
//!   d'un coup : chaque élément d'abord, à la main.
//! - Rien ici ne protège de ce qui sort de la mémoire du processus (pages
//!   échangées, image mémoire, canaux auxiliaires).
//!
//! # `unsafe`
//!
//! Deux fichiers seulement, déclarés à la porte (`[package.metadata.gres]
//! unsafe`), qui refuse le mot partout ailleurs : `raw.rs` (l'écriture
//! volatile, seul code qui écrit) et `heap.rs` (`GlobalAlloc` est un trait
//! `unsafe`). Toute l'interface est sûre.
#![no_std]
#![deny(unsafe_code)]

#[cfg(feature = "alloc")]
extern crate alloc;

mod heap;
#[cfg(feature = "alloc")]
mod owned;
mod raw;

pub use heap::WipeOnFree;
#[cfg(feature = "alloc")]
pub use owned::{reserve, wipe_spare, wipe_string, wipe_vec};
pub use raw::Plain;

/// Met `bytes` à zéro sans que le compilateur puisse retirer l'écriture,
/// même si `bytes` n'est plus lu ensuite.
///
/// ```
/// let mut phrase = *b"correct horse";
/// gres_wipe::wipe(&mut phrase);
/// assert_eq!(phrase, [0; 13]);
/// ```
pub fn wipe(bytes: &mut [u8]) {
    raw::zero_plain(bytes);
}

/// Comme [`wipe`] pour une tranche d'entiers ou de tableaux d'entiers
/// (pixels d'un tampon d'image, mots d'une zone de pile, graines).
///
/// ```
/// let mut pixels = [0x00ff_8800_u32; 16];
/// gres_wipe::wipe_plain(&mut pixels);
/// assert_eq!(pixels, [0; 16]);
/// ```
pub fn wipe_plain<T: Plain>(values: &mut [T]) {
    raw::zero_plain(values);
}

/// Ce qui sait effacer tout ce qu'il tient, sans que l'écriture puisse être
/// retirée.
///
/// Implémenté pour les tranches et tableaux d'entiers, leurs emprunts, et,
/// avec `alloc`, `Vec<T: Copy>`, `String` et `Box`. **Pas** pour un `Vec`
/// d'éléments non `Copy` (`Vec<String>`, `Vec<Vec<u8>>`) : effacer chaque
/// élément puis le vecteur reste à la charge de l'appelant.
pub trait Wipe {
    /// Efface le contenu. Une tranche ou un tableau garde sa taille, à
    /// zéro ; un `Vec` ou une `String` sont vidés, leur capacité entière à
    /// zéro.
    fn wipe(&mut self);
}

impl<T: Plain> Wipe for [T] {
    fn wipe(&mut self) {
        raw::zero_plain(self);
    }
}

impl<T: Plain, const N: usize> Wipe for [T; N] {
    fn wipe(&mut self) {
        raw::zero_plain(self);
    }
}

impl<W: Wipe + ?Sized> Wipe for &mut W {
    fn wipe(&mut self) {
        (**self).wipe();
    }
}

/// Garde qui efface ce qu'elle tient quand elle est libérée, y compris par
/// une sortie anticipée ou une panique déroulée. Ni `Clone` ni `Copy`, et
/// `Debug` ne montre rien du contenu.
///
/// Elle tient une valeur possédée ou un emprunt :
///
/// ```
/// use gres_wipe::Wiped;
///
/// let mut buffer = *b"saisie";
/// {
///     let mut line = Wiped::new(&mut buffer[..]);
///     line.expose_mut()[0] = b'S';
///     assert_eq!(line.expose()[0], b'S');
/// } // effacé ici
/// assert_eq!(buffer, [0; 6]);
/// ```
///
/// ```compile_fail,E0599
/// let key = gres_wipe::Wiped::new([0_u8; 32]);
/// let copy = key.clone();
/// ```
///
/// # Limites
///
/// La garde efface ce qu'elle tient **au moment où elle est libérée**, et
/// rien d'autre :
///
/// - **Jamais libérée, jamais effacé** : `mem::forget`, `Box::leak`, un
///   cycle de `Rc`, une `static`. Et sous `panic = "abort"`, une panique ne
///   libère rien : c'est le profil du programme qui décide, pas la garde.
/// - **Ce qu'on en sort n'est plus gardé** : `mem::take` ou `mem::replace`
///   sur [`expose_mut`](Self::expose_mut) rendent le contenu, et la garde
///   n'effacera qu'un remplaçant vide (tenu par l'essai
///   `what_is_taken_out_of_a_guard_is_no_longer_wiped`).
/// - **L'original d'une valeur `Copy` reste chez l'appelant** :
///   `Wiped::new(key)` avec `key: [u8; N]` garde une copie ; `key` reste
///   lisible, non effacé. Construire le secret dans la garde, ou effacer
///   l'original par [`wipe`].
/// - **Un déplacement recopie** : déplacer un `Wiped<[u8; N]>` recopie ses
///   octets, et l'ancienne place n'est pas effacée. Sur le tas
///   (`Wiped<Box<[u8; N]>>`, avec `alloc`), le déplacement ne copie qu'un
///   pointeur.
/// - **Un `Vec` ou une `String` gardés qui grandissent** par `push` à
///   travers [`expose_mut`](Self::expose_mut) rendent leur ancien bloc tel
///   quel : passer par [`reserve`] avant, ou par [`WipeOnFree`].
pub struct Wiped<T: Wipe>(T);

impl<T: Wipe> Wiped<T> {
    /// Prend `value` en garde.
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    /// Ce que la garde tient.
    #[must_use]
    pub const fn expose(&self) -> &T {
        &self.0
    }

    /// Ce que la garde tient, modifiable.
    pub const fn expose_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T: Wipe> Drop for Wiped<T> {
    fn drop(&mut self) {
        self.0.wipe();
    }
}

impl<T: Wipe> core::fmt::Debug for Wiped<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Wiped(…)")
    }
}
