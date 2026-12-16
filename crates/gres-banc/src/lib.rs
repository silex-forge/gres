//! Banc d'essai QEMU commun de Silex — **outil de l'hôte** (`std`), jamais
//! embarqué dans un binaire de Silex.
//!
//! Ce que les `xtask` de Basalte, de Galet et de l'assemblage refont
//! chacun, une fois :
//!
//! - [`ovmf`] : trouver le micrologiciel OVMF (variables d'environnement,
//!   sinon chemins connus) ;
//! - [`machine`] : lancer une machine q35 (KVM ou émulation, mémoire,
//!   résolution, ESP en dossier ou en image, disque NVMe), attendre un
//!   motif sur la console série avec un délai, piloter le moniteur
//!   (touches, souris), capturer l'écran ;
//! - [`picture`] : lire les captures (PPM de `screendump`), bornées ;
//! - [`fat`] : écrire une image FAT (ESP sans table de partitions) et y
//!   relire un fichier après l'exécution ;
//! - [`disk`] : fabriquer un disque d'essai à table GPT (relu par
//!   `gres-gpt`), pour le contrôleur NVMe de QEMU.
//!
//! Toute attente a un délai ; toute erreur est une [`Error`] typée qui dit
//! ce qui était attendu et la fin du journal.
#![forbid(unsafe_code)]
// Outil de l'hôte : ses index et ses calculs portent sur des tampons qu'il
// a faits et bornés lui-même ; la relecture de ce que l'invité a écrit
// (`fat::read_file`, captures) passe par des lectures vérifiées.
#![allow(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

pub mod disk;
pub mod fat;
pub mod machine;
pub mod ovmf;
pub mod picture;

use std::fmt;
use std::io;

pub use machine::{Builder, Machine};
pub use ovmf::Ovmf;
pub use picture::Picture;

/// Pourquoi le banc a échoué.
#[derive(Debug)]
pub enum Error {
    /// Micrologiciel introuvable ou mal désigné.
    Ovmf(ovmf::OvmfError),
    /// Une opération de fichier ou de processus a échoué.
    Io {
        /// Ce qui était fait.
        context: String,
        /// L'erreur du système.
        source: io::Error,
    },
    /// Le délai est écoulé avant ce qui était attendu.
    Timeout {
        /// Ce qui était attendu.
        waited_for: String,
        /// Délai, en secondes.
        seconds: u64,
        /// Fin du journal série.
        tail: String,
    },
    /// QEMU a fini avant ce qui était attendu.
    Ended {
        /// Ce qui était attendu.
        waited_for: String,
        /// Comment QEMU a fini.
        status: String,
        /// Fin du journal série.
        tail: String,
    },
    /// Une capture d'écran illisible.
    Picture(&'static str),
    /// Une image FAT impossible à écrire ou à relire.
    Fat(String),
    /// Un disque d'essai impossible à fabriquer.
    Disk(String),
}

impl Error {
    /// Une erreur d'entrée-sortie, avec ce qui était fait.
    pub fn io(context: impl Into<String>, source: io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ovmf(error) => write!(f, "{error}"),
            Self::Io { context, source } => write!(f, "{context} : {source}"),
            Self::Timeout {
                waited_for,
                seconds,
                tail,
            } => write!(
                f,
                "« {waited_for} » pas venu après {seconds} s ; fin du journal :\n{tail}"
            ),
            Self::Ended {
                waited_for,
                status,
                tail,
            } => write!(
                f,
                "QEMU a fini ({status}) avant « {waited_for} » ; fin du journal :\n{tail}"
            ),
            Self::Picture(why) => write!(f, "capture d'écran illisible : {why}"),
            Self::Fat(why) => write!(f, "image FAT : {why}"),
            Self::Disk(why) => write!(f, "disque d'essai : {why}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Ovmf(error) => Some(error),
            _ => None,
        }
    }
}

impl From<ovmf::OvmfError> for Error {
    fn from(error: ovmf::OvmfError) -> Self {
        Self::Ovmf(error)
    }
}

/// Résultat du banc.
pub type Result<T> = std::result::Result<T, Error>;
