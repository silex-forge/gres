//! Outils d'essai de Silex — **pour les essais seulement**, en
//! `dev-dependencies`, jamais dans un binaire livré (la brique tire `std`).
//!
//! - [`Rng`] et [`campaign`] : campagnes déterministes, graine affichée à
//!   l'échec et rejouable (`GRES_GRAINE=n`), taille réglable
//!   (`GRES_CASES=n`) et réduite d'elle-même sous Miri ([`cases`]) ;
//! - [`hostile`] : données hostiles (octets tronqués, bits retournés,
//!   longueurs absurdes, sommes faussées) ;
//! - [`disk::MemDisk`] : faux périphérique de blocs en mémoire qui fait
//!   échouer l'essai à toute demande hors bornes, garde la trace de ses
//!   lectures, écritures et vidages, et sait tomber en panne au N-ième
//!   appel ou sur un bloc donné ;
//! - [`assert_same_bytes`] : comparaison d'images à l'octet, qui dit où.
#![forbid(unsafe_code)]
// Outil d'essai : paniquer est sa façon de faire échouer l'essai, et ses
// index portent sur des données que l'essai a faites.
#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

pub mod disk;
pub mod hostile;

use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

/// Générateur déterministe (xorshift64*) : la même graine, les mêmes
/// nombres, sur toute machine.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// Le générateur de la graine `seed` (toute graine convient, zéro
    /// compris).
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    /// Le nombre suivant.
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Un nombre dans `0..bound` ; 0 si `bound` est nul.
    pub fn below(&mut self, bound: u64) -> u64 {
        self.next_u64().checked_rem(bound).unwrap_or(0)
    }

    /// Un indice dans `0..bound` ; 0 si `bound` est nul.
    pub fn index(&mut self, bound: usize) -> usize {
        let bound = u64::try_from(bound).unwrap_or(u64::MAX);
        usize::try_from(self.below(bound)).unwrap_or(0)
    }

    /// Vrai `n` fois sur `d` (jamais si `d` est nul).
    pub fn chance(&mut self, n: u64, d: u64) -> bool {
        d != 0 && self.below(d) < n
    }

    /// Un octet.
    pub fn byte(&mut self) -> u8 {
        self.next_u64().to_le_bytes()[0]
    }

    /// Remplit `bytes`.
    pub fn fill(&mut self, bytes: &mut [u8]) {
        for byte in bytes {
            *byte = self.byte();
        }
    }

    /// Un élément de `choices` (qui ne doit pas être vide).
    ///
    /// # Panics
    ///
    /// Si `choices` est vide : c'est une faute de l'essai.
    pub fn pick<T: Copy>(&mut self, choices: &[T]) -> T {
        assert!(!choices.is_empty(), "pick sur une liste vide");
        choices[self.index(choices.len())]
    }
}

/// Sous Miri, une campagne joue `ceil(n / MIRI_DIVISOR)` cas…
pub const MIRI_DIVISOR: u64 = 200;
/// … et jamais plus que ceci : l'interprète est des milliers de fois plus
/// lent, et l'intégration continue a des délais.
pub const MIRI_MAX_CASES: u64 = 8;

/// Le nombre de cas qu'une campagne de `requested` cas joue vraiment :
/// réduit sous Miri, sinon `GRES_CASES` s'il est donné, sinon `requested`.
#[must_use]
pub fn cases(requested: u64) -> u64 {
    if cfg!(miri) {
        requested.div_ceil(MIRI_DIVISOR).min(MIRI_MAX_CASES)
    } else {
        std::env::var("GRES_CASES")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(requested)
    }
}

/// Joue la campagne `name` : un cas par graine, de 0 à [`cases`]`(n)`, ou
/// la seule graine `GRES_GRAINE` si elle est donnée. Un cas qui échoue dit
/// sa graine et la commande qui le rejoue, puis l'échec continue.
///
/// # Panics
///
/// Celle du cas qui échoue.
pub fn campaign(name: &str, n: u64, mut case: impl FnMut(&mut Rng)) {
    let replay = std::env::var("GRES_GRAINE")
        .ok()
        .and_then(|seed| seed.parse::<u64>().ok());
    let seeds = match replay {
        Some(seed) => seed..seed.saturating_add(1),
        None => 0..cases(n),
    };
    for seed in seeds {
        if let Err(cause) = catch_unwind(AssertUnwindSafe(|| case(&mut Rng::new(seed)))) {
            eprintln!("{}", failure(name, seed));
            resume_unwind(cause);
        }
    }
}

/// Ce que dit une campagne qui échoue.
#[must_use]
pub fn failure(name: &str, seed: u64) -> String {
    format!("campagne {name} : échec au cas de graine {seed} (rejouer : GRES_GRAINE={seed})")
}

/// Vérifie que `actual` et `expected` sont les mêmes octets ; sinon,
/// l'échec dit les longueurs, le premier écart, le nombre d'octets qui
/// diffèrent et le voisinage du premier écart.
///
/// # Panics
///
/// Si les deux images diffèrent.
pub fn assert_same_bytes(actual: &[u8], expected: &[u8]) {
    if let Some(report) = compare_bytes(actual, expected) {
        panic!("{report}");
    }
}

/// Le rapport de [`assert_same_bytes`], ou `None` si les octets sont les
/// mêmes.
#[must_use]
pub fn compare_bytes(actual: &[u8], expected: &[u8]) -> Option<String> {
    let common = actual.len().min(expected.len());
    let first = (0..common)
        .find(|&at| actual[at] != expected[at])
        .or_else(|| (actual.len() != expected.len()).then_some(common))?;
    let differing = (0..common).filter(|&at| actual[at] != expected[at]).count()
        + actual.len().abs_diff(expected.len());
    let mut report = format!(
        "images différentes : {} octets obtenus, {} attendus ; premier écart à l'octet {first} \
         (0x{first:X}), {differing} octets diffèrent",
        actual.len(),
        expected.len()
    );
    let from = first.saturating_sub(8);
    for (label, bytes) in [("obtenu ", actual), ("attendu", expected)] {
        let _ = write!(report, "\n  {label} à 0x{from:X} :");
        for byte in bytes.iter().skip(from).take(16) {
            let _ = write!(report, " {byte:02X}");
        }
    }
    Some(report)
}
