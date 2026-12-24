//! L'écriture volatile : le seul code de la brique qui écrit sans que le
//! compilateur puisse le retirer, et, avec `heap.rs`, le seul qui dise
//! `unsafe`. Tout le reste de la brique passe par les fonctions sûres de ce
//! fichier.
#![allow(unsafe_code)]
#![deny(clippy::undocumented_unsafe_blocks)]

#[cfg(feature = "alloc")]
use core::mem::MaybeUninit;
use core::mem::{align_of, size_of, size_of_val};
use core::sync::atomic::{Ordering, compiler_fence};

mod sealed {
    pub trait Sealed {}
}

/// Valeur simple qu'une suite d'octets nuls représente valablement : les
/// entiers et les tableaux d'entiers. Trait scellé (aucune autre crate ne peut l'implémenter) : la
/// sûreté de [`wipe_plain`](crate::wipe_plain) repose sur cette liste, écrite
/// ici, à côté de l'écriture.
pub trait Plain: Copy + sealed::Sealed {}

macro_rules! plain {
    ($($integer:ty),*) => {
        $(
            impl sealed::Sealed for $integer {}
            impl Plain for $integer {}
        )*
    };
}

plain!(
    u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize
);

impl<T: Plain, const N: usize> sealed::Sealed for [T; N] {}
impl<T: Plain, const N: usize> Plain for [T; N] {}

/// Met à zéro les `len` octets à partir de `ptr`, par écritures volatiles,
/// sans jamais créer de référence ni lire : la zone peut tenir des octets
/// non initialisés (capacité jamais remplie, bourrage d'une structure, bloc
/// rendu à l'allocateur).
///
/// Octet par octet jusqu'à un mot aligné, puis mot par mot (huit fois moins
/// d'écritures sur 64 bits : chaque bloc rendu sous `WipeOnFree` passe ici),
/// puis la fin octet par octet. La barrière finale empêche le compilateur de
/// déplacer après elle une lecture ou une écriture de la zone.
///
/// # Safety
/// `ptr` désigne une zone vivante de `len` octets, inscriptible, qu'aucune
/// référence ne vise pendant l'appel hors celle dont `ptr` est tiré.
pub(crate) unsafe fn zero_raw(ptr: *mut u8, len: usize) {
    let word = size_of::<usize>();
    // `align_offset` peut rendre `usize::MAX` (alignement inconnu) : tout
    // passe alors octet par octet.
    let head = ptr.align_offset(align_of::<usize>()).min(len);
    let words = len.saturating_sub(head).checked_div(word).unwrap_or(0);
    for i in 0..head {
        // SAFETY: `i < head <= len`, dans la zone garantie.
        unsafe { core::ptr::write_volatile(ptr.add(i), 0) };
    }
    // SAFETY: `head <= len`, dans la zone garantie ou juste après elle.
    let aligned = unsafe { ptr.add(head) }.cast::<usize>();
    for i in 0..words {
        // SAFETY: `aligned` est aligné pour `usize` (`align_offset`, et
        // `words` est nul si `head` a été ramené à `len`), et le mot `i`
        // tient dans la zone : `head + (i + 1) * word <= len`.
        unsafe { core::ptr::write_volatile(aligned.add(i), 0) };
    }
    let tail = head.saturating_add(words.saturating_mul(word));
    for i in tail..len {
        // SAFETY: `i < len`, dans la zone garantie.
        unsafe { core::ptr::write_volatile(ptr.add(i), 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// Met à zéro tous les octets de `values`.
pub(crate) fn zero_plain<T: Plain>(values: &mut [T]) {
    let len = size_of_val(values);
    // SAFETY: `values` est une référence exclusive, vivante, sur `len`
    // octets inscriptibles ; des octets nuls sont une valeur valable de tout
    // `Plain` (entiers et tableaux d'entiers, sans bourrage), donc la tranche
    // reste valable.
    unsafe { zero_raw(values.as_mut_ptr().cast::<u8>(), len) }
}

/// Met à zéro tous les octets de `zone`, bourrage compris, initialisés ou
/// non.
#[cfg(feature = "alloc")]
pub(crate) fn zero_uninit<T>(zone: &mut [MaybeUninit<T>]) {
    let len = size_of_val(zone);
    // SAFETY: `zone` est une référence exclusive, vivante, sur `len`
    // octets inscriptibles ; `MaybeUninit<T>` accepte n'importe quels
    // octets, et aucun n'est lu.
    unsafe { zero_raw(zone.as_mut_ptr().cast::<u8>(), len) }
}
