//! Le pseudo-terminal de Silex, sans le noyau : le protocole entre un
//! terminal (le Terminal de Jaspe, un faux terminal d'essai) et les
//! processus qui l'utilisent, et la discipline de ligne que le terminal
//! applique pour eux.
//!
//! - [`wire`] : les trames, une par message de Basalte (au plus
//!   [`wire::FRAME_MAX`] octets), décodées comme des données hostiles dans
//!   les deux sens ;
//! - [`Discipline`] : mode canonique (édition de la ligne, effacement d'un
//!   caractère UTF-8, d'un mot, de la ligne, fin de saisie), écho, `^X`
//!   des caractères de contrôle, traduction des fins de ligne, mode brut
//!   (`VMIN` 0 ou 1), caractères d'interruption (`ISIG`) ;
//! - [`Session`] : les clients d'un terminal (au plus
//!   [`session::CLIENTS_MAX`]), leurs groupes, le groupe de premier plan,
//!   le meneur de session, la taille de la fenêtre, la fermeture ; ce que le
//!   terminal doit faire en appels système (répondre, notifier, révoquer,
//!   donner une poignée) sort en effets, jamais en appel caché ;
//! - [`bits`] : les bits de la notification de chaque client (signaux du
//!   terminal, saisie prête).
//!
//! Aucune allocation : tous les tampons sont dans les structures, de taille
//! fixe et dite. Un client ne peut ni faire paniquer le serveur ni le
//! saturer : chaque demande coûte au plus un parcours des clients et de la
//! trame, chaque tampon plein refuse ou attend, la table des clients pleine
//! refuse sans évincer personne, et chaque travail a un quota de places
//! (modèle d'accès : `docs/gres-pty-acces.md`). Un serveur ne peut pas davantage tromper un client :
//! [`wire::Reply::decode`] et [`wire::Reply::answers`] refusent toute
//! réponse qui ne correspond pas à la demande.
#![no_std]
#![forbid(unsafe_code)]

pub mod discipline;
pub mod session;
pub mod wire;

pub use discipline::{Discipline, Input, Read, Screen};
pub use session::{Served, Session};

/// Met à zéro des octets qui ont porté de la saisie (une phrase secrète
/// peut-être), sans `unsafe` : la crate l'interdit, et `write_volatile`
/// en demanderait. Le remplissage est suivi de `black_box`, que le
/// compilateur traite comme une lecture opaque des octets, et d'une
/// barrière : il ne peut pas tenir les zéros pour inutiles. `black_box`
/// n'est promis que « au mieux », mais les tampons effacés ici sont ceux
/// d'une structure vivante, relus plus tard par le même code, ou un tampon
/// de pile que `black_box` rend observable : aucun n'est un stockage mort
/// que l'optimiseur aurait le droit de retirer.
pub(crate) fn wipe(bytes: &mut [u8]) {
    bytes.fill(0);
    core::hint::black_box(&mut *bytes);
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// Un groupe de processus : identifiant non nul attribué par le terminal
/// ([`Session`]), jamais choisi par un client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Group(core::num::NonZeroU32);

impl Group {
    /// Le groupe `id`, ou rien pour zéro.
    #[must_use]
    pub const fn new(id: u32) -> Option<Self> {
        match core::num::NonZeroU32::new(id) {
            Some(id) => Some(Self(id)),
            None => None,
        }
    }

    /// L'identifiant.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

/// Les bits de la notification d'un client : ce que le terminal lui
/// signale. Un bit levé reste levé jusqu'à ce que le client attende : rien
/// ne se perd entre une réponse [`wire::Reply::Wait`] et l'attente.
pub mod bits {
    /// Le terminal est fermé (`SIGHUP`).
    pub const HUP: u64 = 1 << 0;
    /// `VINTR` tapé, groupe de premier plan (`SIGINT`).
    pub const INT: u64 = 1 << 1;
    /// `VQUIT` tapé, groupe de premier plan (`SIGQUIT`).
    pub const QUIT: u64 = 1 << 2;
    /// Réservé à la demande d'arrêt d'un processus par un autre (`SIGTERM`,
    /// `kill` de brush) : le terminal ne le lève jamais.
    pub const TERM: u64 = 1 << 3;
    /// La taille de la fenêtre a changé, groupe de premier plan
    /// (`SIGWINCH`).
    pub const WINCH: u64 = 1 << 4;
    /// De la saisie est prête, ou le premier plan a changé : redemander la
    /// lecture qui a reçu [`crate::wire::Reply::Wait`].
    pub const READY: u64 = 1 << 5;
    /// Tous les bits que le terminal peut lever.
    pub const ALL: u64 = HUP | INT | QUIT | TERM | WINCH | READY;
}

macro_rules! flags {
    ($(#[$doc:meta])* $name:ident { $($(#[$fdoc:meta])* $flag:ident = $bit:expr;)* }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        pub struct $name(u32);

        impl $name {
            $($(#[$fdoc])* pub const $flag: Self = Self($bit);)*
            /// Aucun drapeau.
            pub const EMPTY: Self = Self(0);
            const KNOWN: u32 = 0 $(| $bit)*;

            /// Les drapeaux de `bits`, ou rien s'il y en a d'inconnus.
            #[must_use]
            pub const fn from_bits(bits: u32) -> Option<Self> {
                if bits & !Self::KNOWN == 0 { Some(Self(bits)) } else { None }
            }

            /// Les bits.
            #[must_use]
            pub const fn bits(self) -> u32 {
                self.0
            }

            /// Tous les drapeaux de `other` sont levés.
            #[must_use]
            pub const fn contains(self, other: Self) -> bool {
                self.0 & other.0 == other.0
            }

            /// Avec ceux de `other`.
            #[must_use]
            pub const fn with(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }

            /// Sans ceux de `other`.
            #[must_use]
            pub const fn without(self, other: Self) -> Self {
                Self(self.0 & !other.0)
            }
        }
    };
}

flags! {
    /// Traitement de la saisie (`c_iflag`).
    InputFlags {
        /// Retour chariot reçu comme fin de ligne (`ICRNL`).
        ICRNL = 1 << 0;
        /// Fin de ligne reçue comme retour chariot (`INLCR`).
        INLCR = 1 << 1;
        /// Retour chariot ignoré (`IGNCR`).
        IGNCR = 1 << 2;
    }
}

flags! {
    /// Traitement de la sortie (`c_oflag`).
    OutputFlags {
        /// Sortie traitée (`OPOST`) : sans lui, rien n'est traduit.
        OPOST = 1 << 0;
        /// Fin de ligne écrite comme retour chariot et fin de ligne
        /// (`ONLCR`).
        ONLCR = 1 << 1;
    }
}

flags! {
    /// Modes locaux (`c_lflag`).
    LocalFlags {
        /// Caractères d'interruption (`ISIG`) : `VINTR`, `VQUIT`.
        ISIG = 1 << 0;
        /// Mode canonique (`ICANON`) : saisie par lignes éditées.
        ICANON = 1 << 1;
        /// Écho (`ECHO`).
        ECHO = 1 << 2;
        /// Effacement visible (`ECHOE`) : `\b \b`.
        ECHOE = 1 << 3;
        /// Fin de ligne après `VKILL` (`ECHOK`), sans `ECHOE`.
        ECHOK = 1 << 4;
        /// Écho de la fin de ligne même sans `ECHO` (`ECHONL`).
        ECHONL = 1 << 5;
        /// Caractères de contrôle écrits `^X` (`ECHOCTL`).
        ECHOCTL = 1 << 6;
        /// Saisie gardée à l'interruption (`NOFLSH`).
        NOFLSH = 1 << 7;
        /// Édition étendue (`IEXTEN`) : `VWERASE`.
        IEXTEN = 1 << 8;
    }
}

/// Indices des caractères de contrôle ([`Termios::cc`]). Un caractère nul
/// est désactivé (`_POSIX_VDISABLE`).
pub mod cc {
    /// Interruption (`^C`).
    pub const VINTR: usize = 0;
    /// Abandon (`^\`).
    pub const VQUIT: usize = 1;
    /// Effacement d'un caractère (`DEL`).
    pub const VERASE: usize = 2;
    /// Effacement de la ligne (`^U`).
    pub const VKILL: usize = 3;
    /// Fin de saisie (`^D`).
    pub const VEOF: usize = 4;
    /// Effacement d'un mot (`^W`, avec `IEXTEN`).
    pub const VWERASE: usize = 5;
    /// Mode brut : octets attendus au moins, 0 ou 1.
    pub const VMIN: usize = 6;
    /// Mode brut : délai, 0 seulement (pas d'horloge dans le serveur).
    pub const VTIME: usize = 7;
    /// Nombre de caractères de contrôle.
    pub const NCCS: usize = 8;
}

/// Les réglages d'un terminal (`struct termios`), dans la forme du
/// protocole : silex-posix traduit depuis et vers la forme POSIX.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Termios {
    /// Saisie.
    pub iflag: InputFlags,
    /// Sortie.
    pub oflag: OutputFlags,
    /// Modes locaux.
    pub lflag: LocalFlags,
    /// Caractères de contrôle, par [`cc`].
    pub cc: [u8; cc::NCCS],
}

impl Termios {
    /// Les réglages d'un terminal neuf : mode canonique, écho, effacement
    /// visible, interruptions, `ICRNL`, `ONLCR` ; `^C`, `^\`, `DEL`, `^U`,
    /// `^D`, `^W` ; `VMIN` 1, `VTIME` 0.
    pub const DEFAULT: Self = Self {
        iflag: InputFlags::ICRNL,
        oflag: OutputFlags::OPOST.with(OutputFlags::ONLCR),
        lflag: LocalFlags::ISIG
            .with(LocalFlags::ICANON)
            .with(LocalFlags::ECHO)
            .with(LocalFlags::ECHOE)
            .with(LocalFlags::ECHOK)
            .with(LocalFlags::ECHOCTL)
            .with(LocalFlags::IEXTEN),
        cc: [0x03, 0x1C, 0x7F, 0x15, 0x04, 0x17, 1, 0],
    };

    /// Le serveur sait faire ces réglages : `VMIN` 0 ou 1, `VTIME` 0.
    #[must_use]
    pub const fn supported(&self) -> bool {
        self.cc[cc::VMIN] <= 1 && self.cc[cc::VTIME] == 0
    }

    /// Le caractère de contrôle `index` s'il est actif.
    #[must_use]
    pub fn control(&self, index: usize) -> Option<u8> {
        self.cc.get(index).copied().filter(|&c| c != 0)
    }
}

impl Default for Termios {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// La taille d'une fenêtre (`struct winsize`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Winsize {
    /// Lignes.
    pub rows: u16,
    /// Colonnes.
    pub cols: u16,
    /// Largeur en points (0 si inconnue).
    pub xpixel: u16,
    /// Hauteur en points (0 si inconnue).
    pub ypixel: u16,
}
