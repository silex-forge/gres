//! Allocateur témoin des essais : au moment où un bloc d'une taille
//! surveillée lui est rendu, il note si le bloc était entièrement nul. C'est
//! le seul endroit d'où l'on peut regarder, sans comportement indéfini, ce
//! qu'un programme laisse dans un bloc qu'il libère.
//!
//! Tailles surveillées : `PAINTED..PAINTED + 16` (bloc peint d'octets non
//! nuls à l'allocation : un effacement manquant se voit même sur une page
//! neuve que le système aurait rendue nulle) et `BARE..BARE + 8` (bloc
//! laissé tel quel, non initialisé : sous Miri, le relire en entier prouve
//! que l'effacement a écrit chaque octet). Une taille par essai : les essais
//! d'un même binaire tournent en même temps.
#![allow(unsafe_code, dead_code, clippy::expect_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU8, Ordering};

/// Première taille surveillée dont le bloc est peint à l'allocation.
pub const PAINTED: usize = 5000;
/// Première taille surveillée dont le bloc est laissé non initialisé.
pub const BARE: usize = PAINTED + 16;
const WATCHED: usize = 24;
const PAINT: u8 = 0xEE;

const NEVER: u8 = 0;
const ZERO: u8 = 1;
const DIRTY: u8 = 2;

static FREED: [AtomicU8; WATCHED] = [const { AtomicU8::new(NEVER) }; WATCHED];

fn slot(size: usize) -> Option<&'static AtomicU8> {
    FREED.get(size.checked_sub(PAINTED)?)
}

/// Le dernier bloc de `size` octets rendu était-il entièrement nul ?
/// `None` : aucun n'a été rendu.
pub fn freed_zero(size: usize) -> Option<bool> {
    match slot(size)
        .expect("taille surveillée")
        .load(Ordering::SeqCst)
    {
        NEVER => None,
        state => Some(state == ZERO),
    }
}

/// L'allocateur du système, surveillé.
pub struct Spy;

// SAFETY: délègue tout à `System` ; ne fait qu'écrire dans un bloc qu'il
// vient d'obtenir et lire un bloc qu'on lui rend, encore vivant.
unsafe impl GlobalAlloc for Spy {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: mêmes exigences que l'appel reçu.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() && (PAINTED..BARE).contains(&layout.size()) {
            // SAFETY: bloc neuf de `layout.size()` octets, à nous.
            unsafe { ptr.write_bytes(PAINT, layout.size()) };
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: mêmes exigences que l'appel reçu.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if let Some(slot) = slot(layout.size()) {
            // SAFETY: bloc vivant de `layout.size()` octets ; les essais
            // n'y laissent aucun octet non initialisé (peint, rempli, ou
            // effacé en entier : c'est ce que Miri vérifie ici).
            let zero = (0..layout.size()).all(|i| unsafe { ptr.add(i).read() } == 0);
            slot.store(if zero { ZERO } else { DIRTY }, Ordering::SeqCst);
        }
        // SAFETY: `ptr` vient de `System` avec ce `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }
}
