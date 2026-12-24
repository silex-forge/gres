//! Le modèle d'accès (docs/gres-pty-acces.md) : un client non fiable ne
//! lit pas la saisie d'un autre groupe (G1), n'évince personne (M1), ne
//! touche pas aux réglages du premier plan (M2), et le départ du meneur
//! ferme la session (M3).

// Code d'essai : paniquer est sa façon d'échouer.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use std::collections::HashMap;

use gres_pty::session::CLIENTS_MAX;
use gres_pty::wire::{FRAME_MAX, Join, Refusal, Reply, Request, When};
use gres_pty::{LocalFlags, Session, Termios, bits};

const BASE: u64 = 1;

struct Host {
    s: Session,
    notes: HashMap<usize, u64>,
    released: Vec<(usize, u64)>,
}

impl Host {
    fn new() -> Self {
        Self {
            s: Session::new(),
            notes: HashMap::new(),
            released: Vec::new(),
        }
    }

    fn drain(&mut self) {
        let notes = &mut self.notes;
        self.s
            .take_notifications(|slot, b| *notes.entry(slot).or_default() |= b);
        let released = &mut self.released;
        self.s.take_released(|slot, tag| released.push((slot, tag)));
    }

    fn raw(&mut self, tag: u64, request: Request<'_>) -> (Vec<u8>, Option<(usize, u64)>) {
        let mut frame = [0u8; FRAME_MAX];
        let n = request.encode(&mut frame).unwrap();
        let handles = usize::from(matches!(request, Request::Attach(_)));
        let mut out = [0u8; FRAME_MAX];
        let served = self
            .s
            .serve(tag, &frame[..n], handles, &mut out, &mut |_: &[u8]| {});
        self.drain();
        let reply = out[..served.len].to_vec();
        assert!(Reply::decode(&reply).unwrap().answers(&request));
        (reply, served.attached.map(|a| (a.slot, a.tag)))
    }

    fn call(&mut self, tag: u64, request: Request<'_>) -> Vec<u8> {
        self.raw(tag, request).0
    }

    fn keys(&mut self, bytes: &[u8]) {
        self.s.key(bytes, &mut |_: &[u8]| {});
        self.drain();
    }
}

fn reply(bytes: &[u8]) -> Reply<'_> {
    Reply::decode(bytes).unwrap()
}

/// Le meneur, par la poignée de base.
fn leader(h: &mut Host) -> (usize, u64) {
    let (r, attached) = h.raw(BASE, Request::Attach(Join::Own));
    assert!(matches!(reply(&r), Reply::Group(_)), "{:?}", reply(&r));
    attached.unwrap()
}

/// Un enfant inscrit par `parent`.
fn child(h: &mut Host, parent: u64, join: Join) -> (usize, u64) {
    let (r, attached) = h.raw(parent, Request::Attach(join));
    assert!(matches!(reply(&r), Reply::Group(_)), "{:?}", reply(&r));
    attached.unwrap()
}

fn group_of(h: &mut Host, tag: u64) -> gres_pty::Group {
    match reply(&h.call(tag, Request::GetGroup)) {
        Reply::Group(g) => g,
        other => panic!("{other:?}"),
    }
}

#[test]
fn g1_a_background_job_cannot_join_the_foreground_and_steal_a_line() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let (fg_slot, fg) = child(&mut h, lead, Join::Own);
    let (_, bg) = child(&mut h, lead, Join::New);
    // Le travail d'arrière-plan apprend le premier plan…
    let Reply::Foreground(Some(target)) = reply(&h.call(bg, Request::GetForeground)) else {
        panic!("premier plan");
    };
    // … mais ne peut pas y inscrire de complice.
    let (r, attached) = h.raw(bg, Request::Attach(Join::Group(target)));
    assert_eq!(reply(&r), Reply::Refused(Refusal::NoGroup));
    assert!(attached.is_none());
    // La poignée de base ne sert plus à personne.
    let (r, attached) = h.raw(BASE, Request::Attach(Join::Own));
    assert_eq!(reply(&r), Reply::Refused(Refusal::NotAttached));
    assert!(attached.is_none());
    // Sa lecture est refusée, avant comme après la frappe.
    assert_eq!(
        reply(&h.call(fg, Request::Read(100))),
        Reply::Wait,
        "le vrai lecteur attend"
    );
    assert_eq!(
        reply(&h.call(bg, Request::Read(100))),
        Reply::Refused(Refusal::NotForeground)
    );
    h.keys(b"phrase secrete\r");
    assert_eq!(h.notes.remove(&fg_slot), Some(bits::READY));
    assert_eq!(
        reply(&h.call(bg, Request::Read(100))),
        Reply::Refused(Refusal::NotForeground)
    );
    assert_eq!(
        reply(&h.call(fg, Request::Read(100))),
        Reply::Data(b"phrase secrete\n"),
        "la ligne entière au vrai lecteur"
    );
}

#[test]
fn g1_a_child_cannot_join_a_group_it_did_not_create() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let (_, job) = child(&mut h, lead, Join::New);
    let job_group = group_of(&mut h, job);
    let (_, other) = child(&mut h, lead, Join::New);
    // Le meneur a créé le groupe du travail : il peut y ajouter un membre.
    let (_, second) = child(&mut h, lead, Join::Group(job_group));
    assert_eq!(group_of(&mut h, second), job_group);
    // Un autre travail, non.
    let (r, _) = h.raw(other, Request::Attach(Join::Group(job_group)));
    assert_eq!(reply(&r), Reply::Refused(Refusal::NoGroup));
    // Un membre l'agrandit par son propre groupe.
    let (_, grandchild) = child(&mut h, job, Join::Own);
    assert_eq!(group_of(&mut h, grandchild), job_group);
    // Le meneur ne met au premier plan qu'un groupe qui existe.
    let lead_group = group_of(&mut h, lead);
    let unknown = gres_pty::Group::new(lead_group.get() + 1000).unwrap();
    assert_eq!(
        reply(&h.call(lead, Request::SetForeground(unknown))),
        Reply::Refused(Refusal::NoGroup)
    );
    assert_eq!(
        reply(&h.call(lead, Request::SetForeground(job_group))),
        Reply::Done
    );
}

#[test]
fn m1_a_flood_of_attachments_evicts_no_one() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let (fg_slot, fg) = child(&mut h, lead, Join::Own);
    let (_, bg) = child(&mut h, lead, Join::New);
    assert_eq!(reply(&h.call(fg, Request::Read(10))), Reply::Wait);
    // Le travail hostile s'inscrit tant qu'il peut : son compte s'arrête
    // à la moitié de la table.
    let mut taken = 0;
    let quota = loop {
        let (r, attached) = h.raw(bg, Request::Attach(Join::Own));
        match reply(&r) {
            Reply::Group(_) => {
                assert!(attached.is_some());
                taken += 1;
            }
            Reply::Refused(why) => break why,
            other => panic!("{other:?}"),
        }
        assert!(taken < CLIENTS_MAX);
    };
    assert_eq!(quota, Refusal::Quota);
    assert_eq!(taken + 1, gres_pty::session::ACCOUNT_MAX, "lui compris");
    assert!(h.released.is_empty(), "personne n'est évincé");
    // Le meneur remplit le reste : table pleine, refus, toujours sans
    // éviction.
    let refusal = loop {
        let (r, _) = h.raw(lead, Request::Attach(Join::New));
        match reply(&r) {
            Reply::Group(_) => {}
            Reply::Refused(why) => break why,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(refusal, Refusal::TooManyClients);
    assert_eq!(h.s.clients(), CLIENTS_MAX);
    assert!(h.released.is_empty());
    // Le lecteur du premier plan est toujours là et reçoit sa ligne.
    h.keys(b"ok\r");
    assert_eq!(h.notes.remove(&fg_slot), Some(bits::READY));
    assert_eq!(reply(&h.call(fg, Request::Read(10))), Reply::Data(b"ok\n"));
}

#[test]
fn m2_only_the_foreground_and_the_leader_change_the_settings() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let (_, fg) = child(&mut h, lead, Join::Own);
    let (_, bg) = child(&mut h, lead, Join::New);
    let mut secret = Termios::DEFAULT;
    secret.lflag = secret.lflag.without(LocalFlags::ECHO);
    assert_eq!(
        reply(&h.call(fg, Request::SetAttr(When::Now, secret))),
        Reply::Done
    );
    h.keys(b"saisie");
    for when in [When::Now, When::Drain, When::Flush] {
        assert_eq!(
            reply(&h.call(bg, Request::SetAttr(when, Termios::DEFAULT))),
            Reply::Refused(Refusal::NotForeground)
        );
    }
    assert_eq!(h.s.discipline().termios(), secret, "écho toujours coupé");
    assert_eq!(h.s.discipline().line(), b"saisie", "saisie gardée");
    let size = gres_pty::Winsize {
        rows: 1,
        cols: 1,
        xpixel: 0,
        ypixel: 0,
    };
    assert_eq!(
        reply(&h.call(bg, Request::SetWinsize(size))),
        Reply::Refused(Refusal::NotForeground)
    );
    assert_ne!(h.s.winsize(), size);
    // Le meneur, hors du premier plan, garde la main.
    let bg_group = group_of(&mut h, bg);
    h.call(lead, Request::SetForeground(bg_group));
    assert_eq!(
        reply(&h.call(lead, Request::SetAttr(When::Now, Termios::DEFAULT))),
        Reply::Done
    );
    assert_eq!(reply(&h.call(lead, Request::SetWinsize(size))), Reply::Done);
    assert_eq!(
        reply(&h.call(fg, Request::SetAttr(When::Now, secret))),
        Reply::Refused(Refusal::NotForeground),
        "l'ancien premier plan, non"
    );
}

#[test]
fn m3_the_leader_leaving_hangs_up_the_session() {
    let mut h = Host::new();
    let (lead_slot, lead) = leader(&mut h);
    let (fg_slot, fg) = child(&mut h, lead, Join::Own);
    let (bg_slot, bg) = child(&mut h, lead, Join::New);
    h.notes.clear();
    assert_eq!(reply(&h.call(lead, Request::Detach)), Reply::Done);
    assert_eq!(h.released, [(lead_slot, lead)]);
    assert_eq!(h.s.leader(), None);
    assert!(h.s.discipline().hung_up());
    assert_eq!(h.notes.get(&fg_slot), Some(&(bits::HUP | bits::READY)));
    assert_eq!(h.notes.get(&bg_slot), Some(&(bits::HUP | bits::READY)));
    // Personne ne devient meneur, ni par la base ni par un client.
    for tag in [BASE, bg, fg] {
        let (r, attached) = h.raw(tag, Request::Attach(Join::Own));
        assert!(matches!(reply(&r), Reply::Refused(_)));
        assert!(attached.is_none());
    }
    assert_eq!(h.s.leader(), None);
    assert_eq!(reply(&h.call(fg, Request::Read(10))), Reply::Eof);
}

#[test]
fn an_aborted_attachment_frees_its_slot() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let (slot, tag) = child(&mut h, lead, Join::Own);
    h.s.abort_attach(slot);
    h.drain();
    assert_eq!(h.released, [(slot, tag)]);
    assert_eq!(
        reply(&h.call(tag, Request::GetAttr)),
        Reply::Refused(Refusal::NotAttached)
    );
    // Le meneur ne s'annule pas : la session se ferme.
    let (lead_slot, _) = (h.s.leader().unwrap(), ());
    h.s.abort_attach(lead_slot);
    h.drain();
    assert!(h.s.discipline().hung_up());
}
