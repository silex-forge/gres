//! Les clients d'un terminal : qui est inscrit, dans quel groupe, qui est
//! au premier plan, qui mène la session ; ce que le terminal doit faire en
//! appels système sort en effets ([`Served`], [`Session::take_notifications`],
//! [`Session::take_released`]).
//!
//! Identité : un client s'inscrit ([`Request::Attach`]) par la poignée qu'il
//! a reçue (étiquette quelconque, celle du terminal), avec une poignée de
//! notification. Le terminal lui rend une poignée à lui, d'étiquette
//! [`CLIENT_TAG`] | génération | place : c'est par elle que le client parle
//! ensuite, et que le serveur le reconnaît. Une étiquette qui ne correspond
//! plus à sa place (client parti, évincé) est refusée
//! ([`Refusal::NotAttached`]) : le client se réinscrit.
//!
//! Bornes : [`CLIENTS_MAX`] clients ; table pleine, l'inscription évince le
//! client le moins récemment servi qui n'est ni le meneur ni au premier
//! plan (à défaut, le moins récent hors meneur). Une demande coûte au plus
//! un parcours de la table et de la trame.
//!
//! Hors du premier plan, une lecture attend le premier plan
//! ([`Reply::Wait`], puis [`bits::READY`] quand le premier plan change) :
//! pas de `SIGTTIN`. Tout client peut s'inscrire dans tout groupe : ils
//! partagent tous la poignée d'un même terminal, comme une session POSIX.

use crate::discipline::{Discipline, Input, Read, Screen};
use crate::wire::{DATA_MAX, FRAME_MAX, Refusal, Reply, Request};
use crate::{Group, Winsize, bits};

/// Clients d'un terminal, au plus.
pub const CLIENTS_MAX: usize = 32;
/// Bit d'étiquette des poignées données aux clients inscrits.
pub const CLIENT_TAG: u64 = 1 << 62;
const SLOT_MASK: u64 = 0xFF;

const _: () = assert!(CLIENTS_MAX >= 2 && CLIENTS_MAX <= 256);

/// Un client inscrit.
#[derive(Debug, Clone, Copy)]
struct Client {
    tag: u64,
    group: Group,
    /// Instant du dernier service (horloge de la session).
    used: u64,
    /// A reçu [`Reply::Wait`] et attend [`bits::READY`].
    waiting: bool,
    /// Bits à lui notifier.
    bits: u64,
}

/// Une inscription acceptée : ce que le terminal doit faire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attached {
    /// Place du client : garder la poignée de notification reçue à cette
    /// place (en fermant celle qui y était).
    pub slot: usize,
    /// Étiquette de la poignée à donner au client avec la réponse
    /// (`handle_duplicate` du point de terminaison, étiquette posée).
    pub tag: u64,
}

/// Une demande servie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Served {
    /// Octets de la réponse, au début du tampon de sortie.
    pub len: usize,
    /// Une inscription : à faire **après** [`Session::take_released`]. Sans
    /// elle, toute poignée reçue avec la demande est à fermer.
    pub attached: Option<Attached>,
}

/// Les clients et la discipline d'un terminal.
#[derive(Debug, Clone)]
pub struct Session {
    discipline: Discipline,
    winsize: Winsize,
    clients: [Option<Client>; CLIENTS_MAX],
    leader: Option<usize>,
    foreground: Option<Group>,
    generation: u64,
    clock: u64,
    released: [Option<(usize, u64)>; CLIENTS_MAX],
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    /// Un terminal neuf, sans client.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            discipline: Discipline::new(),
            winsize: Winsize {
                rows: 24,
                cols: 80,
                xpixel: 0,
                ypixel: 0,
            },
            clients: [None; CLIENTS_MAX],
            leader: None,
            foreground: None,
            generation: 0,
            clock: 0,
            released: [None; CLIENTS_MAX],
        }
    }

    /// La discipline de ligne.
    #[must_use]
    pub const fn discipline(&self) -> &Discipline {
        &self.discipline
    }

    /// La taille de la fenêtre.
    #[must_use]
    pub const fn winsize(&self) -> Winsize {
        self.winsize
    }

    /// Le groupe de premier plan.
    #[must_use]
    pub const fn foreground(&self) -> Option<Group> {
        self.foreground
    }

    /// La place du meneur de session.
    #[must_use]
    pub const fn leader(&self) -> Option<usize> {
        self.leader
    }

    /// Clients inscrits.
    #[must_use]
    pub fn clients(&self) -> usize {
        self.clients.iter().flatten().count()
    }

    /// Le groupe du client de la place `slot`.
    #[must_use]
    pub fn group_of(&self, slot: usize) -> Option<Group> {
        self.clients.get(slot).copied().flatten().map(|c| c.group)
    }

    /// Des touches.
    pub fn key(&mut self, bytes: &[u8], screen: &mut impl Screen) {
        for &byte in bytes {
            match self.discipline.key(byte, screen) {
                Input::Signal(signal) => self.raise_foreground(signal),
                Input::Ready => self.wake_foreground(),
                Input::Edited | Input::Refused => {}
            }
        }
    }

    /// La fenêtre change de taille.
    pub fn resize(&mut self, winsize: Winsize) {
        if winsize != self.winsize {
            self.winsize = winsize;
            self.raise_foreground(bits::WINCH);
        }
    }

    /// Le terminal est fermé : `HUP` à tous, fin de saisie pour toute
    /// lecture, écritures refusées.
    pub fn hang_up(&mut self) {
        self.discipline.hang_up();
        for client in self.clients.iter_mut().flatten() {
            client.bits |= bits::HUP | bits::READY;
            client.waiting = false;
        }
    }

    /// Les notifications à faire : `notify(slot, bits)` pour chaque client
    /// qui en a, puis plus rien en attente.
    pub fn take_notifications(&mut self, mut notify: impl FnMut(usize, u64)) {
        for (slot, client) in self.clients.iter_mut().enumerate() {
            if let Some(client) = client
                && client.bits != 0
            {
                notify(slot, client.bits);
                client.bits = 0;
            }
        }
    }

    /// Les places libérées : `release(slot, tag)` pour chacune — fermer la
    /// poignée de notification de la place, révoquer l'étiquette. Une place
    /// libérée que le terminal ne vide pas à temps est oubliée sans danger :
    /// l'étiquette ne correspond plus à rien.
    pub fn take_released(&mut self, mut release: impl FnMut(usize, u64)) {
        for entry in &mut self.released {
            if let Some((slot, tag)) = entry.take() {
                release(slot, tag);
            }
        }
    }

    fn raise_foreground(&mut self, signal: u64) {
        let Some(group) = self.foreground else {
            return;
        };
        for client in self.clients.iter_mut().flatten() {
            if client.group == group {
                client.bits |= signal;
            }
        }
    }

    fn wake_foreground(&mut self) {
        let Some(group) = self.foreground else {
            return;
        };
        for client in self.clients.iter_mut().flatten() {
            if client.group == group && client.waiting {
                client.waiting = false;
                client.bits |= bits::READY;
            }
        }
    }

    fn release(&mut self, slot: usize) {
        let Some(client) = self.clients.get_mut(slot).and_then(Option::take) else {
            return;
        };
        if self.leader == Some(slot) {
            self.leader = None;
        }
        if let Some(entry) = self.released.iter_mut().find(|e| e.is_none()) {
            *entry = Some((slot, client.tag));
        }
    }

    /// La place à donner : une libre, sinon celle du client à évincer.
    fn place(&self) -> usize {
        if let Some(free) = self.clients.iter().position(Option::is_none) {
            return free;
        }
        let candidates = |background: bool| {
            self.clients
                .iter()
                .enumerate()
                .filter_map(|(slot, c)| c.map(|c| (slot, c)))
                .filter(|&(slot, _)| Some(slot) != self.leader)
                .filter(move |(_, c)| !background || Some(c.group) != self.foreground)
                .min_by_key(|(_, c)| c.used)
                .map(|(slot, _)| slot)
        };
        // Au moins deux places, une seule pour le meneur.
        candidates(true).or_else(|| candidates(false)).unwrap_or(0)
    }

    fn slot_of(&self, tag: u64) -> Option<usize> {
        if tag & CLIENT_TAG == 0 {
            return None;
        }
        let slot = usize::try_from(tag & SLOT_MASK).ok()?;
        let client = self.clients.get(slot).copied().flatten()?;
        (client.tag == tag).then_some(slot)
    }

    fn attach(&mut self, group: Group) -> Attached {
        let slot = self.place();
        self.release(slot);
        self.generation = self.generation.wrapping_add(1);
        // Génération sur les bits 8 à 61, place sur les bits 0 à 7.
        let tag = CLIENT_TAG
            | (self.generation << 8 & !(CLIENT_TAG | 1 << 63))
            | u64::try_from(slot).unwrap_or(0) & SLOT_MASK;
        if let Some(entry) = self.clients.get_mut(slot) {
            *entry = Some(Client {
                tag,
                group,
                used: self.clock,
                waiting: false,
                bits: 0,
            });
        }
        if self.leader.is_none() {
            self.leader = Some(slot);
            if self.foreground.is_none() {
                self.foreground = Some(group);
            }
        }
        Attached { slot, tag }
    }

    /// Sert une demande reçue par la poignée d'étiquette `tag`, avec
    /// `handles` poignées jointes ; la réponse est écrite dans `out`.
    pub fn serve(
        &mut self,
        tag: u64,
        frame: &[u8],
        handles: usize,
        out: &mut [u8; FRAME_MAX],
        screen: &mut impl Screen,
    ) -> Served {
        self.clock = self.clock.wrapping_add(1);
        let mut data = [0u8; DATA_MAX];
        let (reply, attached) = self.answer(tag, frame, handles, &mut data, screen);
        let len = reply
            .encode(out)
            .or_else(|_| Reply::Refused(Refusal::BadRequest).encode(out))
            .unwrap_or(0);
        Served { len, attached }
    }

    fn answer<'d>(
        &mut self,
        tag: u64,
        frame: &[u8],
        handles: usize,
        data: &'d mut [u8; DATA_MAX],
        screen: &mut impl Screen,
    ) -> (Reply<'d>, Option<Attached>) {
        let refused = |why| (Reply::Refused(why), None);
        let Ok(request) = Request::decode(frame) else {
            return refused(Refusal::BadRequest);
        };
        let wants = usize::from(matches!(request, Request::Attach(_)));
        if handles != wants {
            return refused(Refusal::BadRequest);
        }
        if let Request::Attach(group) = request {
            if self.discipline.hung_up() {
                return refused(Refusal::HungUp);
            }
            return (Reply::Done, Some(self.attach(group)));
        }
        let Some(slot) = self.slot_of(tag) else {
            return refused(Refusal::NotAttached);
        };
        let clock = self.clock;
        let Some(client) = self.clients.get_mut(slot).and_then(Option::as_mut) else {
            return refused(Refusal::NotAttached);
        };
        client.used = clock;
        let group = client.group;
        let reply = match request {
            Request::Attach(_) => Reply::Refused(Refusal::BadRequest),
            Request::Detach => {
                self.release(slot);
                Reply::Done
            }
            Request::Write(bytes) => {
                if self.discipline.hung_up() {
                    Reply::Refused(Refusal::HungUp)
                } else {
                    self.discipline.write(bytes, screen);
                    // `bytes` : 1 à DATA_MAX octets (décodé).
                    Reply::Written(u16::try_from(bytes.len()).unwrap_or(0))
                }
            }
            Request::Read(n) => self.read(slot, group, usize::from(n), data),
            Request::GetAttr => Reply::Attr(self.discipline.termios()),
            Request::SetAttr(when, termios) => {
                self.discipline.set_termios(termios, when);
                if self.discipline.readable() {
                    self.wake_foreground();
                }
                Reply::Done
            }
            Request::GetWinsize => Reply::Winsize(self.winsize),
            Request::SetWinsize(winsize) => {
                self.resize(winsize);
                Reply::Done
            }
            Request::GetForeground => Reply::Foreground(self.foreground),
            Request::GetGroup => Reply::Group(group),
            Request::SetForeground(group) => {
                if self.leader == Some(slot) {
                    if self.foreground != Some(group) {
                        self.foreground = Some(group);
                        self.wake_foreground();
                    }
                    Reply::Done
                } else {
                    Reply::Refused(Refusal::NotLeader)
                }
            }
        };
        (reply, None)
    }

    fn read<'d>(
        &mut self,
        slot: usize,
        group: Group,
        n: usize,
        data: &'d mut [u8; DATA_MAX],
    ) -> Reply<'d> {
        let wait = |session: &mut Self| {
            if let Some(Some(client)) = session.clients.get_mut(slot) {
                client.waiting = true;
            }
            Reply::Wait
        };
        if self.discipline.hung_up() {
            return Reply::Eof;
        }
        if self.foreground != Some(group) {
            return wait(self);
        }
        let Some(buffer) = data.get_mut(..n) else {
            return Reply::Refused(Refusal::BadRequest);
        };
        match self.discipline.read(buffer) {
            Read::Data(k) => Reply::Data(data.get(..k).unwrap_or(&[])),
            Read::Eof => Reply::Eof,
            Read::Wait => wait(self),
        }
    }
}
