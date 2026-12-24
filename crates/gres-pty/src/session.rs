//! Les clients d'un terminal : qui est inscrit, dans quel groupe, qui est
//! au premier plan, qui mène la session ; ce que le terminal doit faire en
//! appels système sort en effets ([`Served`], [`Session::take_notifications`],
//! [`Session::take_released`]).
//!
//! Le modèle d'accès est écrit dans `docs/gres-pty-acces.md` ; en bref :
//!
//! - **Identité** : un client parle par la poignée que le terminal lui a
//!   donnée, d'étiquette [`CLIENT_TAG`] | génération | place, que personne
//!   d'autre ne peut poser. Une étiquette qui ne correspond plus à sa place
//!   est refusée ([`Refusal::NotAttached`]).
//! - **Entrée** : la poignée de base n'inscrit qu'une fois, le meneur, dans
//!   un groupe neuf qui prend le premier plan. Tout autre client est
//!   inscrit par un client déjà inscrit (son parent), dans le groupe du
//!   parent, dans un groupe neuf, ou dans un groupe que le parent a créé
//!   ([`Join`]). Le serveur attribue les numéros de groupe.
//! - **Premier plan** : hors de lui, une lecture est refusée
//!   ([`Refusal::NotForeground`]) ; réglages et taille sont au premier plan
//!   et au meneur. Seul le meneur change le premier plan.
//! - **Bornes** : [`CLIENTS_MAX`] clients, aucune éviction (table pleine :
//!   [`Refusal::TooManyClients`]) ; chaque enfant direct du meneur ouvre un
//!   compte d'au plus [`ACCOUNT_MAX`] places pour lui et tout ce qu'il
//!   inscrit ([`Refusal::Quota`]). Une demande coûte au plus quelques
//!   parcours de la table et un de la trame.
//! - **Places rendues** : par `Detach`, par [`Session::abort_attach`], par
//!   [`Session::client_died`] ; la place qui ouvre un compte emporte tout
//!   le compte en partant (`HUP | READY` à ceux qui restaient) ; le meneur
//!   rend un travail entier d'une demande ([`Request::EndJob`]).
//! - **Fin** : le départ du meneur ferme la session ([`Session::hang_up`]) ;
//!   il n'y a jamais d'autre meneur, et plus rien n'est servi que les
//!   lectures (fin de saisie), les `Get…` et `Detach`.

use crate::discipline::{Discipline, Input, Read, Screen};
use crate::wire::{DATA_MAX, FRAME_MAX, JOIN_NEW, Join, Refusal, Reply, Request};
use crate::{Group, Winsize, bits, wipe};

/// Clients d'un terminal, au plus.
pub const CLIENTS_MAX: usize = 32;
/// Places d'un compte, au plus : un travail hostile ne prend jamais plus de
/// la moitié de la table.
pub const ACCOUNT_MAX: usize = CLIENTS_MAX / 2;
/// Bit d'étiquette des poignées données aux clients inscrits.
pub const CLIENT_TAG: u64 = 1 << 62;
const SLOT_MASK: u64 = 0xFF;

const _: () = assert!(CLIENTS_MAX >= 2 && CLIENTS_MAX <= 256);

/// Un client inscrit.
#[derive(Debug, Clone, Copy)]
struct Client {
    tag: u64,
    group: Group,
    /// Étiquette du créateur de son groupe.
    creator: u64,
    /// Étiquette du compte qui paie sa place (0 : le meneur, sans compte).
    account: u64,
    /// A reçu [`Reply::Wait`] et attend [`bits::READY`].
    waiting: bool,
    /// Bits à lui notifier.
    bits: u64,
}

/// Une inscription acceptée : ce que le terminal doit faire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attached {
    /// Place du client : garder la poignée de notification reçue à cette
    /// place.
    pub slot: usize,
    /// Étiquette de la poignée à donner au client avec la réponse
    /// (`handle_duplicate` du point de terminaison, étiquette posée). Si
    /// le terminal ne peut pas la donner : [`Session::abort_attach`].
    pub tag: u64,
    /// C'est le meneur : la poignée de base ne sert plus, le terminal peut
    /// révoquer son étiquette **après** sa réponse (l'appel du meneur passe
    /// encore par elle).
    pub leader: bool,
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

/// Les clients et la discipline d'un terminal. Ni `Clone`, ni `Debug` des
/// tampons : la saisie peut être une phrase secrète.
pub struct Session {
    discipline: Discipline,
    winsize: Winsize,
    clients: [Option<Client>; CLIENTS_MAX],
    leader: Option<usize>,
    /// Un meneur s'est inscrit : la poignée de base ne sert plus.
    led: bool,
    foreground: Option<Group>,
    generation: u64,
    next_group: u32,
    released: [Option<Released>; CLIENTS_MAX],
}

/// Une place rendue, à défaire chez le terminal ([`Session::take_released`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Released {
    /// La place.
    pub slot: usize,
    /// L'étiquette de sa poignée, à révoquer.
    pub tag: u64,
    /// Bits à notifier sur la notification de la place **avant** de la
    /// fermer (0 : rien) : `HUP | READY` pour un client que le départ d'un
    /// autre a sorti (son travail est fini).
    pub bits: u64,
}

impl core::fmt::Debug for Session {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Session")
            .field("discipline", &self.discipline)
            .field("winsize", &self.winsize)
            .field("clients", &self.clients())
            .field("leader", &self.leader)
            .field("foreground", &self.foreground)
            .finish_non_exhaustive()
    }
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
            led: false,
            foreground: None,
            generation: 0,
            next_group: 0,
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
                Input::Ready => self.wake_waiting(),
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

    /// Le terminal est fermé, ou son meneur est parti (le terminal appelle
    /// aussi ceci quand il apprend la mort du meneur) : `HUP` à tous, fin
    /// de saisie pour toute lecture ; il n'y a plus de meneur, et plus rien
    /// n'est servi que les lectures, les `Get…` et `Detach`.
    pub fn hang_up(&mut self) {
        self.discipline.hang_up();
        self.leader = None;
        for client in self.clients.iter_mut().flatten() {
            client.bits |= bits::HUP | bits::READY;
            client.waiting = false;
        }
    }

    /// Le terminal n'a pas pu remettre sa poignée au client de la place
    /// `slot` (duplication ou réponse refusée) : l'inscription est défaite,
    /// sans notification (le client n'a jamais existé). Pour le meneur, la
    /// session est fermée. `slot` et `tag` sont ceux de [`Attached`] ; sans
    /// effet s'ils ne désignent plus ce client.
    pub fn abort_attach(&mut self, slot: usize, tag: u64) {
        self.client_died(slot, tag);
    }

    /// Le client de la place `slot` est mort sans `Detach`, si le terminal
    /// l'apprend : sa place est rendue, avec tout son compte s'il l'ouvrait ;
    /// pour le meneur, la session est fermée. Le terminal n'apprend
    /// aujourd'hui que la mort du meneur (son propre enfant) ; celle des
    /// autres attend de Basalte une notification de poignée orpheline : d'ici
    /// là, leurs places reviennent par le `Detach` de leur parent, par le
    /// départ de la tête de leur compte, ou par [`Request::EndJob`].
    ///
    /// Le client est désigné par sa place **et** son étiquette (celles de
    /// [`Attached`]) : un avis tardif, arrivé après que la place a été
    /// rendue puis redonnée, est sans effet sur le nouvel occupant.
    pub fn client_died(&mut self, slot: usize, tag: u64) {
        // Un avis tardif : la place a été rendue, peut-être redonnée.
        if self
            .clients
            .get(slot)
            .and_then(Option::as_ref)
            .is_none_or(|c| c.tag != tag)
        {
            return;
        }
        let leader = self.leader == Some(slot);
        self.release(slot);
        if leader {
            self.hang_up();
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

    /// Les places libérées : `release(Released)` pour chacune — notifier
    /// ses bits s'il y en a, fermer la poignée de notification de la place,
    /// révoquer l'étiquette. À vider après **chaque** appel qui peut rendre
    /// une place ([`Session::serve`], [`Session::abort_attach`],
    /// [`Session::client_died`]) : la liste tient [`CLIENTS_MAX`] entrées,
    /// autant que de places, et une entrée de plus serait perdue (étiquette
    /// jamais révoquée ; aucun accès pour autant, la place ayant changé de
    /// génération).
    pub fn take_released(&mut self, mut release: impl FnMut(Released)) {
        for entry in &mut self.released {
            if let Some(released) = entry.take() {
                release(released);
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

    /// Les lectures en attente redemandent. Seul un client du premier plan
    /// attend (hors de lui, la lecture est refusée, et un changement de
    /// premier plan réveille tout le monde) : réveiller les attentes, c'est
    /// réveiller le premier plan. Au changement de premier plan, celles
    /// qui n'y sont plus reçoivent alors leur refus.
    fn wake_waiting(&mut self) {
        for client in self.clients.iter_mut().flatten() {
            if client.waiting {
                client.waiting = false;
                client.bits |= bits::READY;
            }
        }
    }

    /// Libère la place ; si elle ouvrait un compte, tout le compte part
    /// avec elle, et ceux qui y restaient reçoivent `HUP | READY`.
    fn release(&mut self, slot: usize) {
        let Some(client) = self.clients.get_mut(slot).and_then(Option::take) else {
            return;
        };
        if self.leader == Some(slot) {
            self.leader = None;
        }
        self.record(slot, client.tag, 0);
        if client.account == client.tag {
            self.release_where(|c| c.account == client.tag);
        }
    }

    /// Libère, avec `HUP | READY`, chaque client qui répond à `doomed`.
    fn release_where(&mut self, doomed: impl Fn(&Client) -> bool) {
        for slot in 0..CLIENTS_MAX {
            let Some(entry) = self.clients.get_mut(slot) else {
                continue;
            };
            if let Some(client) = entry.take_if(|c| doomed(c)) {
                self.record(slot, client.tag, client.bits | bits::HUP | bits::READY);
            }
        }
    }

    /// Une entrée de libération (vidée par le terminal après chaque appel :
    /// au plus une par place).
    fn record(&mut self, slot: usize, tag: u64, bits: u64) {
        if let Some(entry) = self.released.iter_mut().find(|e| e.is_none()) {
            *entry = Some(Released { slot, tag, bits });
        }
    }

    /// La fin du travail `group`, demandée par le meneur qui l'a récolté :
    /// ses membres et tous les comptes qu'ils ouvrent ou paient partent.
    fn end_job(&mut self, group: Group) {
        let mut accounts = [0u64; CLIENTS_MAX];
        for (account, client) in accounts.iter_mut().zip(self.clients.iter().flatten()) {
            if client.group == group {
                *account = client.account;
            }
        }
        self.release_where(|c| {
            c.group == group || (c.account != 0 && accounts.contains(&c.account))
        });
    }

    fn slot_of(&self, tag: u64) -> Option<usize> {
        if tag & CLIENT_TAG == 0 {
            return None;
        }
        let slot = usize::try_from(tag & SLOT_MASK).ok()?;
        let client = self.clients.get(slot).copied().flatten()?;
        (client.tag == tag).then_some(slot)
    }

    fn has_member(&self, group: Group) -> bool {
        self.clients.iter().flatten().any(|c| c.group == group)
    }

    /// Un numéro de groupe jamais donné : les numéros montent sans
    /// reboucler (un shell qui garderait le numéro d'un travail mort ne
    /// trouvera jamais un autre groupe derrière). Épuisés, après 2³² − 2
    /// groupes : `None`.
    fn fresh_group(&mut self) -> Option<Group> {
        let next = self.next_group.checked_add(1).filter(|&n| n != JOIN_NEW)?;
        self.next_group = next;
        Group::new(next)
    }

    /// Il reste une place.
    fn has_room(&self) -> bool {
        self.clients.iter().any(Option::is_none)
    }

    /// Une place libre et l'étiquette qui l'accompagnera.
    fn free_slot(&mut self) -> Option<(usize, u64)> {
        let slot = self.clients.iter().position(Option::is_none)?;
        self.generation = self.generation.wrapping_add(1);
        // Génération sur les bits 8 à 61, place sur les bits 0 à 7.
        let tag = CLIENT_TAG
            | (self.generation << 8 & !(CLIENT_TAG | 1 << 63))
            | u64::try_from(slot).unwrap_or(0) & SLOT_MASK;
        Some((slot, tag))
    }

    fn put(&mut self, slot: usize, client: Client) {
        if let Some(entry) = self.clients.get_mut(slot) {
            *entry = Some(client);
        }
    }

    /// L'inscription du meneur, par la poignée de base.
    fn attach_leader(&mut self, join: Join) -> Result<(Group, Attached), Refusal> {
        if self.led {
            return Err(Refusal::NotAttached);
        }
        if let Join::Group(_) = join {
            return Err(Refusal::NoGroup);
        }
        // Premier inscrit (tout client vient de lui) : la table est vide.
        let group = self.fresh_group().ok_or(Refusal::GroupsExhausted)?;
        let (slot, tag) = self.free_slot().ok_or(Refusal::TooManyClients)?;
        self.put(
            slot,
            Client {
                tag,
                group,
                creator: tag,
                account: 0,
                waiting: false,
                bits: 0,
            },
        );
        self.led = true;
        self.leader = Some(slot);
        self.foreground = Some(group);
        Ok((
            group,
            Attached {
                slot,
                tag,
                leader: true,
            },
        ))
    }

    /// L'inscription d'un enfant par le client de la place `parent`.
    fn attach_child(&mut self, parent: usize, join: Join) -> Result<(Group, Attached), Refusal> {
        let requester = self
            .clients
            .get(parent)
            .copied()
            .flatten()
            .ok_or(Refusal::NotAttached)?;
        let leads = self.leader == Some(parent);
        let (group, creator) = match join {
            // Le groupe du meneur n'a que lui : un enfant du meneur reçoit
            // un groupe neuf (`Own` y vaut `New`) ou un groupe de travail ;
            // il ne lira jamais l'invite du shell.
            Join::Own | Join::New if leads => (None, requester.tag),
            Join::Group(g) if leads && g == requester.group => return Err(Refusal::NoGroup),
            Join::Own => (Some(requester.group), requester.creator),
            Join::New => (None, requester.tag),
            Join::Group(g) if g == requester.group => (Some(g), requester.creator),
            Join::Group(g) => {
                let created = self
                    .clients
                    .iter()
                    .flatten()
                    .any(|c| c.group == g && c.creator == requester.tag);
                if !created {
                    return Err(Refusal::NoGroup);
                }
                (Some(g), requester.tag)
            }
        };
        // Le meneur n'a pas de compte ; ses enfants directs en ouvrent un.
        let account = (!leads).then_some(requester.account);
        if let Some(account) = account {
            let used = self
                .clients
                .iter()
                .flatten()
                .filter(|c| c.account == account)
                .count();
            if used >= ACCOUNT_MAX {
                return Err(Refusal::Quota);
            }
        }
        // La place d'abord : un refus ne consomme aucun numéro.
        if !self.has_room() {
            return Err(Refusal::TooManyClients);
        }
        let group = match group {
            Some(g) => g,
            None => self.fresh_group().ok_or(Refusal::GroupsExhausted)?,
        };
        let (slot, tag) = self.free_slot().ok_or(Refusal::TooManyClients)?;
        self.put(
            slot,
            Client {
                tag,
                group,
                creator,
                account: account.unwrap_or(tag),
                waiting: false,
                bits: 0,
            },
        );
        Ok((
            group,
            Attached {
                slot,
                tag,
                leader: false,
            },
        ))
    }

    /// Sert une demande reçue par la poignée d'étiquette `tag`, avec
    /// `handles` poignées jointes ; la réponse est écrite dans `out`, que le
    /// terminal efface après l'avoir envoyée (elle peut porter une ligne
    /// lue). Puis [`Session::take_released`] et
    /// [`Session::take_notifications`].
    pub fn serve(
        &mut self,
        tag: u64,
        frame: &[u8],
        handles: usize,
        out: &mut [u8; FRAME_MAX],
        screen: &mut impl Screen,
    ) -> Served {
        let mut data = [0u8; DATA_MAX];
        let (reply, attached) = self.answer(tag, frame, handles, &mut data, screen);
        let len = reply
            .encode(out)
            .or_else(|_| Reply::Refused(Refusal::BadRequest).encode(out))
            .unwrap_or(0);
        // La saisie lue ne reste que dans `out` : le terminal l'efface après
        // sa réponse (`out.fill(0)`).
        wipe(&mut data);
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
        let slot = self.slot_of(tag);
        if let Request::Attach(join) = request {
            if self.discipline.hung_up() {
                return refused(Refusal::HungUp);
            }
            let attached = match slot {
                None => self.attach_leader(join),
                Some(parent) => self.attach_child(parent, join),
            };
            return match attached {
                Ok((group, attached)) => (Reply::Group(group), Some(attached)),
                Err(why) => refused(why),
            };
        }
        let Some((slot, group)) = slot.and_then(|s| Some((s, self.group_of(s)?))) else {
            return refused(Refusal::NotAttached);
        };
        let leads = self.leader == Some(slot);
        let foreground = self.foreground == Some(group);
        // Session fermée : plus rien n'agit, seules les lectures (fin de
        // saisie), les `Get…` et `Detach` sont servis.
        if self.discipline.hung_up()
            && matches!(
                request,
                Request::Write(_)
                    | Request::SetAttr(..)
                    | Request::SetWinsize(_)
                    | Request::SetForeground(_)
                    | Request::EndJob(_)
            )
        {
            return refused(Refusal::HungUp);
        }
        let reply = match request {
            Request::Attach(_) => Reply::Refused(Refusal::BadRequest),
            Request::Detach => {
                self.release(slot);
                if leads {
                    self.hang_up();
                }
                Reply::Done
            }
            Request::Write(bytes) => {
                self.discipline.write(bytes, screen);
                // `bytes` : 1 à DATA_MAX octets (décodé).
                Reply::Written(u16::try_from(bytes.len()).unwrap_or(0))
            }
            Request::Read(n) => self.read(slot, foreground, usize::from(n), data),
            Request::GetAttr => Reply::Attr(self.discipline.termios()),
            Request::SetAttr(..) | Request::SetWinsize(_) if !(leads || foreground) => {
                Reply::Refused(Refusal::NotForeground)
            }
            Request::SetAttr(when, termios) => {
                self.discipline.set_termios(termios, when, screen);
                if self.discipline.readable() {
                    self.wake_waiting();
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
            Request::SetForeground(_) if !leads => Reply::Refused(Refusal::NotLeader),
            Request::SetForeground(target) if !self.has_member(target) => {
                Reply::Refused(Refusal::NoGroup)
            }
            Request::SetForeground(target) => {
                if self.foreground != Some(target) {
                    self.foreground = Some(target);
                    self.wake_waiting();
                }
                Reply::Done
            }
            Request::EndJob(_) if !leads => Reply::Refused(Refusal::NotLeader),
            Request::EndJob(target) if target == group => Reply::Refused(Refusal::NoGroup),
            Request::EndJob(target) => {
                self.end_job(target);
                Reply::Done
            }
        };
        (reply, None)
    }

    fn read<'d>(
        &mut self,
        slot: usize,
        foreground: bool,
        n: usize,
        data: &'d mut [u8; DATA_MAX],
    ) -> Reply<'d> {
        if self.discipline.hung_up() {
            return Reply::Eof;
        }
        if !foreground {
            return Reply::Refused(Refusal::NotForeground);
        }
        let Some(buffer) = data.get_mut(..n) else {
            return Reply::Refused(Refusal::BadRequest);
        };
        match self.discipline.read(buffer) {
            Read::Data(k) => Reply::Data(data.get(..k).unwrap_or(&[])),
            Read::Eof => Reply::Eof,
            Read::Wait => {
                if let Some(Some(client)) = self.clients.get_mut(slot) {
                    client.waiting = true;
                }
                Reply::Wait
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn attach(s: &mut Session, tag: u64, join: Join) -> Reply<'static> {
        let mut frame = [0u8; FRAME_MAX];
        let n = Request::Attach(join).encode(&mut frame).unwrap();
        let mut out = [0u8; FRAME_MAX];
        let served = s.serve(
            tag,
            frame.get(..n).unwrap(),
            1,
            &mut out,
            &mut |_: &[u8]| {},
        );
        match Reply::decode(out.get(..served.len).unwrap()).unwrap() {
            Reply::Group(g) => Reply::Group(g),
            Reply::Refused(why) => Reply::Refused(why),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn group_numbers_never_wrap_around() {
        let mut s = Session::new();
        assert!(matches!(attach(&mut s, 1, Join::Own), Reply::Group(_)));
        let lead = s.clients.iter().flatten().next().unwrap().tag;
        s.next_group = JOIN_NEW - 2;
        assert_eq!(
            attach(&mut s, lead, Join::New),
            Reply::Group(Group::new(JOIN_NEW - 1).unwrap()),
            "le dernier numéro"
        );
        assert_eq!(
            attach(&mut s, lead, Join::New),
            Reply::Refused(Refusal::GroupsExhausted),
            "épuisés : jamais un ancien numéro, et dit"
        );
        assert_eq!(
            attach(&mut s, lead, Join::Own),
            Reply::Refused(Refusal::GroupsExhausted),
            "un enfant du meneur demande aussi un groupe neuf"
        );
    }
}
