//! Le protocole du pty : une trame par message de Basalte (au plus
//! [`FRAME_MAX`] octets), lue comme une donnée hostile **dans les deux
//! sens** — le serveur décode les demandes de clients quelconques, le
//! client décode les réponses d'un serveur qu'il ne connaît pas.
//!
//! Trame : en-tête de [`HEADER`] octets — code (`u8`), version
//! ([`VERSION`]), deux octets nuls, argument (`u32` petit-boutiste) — puis
//! le corps. Tout écart est refusé : code inconnu, version autre, octets
//! réservés non nuls, corps de la mauvaise taille, argument hors bornes,
//! drapeaux inconnus ; un refus ne panique jamais et ne lit jamais hors de
//! la trame.

use gres_secu::Reader;

use crate::{Group, Termios, Winsize};

/// Octets d'une trame, au plus : ceux d'un message de Basalte.
pub const FRAME_MAX: usize = 256;
/// Octets de l'en-tête.
pub const HEADER: usize = 8;
/// Octets de données d'une écriture ou d'une lecture, au plus.
pub const DATA_MAX: usize = FRAME_MAX - HEADER;
/// Version du protocole.
pub const VERSION: u8 = 1;
/// Étiquette du protocole dans le mot `info` de Basalte (bits 16 à 47) :
/// « PTY1 ».
pub const PROTOCOL: u32 = u32::from_le_bytes(*b"PTY1");

/// Octets d'un [`Termios`] encodé.
pub const TERMIOS_BYTES: usize = 20;
/// Octets d'un [`Winsize`] encodé.
pub const WINSIZE_BYTES: usize = 8;

/// Quand un changement de réglages prend effet (`tcsetattr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// Tout de suite (`TCSANOW`).
    Now,
    /// Après la sortie en cours (`TCSADRAIN`) : la sortie du serveur est
    /// toujours vidée, c'est donc `Now`.
    Drain,
    /// Tout de suite, et la saisie en attente est jetée (`TCSAFLUSH`).
    Flush,
}

/// Le groupe d'une inscription (voir `docs/gres-pty-acces.md`) : le
/// serveur attribue les numéros, le client ne fait que choisir parmi ce
/// qu'il a le droit de demander.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// Le groupe du demandeur (par la poignée de base : le groupe neuf du
    /// meneur).
    Own,
    /// Un groupe neuf, dont le demandeur devient le créateur.
    New,
    /// Un groupe que le demandeur a créé et qui a encore un membre.
    Group(Group),
}

/// Argument de [`Join::Own`] ; celui de [`Join::New`] est [`JOIN_NEW`].
const JOIN_OWN: u32 = 0;
/// Argument de [`Join::New`] : jamais un numéro de groupe attribué.
pub const JOIN_NEW: u32 = u32::MAX;

impl Join {
    const fn encode(self) -> u32 {
        match self {
            Self::Own => JOIN_OWN,
            Self::New => JOIN_NEW,
            Self::Group(g) => g.get(),
        }
    }

    fn decode(arg: u32) -> Self {
        match arg {
            JOIN_NEW => Self::New,
            _ => Group::new(arg).map_or(Self::Own, Self::Group),
        }
    }
}

/// Une demande d'un client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    /// Inscrire un client (la poignée de notification du nouveau client
    /// voyage à côté, dans le message) : par la poignée de base, le meneur,
    /// une seule fois ; par un client inscrit, un enfant. Réponse :
    /// [`Reply::Group`], le groupe du nouveau client, avec sa poignée.
    Attach(Join),
    /// Se retirer.
    Detach,
    /// Écrire 1 à [`DATA_MAX`] octets.
    Write(&'a [u8]),
    /// Lire au plus 1 à [`DATA_MAX`] octets.
    Read(u16),
    /// Les réglages (`tcgetattr`).
    GetAttr,
    /// Changer les réglages (`tcsetattr`).
    SetAttr(When, Termios),
    /// La taille de la fenêtre (`TIOCGWINSZ`).
    GetWinsize,
    /// Changer la taille (`TIOCSWINSZ`).
    SetWinsize(Winsize),
    /// Le groupe de premier plan (`tcgetpgrp`).
    GetForeground,
    /// Changer le groupe de premier plan (`tcsetpgrp`, meneur seul).
    SetForeground(Group),
    /// Le groupe du client (celui de son inscription) : un processus
    /// inscrit par son parent l'apprend ainsi, pour y mettre ses enfants.
    GetGroup,
    /// La fin d'un travail (meneur seul, quand il l'a récolté, tué
    /// compris) : ses membres et tout ce qu'ils ont inscrit quittent le
    /// terminal (`HUP | READY` à ceux qui restaient), leurs places sont
    /// rendues.
    EndJob(Group),
}

/// Pourquoi le serveur refuse une demande.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Refusal {
    /// Trame illisible.
    BadRequest = 1,
    /// Le client ne s'est pas inscrit.
    NotAttached = 2,
    /// Plus de place pour un client.
    TooManyClients = 3,
    /// Réservé au meneur de session.
    NotLeader = 4,
    /// Le terminal est fermé.
    HungUp = 5,
    /// Une valeur hors de ce que le serveur sait faire.
    Unsupported = 6,
    /// Réservé au groupe de premier plan (lecture : refusée aussitôt, là
    /// où `SIGTTIN` suspendrait) ou au premier plan et au meneur (réglages
    /// et taille, là où `SIGTTOU` suspendrait).
    NotForeground = 7,
    /// Groupe inconnu, ou que le demandeur n'a pas créé.
    NoGroup = 8,
    /// Le compte du demandeur a toutes ses places
    /// ([`crate::session::ACCOUNT_MAX`]).
    Quota = 9,
    /// Les numéros de groupe du terminal sont épuisés : 2³² − 2
    /// (4 294 967 294) groupes donnés depuis son ouverture, un par travail
    /// ou commande de premier plan lancés par le meneur ; jamais
    /// réutilisés, il faut ouvrir un autre terminal.
    GroupsExhausted = 10,
}

impl Refusal {
    fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            1 => Self::BadRequest,
            2 => Self::NotAttached,
            3 => Self::TooManyClients,
            4 => Self::NotLeader,
            5 => Self::HungUp,
            6 => Self::Unsupported,
            7 => Self::NotForeground,
            8 => Self::NoGroup,
            9 => Self::Quota,
            10 => Self::GroupsExhausted,
            _ => return None,
        })
    }
}

/// Une réponse du serveur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply<'a> {
    /// Fait.
    Done,
    /// Octets écrits (tous).
    Written(u16),
    /// Octets lus (aucun : rien de prêt en mode brut avec `VMIN` = 0).
    Data(&'a [u8]),
    /// Fin de la saisie (`VEOF` en début de ligne, ou terminal fermé).
    Eof,
    /// Rien de prêt : attendre le bit [`crate::bits::READY`] de sa
    /// notification, puis redemander (le serveur ne diffère jamais une
    /// réponse).
    Wait,
    /// Les réglages.
    Attr(Termios),
    /// La taille.
    Winsize(Winsize),
    /// Le groupe de premier plan, s'il y en a un.
    Foreground(Option<Group>),
    /// Le groupe du client.
    Group(Group),
    /// Refus.
    Refused(Refusal),
}

/// Pourquoi une trame est illisible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    /// Plus courte que l'en-tête, ou plus longue que [`FRAME_MAX`].
    Size,
    /// Code inconnu.
    Code,
    /// Version autre que [`VERSION`].
    Version,
    /// Octets réservés non nuls.
    Reserved,
    /// Corps de la mauvaise taille.
    Body,
    /// Argument ou champ hors bornes.
    Value,
}

mod code {
    pub const ATTACH: u8 = 0x01;
    pub const DETACH: u8 = 0x02;
    pub const WRITE: u8 = 0x03;
    pub const READ: u8 = 0x04;
    pub const GET_ATTR: u8 = 0x05;
    pub const SET_ATTR: u8 = 0x06;
    pub const GET_WINSIZE: u8 = 0x07;
    pub const SET_WINSIZE: u8 = 0x08;
    pub const GET_FOREGROUND: u8 = 0x09;
    pub const SET_FOREGROUND: u8 = 0x0A;
    pub const GET_GROUP: u8 = 0x0B;
    pub const END_JOB: u8 = 0x0C;

    pub const DONE: u8 = 0x81;
    pub const WRITTEN: u8 = 0x82;
    pub const DATA: u8 = 0x83;
    pub const EOF: u8 = 0x84;
    pub const ATTR: u8 = 0x85;
    pub const WINSIZE: u8 = 0x86;
    pub const FOREGROUND: u8 = 0x87;
    pub const WAIT: u8 = 0x88;
    pub const GROUP: u8 = 0x89;
    pub const REFUSED: u8 = 0xFF;
}

/// En-tête lu : code, argument, corps.
fn split(frame: &[u8]) -> Result<(u8, u32, &[u8]), WireError> {
    if frame.len() < HEADER || frame.len() > FRAME_MAX {
        return Err(WireError::Size);
    }
    let mut reader = Reader::new(frame);
    let op = reader.u8().map_err(|_| WireError::Size)?;
    let version = reader.u8().map_err(|_| WireError::Size)?;
    let reserved = reader.u16_le().map_err(|_| WireError::Size)?;
    let arg = reader.u32_le().map_err(|_| WireError::Size)?;
    if version != VERSION {
        return Err(WireError::Version);
    }
    if reserved != 0 {
        return Err(WireError::Reserved);
    }
    Ok((op, arg, reader.rest()))
}

/// Écrit l'en-tête et le corps dans `out` ; rend la longueur.
fn put(out: &mut [u8; FRAME_MAX], op: u8, arg: u32, body: &[u8]) -> usize {
    let [a0, a1, a2, a3] = arg.to_le_bytes();
    let header = [op, VERSION, 0, 0, a0, a1, a2, a3];
    let (head, tail) = out.split_at_mut(HEADER);
    head.copy_from_slice(&header);
    // Le corps est toujours au plus `DATA_MAX` octets : tronqué sinon, ce
    // qu'aucun appel de ce module ne fait.
    let n = body.len().min(tail.len());
    if let (Some(dst), Some(src)) = (tail.get_mut(..n), body.get(..n)) {
        dst.copy_from_slice(src);
    }
    HEADER.saturating_add(n)
}

fn empty(body: &[u8], arg: u32) -> Result<(), WireError> {
    if !body.is_empty() {
        return Err(WireError::Body);
    }
    if arg != 0 {
        return Err(WireError::Value);
    }
    Ok(())
}

fn group(arg: u32) -> Result<Group, WireError> {
    Group::new(arg).ok_or(WireError::Value)
}

fn length(arg: u32) -> Result<u16, WireError> {
    let n = u16::try_from(arg).map_err(|_| WireError::Value)?;
    if n == 0 || usize::from(n) > DATA_MAX {
        return Err(WireError::Value);
    }
    Ok(n)
}

impl<'a> Request<'a> {
    /// Lit une demande.
    ///
    /// # Errors
    ///
    /// Toute trame qui n'est pas exactement une demande de ce protocole.
    pub fn decode(frame: &'a [u8]) -> Result<Self, WireError> {
        let (op, arg, body) = split(frame)?;
        Ok(match op {
            code::ATTACH => {
                if !body.is_empty() {
                    return Err(WireError::Body);
                }
                Self::Attach(Join::decode(arg))
            }
            code::DETACH => {
                empty(body, arg)?;
                Self::Detach
            }
            code::WRITE => {
                if arg != 0 {
                    return Err(WireError::Value);
                }
                if body.is_empty() {
                    return Err(WireError::Body);
                }
                Self::Write(body)
            }
            code::READ => {
                if !body.is_empty() {
                    return Err(WireError::Body);
                }
                Self::Read(length(arg)?)
            }
            code::GET_ATTR => {
                empty(body, arg)?;
                Self::GetAttr
            }
            code::SET_ATTR => {
                let when = match arg {
                    0 => When::Now,
                    1 => When::Drain,
                    2 => When::Flush,
                    _ => return Err(WireError::Value),
                };
                Self::SetAttr(when, Termios::decode(body)?)
            }
            code::GET_WINSIZE => {
                empty(body, arg)?;
                Self::GetWinsize
            }
            code::SET_WINSIZE => {
                if arg != 0 {
                    return Err(WireError::Value);
                }
                Self::SetWinsize(Winsize::decode(body)?)
            }
            code::GET_FOREGROUND => {
                empty(body, arg)?;
                Self::GetForeground
            }
            code::SET_FOREGROUND => {
                if !body.is_empty() {
                    return Err(WireError::Body);
                }
                Self::SetForeground(group(arg)?)
            }
            code::GET_GROUP => {
                empty(body, arg)?;
                Self::GetGroup
            }
            code::END_JOB => {
                if !body.is_empty() {
                    return Err(WireError::Body);
                }
                Self::EndJob(group(arg)?)
            }
            _ => return Err(WireError::Code),
        })
    }

    /// Écrit la demande dans `out` ; rend la longueur de la trame.
    ///
    /// # Errors
    ///
    /// [`WireError::Value`] pour une inscription dans le groupe
    /// [`JOIN_NEW`], une écriture vide ou de plus de
    /// [`DATA_MAX`] octets, ou une lecture de 0 ou de plus de
    /// [`DATA_MAX`] octets : ce que [`Request::decode`] refuserait.
    pub fn encode(&self, out: &mut [u8; FRAME_MAX]) -> Result<usize, WireError> {
        let mut scratch = [0u8; TERMIOS_BYTES];
        Ok(match *self {
            // `Group(u32::MAX)` se lirait `New` : jamais un groupe attribué.
            Self::Attach(Join::Group(g)) if g.get() == JOIN_NEW => return Err(WireError::Value),
            Self::Attach(join) => put(out, code::ATTACH, join.encode(), &[]),
            Self::Detach => put(out, code::DETACH, 0, &[]),
            Self::Write(bytes) => {
                if bytes.is_empty() || bytes.len() > DATA_MAX {
                    return Err(WireError::Value);
                }
                put(out, code::WRITE, 0, bytes)
            }
            Self::Read(n) => put(out, code::READ, u32::from(length(u32::from(n))?), &[]),
            Self::GetAttr => put(out, code::GET_ATTR, 0, &[]),
            Self::SetAttr(when, t) => {
                let when = match when {
                    When::Now => 0,
                    When::Drain => 1,
                    When::Flush => 2,
                };
                t.encode(&mut scratch);
                put(out, code::SET_ATTR, when, &scratch)
            }
            Self::GetWinsize => put(out, code::GET_WINSIZE, 0, &[]),
            Self::SetWinsize(w) => put(out, code::SET_WINSIZE, 0, &w.encode()),
            Self::GetForeground => put(out, code::GET_FOREGROUND, 0, &[]),
            Self::SetForeground(g) => put(out, code::SET_FOREGROUND, g.get(), &[]),
            Self::GetGroup => put(out, code::GET_GROUP, 0, &[]),
            Self::EndJob(g) => put(out, code::END_JOB, g.get(), &[]),
        })
    }
}

impl<'a> Reply<'a> {
    /// Lit une réponse (côté client : le serveur est aussi une donnée
    /// hostile).
    ///
    /// # Errors
    ///
    /// Toute trame qui n'est pas exactement une réponse de ce protocole.
    pub fn decode(frame: &'a [u8]) -> Result<Self, WireError> {
        let (op, arg, body) = split(frame)?;
        Ok(match op {
            code::DONE => {
                empty(body, arg)?;
                Self::Done
            }
            code::WRITTEN => {
                if !body.is_empty() {
                    return Err(WireError::Body);
                }
                Self::Written(length(arg)?)
            }
            code::DATA => {
                if arg != 0 {
                    return Err(WireError::Value);
                }
                Self::Data(body)
            }
            code::EOF => {
                empty(body, arg)?;
                Self::Eof
            }
            code::WAIT => {
                empty(body, arg)?;
                Self::Wait
            }
            code::ATTR => {
                if arg != 0 {
                    return Err(WireError::Value);
                }
                Self::Attr(Termios::decode(body)?)
            }
            code::WINSIZE => {
                if arg != 0 {
                    return Err(WireError::Value);
                }
                Self::Winsize(Winsize::decode(body)?)
            }
            code::FOREGROUND => {
                if !body.is_empty() {
                    return Err(WireError::Body);
                }
                Self::Foreground(Group::new(arg))
            }
            code::GROUP => {
                if !body.is_empty() {
                    return Err(WireError::Body);
                }
                Self::Group(group(arg)?)
            }
            code::REFUSED => {
                if !body.is_empty() {
                    return Err(WireError::Body);
                }
                Self::Refused(Refusal::from_code(arg).ok_or(WireError::Value)?)
            }
            _ => return Err(WireError::Code),
        })
    }

    /// Écrit la réponse dans `out` ; rend la longueur de la trame.
    ///
    /// # Errors
    ///
    /// [`WireError::Value`] pour des données de plus de [`DATA_MAX`]
    /// octets, ou un compte écrit hors de 1 à [`DATA_MAX`].
    pub fn encode(&self, out: &mut [u8; FRAME_MAX]) -> Result<usize, WireError> {
        let mut scratch = [0u8; TERMIOS_BYTES];
        Ok(match *self {
            Self::Done => put(out, code::DONE, 0, &[]),
            Self::Written(n) => put(out, code::WRITTEN, u32::from(length(u32::from(n))?), &[]),
            Self::Data(bytes) => {
                if bytes.len() > DATA_MAX {
                    return Err(WireError::Value);
                }
                put(out, code::DATA, 0, bytes)
            }
            Self::Eof => put(out, code::EOF, 0, &[]),
            Self::Wait => put(out, code::WAIT, 0, &[]),
            Self::Attr(t) => {
                t.encode(&mut scratch);
                put(out, code::ATTR, 0, &scratch)
            }
            Self::Winsize(w) => put(out, code::WINSIZE, 0, &w.encode()),
            Self::Foreground(g) => put(out, code::FOREGROUND, g.map_or(0, Group::get), &[]),
            Self::Group(g) => put(out, code::GROUP, g.get(), &[]),
            Self::Refused(r) => put(out, code::REFUSED, r as u32, &[]),
        })
    }
}

impl Reply<'_> {
    /// La réponse convient à la demande `request` : le bon genre, et pas
    /// plus d'octets que demandés ou écrits. Un client refuse toute autre
    /// réponse : le serveur est une donnée hostile.
    #[must_use]
    pub fn answers(&self, request: &Request<'_>) -> bool {
        if matches!(self, Self::Refused(_)) {
            return true;
        }
        match *request {
            Request::Attach(_) => matches!(self, Self::Group(_)),
            Request::Detach
            | Request::SetAttr(..)
            | Request::SetWinsize(_)
            | Request::SetForeground(_)
            | Request::EndJob(_) => matches!(self, Self::Done),
            Request::Write(bytes) => {
                matches!(*self, Self::Written(n) if usize::from(n) <= bytes.len())
            }
            Request::Read(n) => match *self {
                Self::Data(data) => data.len() <= usize::from(n),
                Self::Eof | Self::Wait => true,
                _ => false,
            },
            Request::GetAttr => matches!(self, Self::Attr(_)),
            Request::GetWinsize => matches!(self, Self::Winsize(_)),
            Request::GetForeground => matches!(self, Self::Foreground(_)),
            Request::GetGroup => matches!(self, Self::Group(_)),
        }
    }
}

impl Termios {
    /// Les réglages encodés : `iflag`, `oflag`, `lflag` (`u32`
    /// petit-boutistes), puis les huit caractères de contrôle.
    pub fn encode(&self, out: &mut [u8; TERMIOS_BYTES]) {
        let mut bytes = [0u8; TERMIOS_BYTES];
        let words = [self.iflag.bits(), self.oflag.bits(), self.lflag.bits()];
        for (chunk, word) in bytes.chunks_exact_mut(4).zip(words) {
            chunk.copy_from_slice(&word.to_le_bytes());
        }
        if let Some(cc) = bytes.get_mut(12..) {
            cc.copy_from_slice(&self.cc);
        }
        *out = bytes;
    }

    /// Lit des réglages : drapeaux connus seulement, caractères de
    /// contrôle bornés (voir [`Termios::supported`]).
    ///
    /// # Errors
    ///
    /// [`WireError::Body`] hors de [`TERMIOS_BYTES`] octets,
    /// [`WireError::Value`] pour un drapeau inconnu ou un réglage refusé.
    pub fn decode(body: &[u8]) -> Result<Self, WireError> {
        if body.len() != TERMIOS_BYTES {
            return Err(WireError::Body);
        }
        let mut reader = Reader::new(body);
        let iflag = reader.u32_le().map_err(|_| WireError::Body)?;
        let oflag = reader.u32_le().map_err(|_| WireError::Body)?;
        let lflag = reader.u32_le().map_err(|_| WireError::Body)?;
        let cc = reader.array::<8>().map_err(|_| WireError::Body)?;
        let termios = Self {
            iflag: crate::InputFlags::from_bits(iflag).ok_or(WireError::Value)?,
            oflag: crate::OutputFlags::from_bits(oflag).ok_or(WireError::Value)?,
            lflag: crate::LocalFlags::from_bits(lflag).ok_or(WireError::Value)?,
            cc,
        };
        if !termios.supported() {
            return Err(WireError::Value);
        }
        Ok(termios)
    }
}

impl Winsize {
    /// La taille encodée : lignes, colonnes, largeur et hauteur en points
    /// (`u16` petit-boutistes).
    #[must_use]
    pub fn encode(&self) -> [u8; WINSIZE_BYTES] {
        let [r0, r1] = self.rows.to_le_bytes();
        let [c0, c1] = self.cols.to_le_bytes();
        let [x0, x1] = self.xpixel.to_le_bytes();
        let [y0, y1] = self.ypixel.to_le_bytes();
        [r0, r1, c0, c1, x0, x1, y0, y1]
    }

    /// Lit une taille.
    ///
    /// # Errors
    ///
    /// [`WireError::Body`] hors de [`WINSIZE_BYTES`] octets.
    pub fn decode(body: &[u8]) -> Result<Self, WireError> {
        if body.len() != WINSIZE_BYTES {
            return Err(WireError::Body);
        }
        let mut reader = Reader::new(body);
        let mut next = || reader.u16_le().map_err(|_| WireError::Body);
        Ok(Self {
            rows: next()?,
            cols: next()?,
            xpixel: next()?,
            ypixel: next()?,
        })
    }
}
