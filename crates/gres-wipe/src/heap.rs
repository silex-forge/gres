//! L'allocateur enveloppe : chaque bloc est effacé avant d'être rendu.
//! `GlobalAlloc` est un trait `unsafe` : ce fichier est, avec `raw.rs`, le
//! seul de la brique à dire le mot. Il n'écrit rien lui-même : l'effacement
//! est celui de `raw.rs`.
#![allow(unsafe_code)]
#![deny(clippy::undocumented_unsafe_blocks)]

use core::alloc::{GlobalAlloc, Layout};

use crate::raw::zero_raw;

/// Allocateur qui efface chaque bloc avant de le rendre à `A` : rien de ce
/// qu'un programme a mis sur le tas (contenu déchiffré, nom, phrase, clé
/// copiée) ne reste dans la mémoire libérée.
///
/// Un agrandissement passe par la méthode par défaut de `GlobalAlloc`
/// (nouveau bloc, copie, puis `dealloc` de l'ancien, donc effacé) :
/// `realloc` n'est volontairement pas délégué à `A`, qui pourrait déplacer
/// le bloc sans effacer l'ancien.
///
/// ```
/// use gres_wipe::WipeOnFree;
/// # struct Heap;
/// # #[allow(unsafe_code)]
/// # unsafe impl core::alloc::GlobalAlloc for Heap {
/// #     unsafe fn alloc(&self, _: core::alloc::Layout) -> *mut u8 { core::ptr::null_mut() }
/// #     unsafe fn dealloc(&self, _: *mut u8, _: core::alloc::Layout) {}
/// # }
/// // Dans le service : `#[global_allocator]` devant cette ligne.
/// static HEAP: WipeOnFree<Heap> = WipeOnFree::new(Heap);
/// # let _ = HEAP.inner();
/// ```
pub struct WipeOnFree<A>(A);

impl<A> WipeOnFree<A> {
    /// Enveloppe `inner`.
    pub const fn new(inner: A) -> Self {
        Self(inner)
    }

    /// L'allocateur enveloppé.
    pub const fn inner(&self) -> &A {
        &self.0
    }
}

// SAFETY: délègue l'allocation à `A` sans rien changer des blocs rendus ;
// `dealloc` reçoit un bloc vivant de `layout.size()` octets, qu'il est
// permis d'écrire avant de le rendre.
unsafe impl<A: GlobalAlloc> GlobalAlloc for WipeOnFree<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: mêmes exigences que l'appel reçu.
        unsafe { self.0.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: mêmes exigences que l'appel reçu.
        unsafe { self.0.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` désigne un bloc vivant de `layout.size()` octets,
        // à nous jusqu'à ce qu'il soit rendu ; aucune référence ne le vise.
        // Aucune n'est créée et rien n'est lu : le bloc peut tenir des
        // octets non initialisés.
        unsafe { zero_raw(ptr, layout.size()) };
        // SAFETY: `ptr` vient de `self.0` avec ce `layout`.
        unsafe { self.0.dealloc(ptr, layout) }
    }
}
