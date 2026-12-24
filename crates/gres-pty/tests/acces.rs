//! Le modèle d'accès (docs/gres-pty-acces.md) : un client non fiable ne
//! lit pas la saisie d'un autre groupe (G1), n'évince personne (M1), ne
//! touche pas aux réglages du premier plan (M2), le départ du meneur
//! ferme la session (M3) et n'y laisse aucun droit, aucune place n'est
//! perdue pour de bon (N1), le groupe du meneur n'a que lui.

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
        let notes = &mut self.notes;
        self.s.take_released(|r| {
            if r.bits != 0 {
                *notes.entry(r.slot).or_default() |= r.bits;
            }
            released.push((r.slot, r.tag));
        });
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

/// Un enfant du meneur mis au premier plan, comme le shell le fait d'une
/// commande de premier plan.
fn foreground_child(h: &mut Host, lead: u64) -> (usize, u64) {
    let (slot, tag) = child(h, lead, Join::New);
    let group = group_of(h, tag);
    assert_eq!(
        reply(&h.call(lead, Request::SetForeground(group))),
        Reply::Done
    );
    (slot, tag)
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
    let (fg_slot, fg) = foreground_child(&mut h, lead);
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
    let (fg_slot, fg) = foreground_child(&mut h, lead);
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
    let (_, fg) = foreground_child(&mut h, lead);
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
    let (fg_slot, fg) = foreground_child(&mut h, lead);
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
    h.s.abort_attach(slot, tag ^ 1 << 8);
    h.drain();
    assert!(h.released.is_empty(), "une autre étiquette : rien");
    h.s.abort_attach(slot, tag);
    h.drain();
    assert_eq!(h.released, [(slot, tag)]);
    assert_eq!(
        reply(&h.call(tag, Request::GetAttr)),
        Reply::Refused(Refusal::NotAttached)
    );
    // Le meneur ne s'annule pas : la session se ferme.
    let lead_slot = h.s.leader().unwrap();
    h.s.abort_attach(lead_slot, lead);
    h.drain();
    assert!(h.s.discipline().hung_up());
}

/// Les inscriptions d'un travail, comptées sur sa tête.
fn flood(h: &mut Host, head: u64) -> usize {
    let mut taken = 0;
    while let (r, Some(_)) = h.raw(head, Request::Attach(Join::Own)) {
        assert!(matches!(reply(&r), Reply::Group(_)));
        taken += 1;
    }
    taken
}

#[test]
fn n1_orphans_go_with_the_head_of_their_account() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    // `evil` : 15 inscriptions par sa poignée, puis il sort sans Detach.
    let (_, evil) = child(&mut h, lead, Join::New);
    assert_eq!(flood(&mut h, evil), gres_pty::session::ACCOUNT_MAX - 1);
    let orphans: Vec<usize> = (0..CLIENTS_MAX)
        .filter(|&slot| h.s.group_of(slot).is_some())
        .filter(|&slot| Some(slot) != h.s.leader())
        .collect();
    h.notes.clear();
    // Le shell l'a attendu : Detach par sa copie de la poignée de `evil`.
    assert_eq!(reply(&h.call(evil, Request::Detach)), Reply::Done);
    assert_eq!(h.s.clients(), 1, "le meneur seul");
    assert_eq!(h.released.len(), gres_pty::session::ACCOUNT_MAX);
    for slot in orphans.iter().skip(1) {
        assert_eq!(
            h.notes.get(slot),
            Some(&(bits::HUP | bits::READY)),
            "un orphelin apprend la fin"
        );
    }
}

#[test]
fn n1_a_killed_make_gives_back_its_compilers() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    // `make -j8` au premier plan, huit compilateurs dans son groupe, puis
    // ^C : tous meurent sans Detach.
    let (_, make) = foreground_child(&mut h, lead);
    let compilers: Vec<u64> = (0..8).map(|_| child(&mut h, make, Join::Own).1).collect();
    h.keys(b"\x03");
    assert_eq!(h.s.clients(), 10);
    // Le shell récolte le travail : la fin du travail rend tout.
    let job = group_of(&mut h, make);
    assert_eq!(reply(&h.call(lead, Request::EndJob(job))), Reply::Done);
    assert_eq!(h.s.clients(), 1);
    for tag in compilers {
        assert_eq!(
            reply(&h.call(tag, Request::GetAttr)),
            Reply::Refused(Refusal::NotAttached)
        );
    }
    // Un travail sans tête ni membre : rien à rendre, mais pas d'erreur.
    assert_eq!(reply(&h.call(lead, Request::EndJob(job))), Reply::Done);
}

#[test]
fn n1_only_the_leader_ends_a_job_and_never_its_own_group() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let (_, job) = child(&mut h, lead, Join::New);
    let (_, other) = child(&mut h, lead, Join::New);
    let job_group = group_of(&mut h, job);
    assert_eq!(
        reply(&h.call(other, Request::EndJob(job_group))),
        Reply::Refused(Refusal::NotLeader)
    );
    let lead_group = group_of(&mut h, lead);
    assert_eq!(
        reply(&h.call(lead, Request::EndJob(lead_group))),
        Reply::Refused(Refusal::NoGroup)
    );
    assert_eq!(h.s.clients(), 3);
}

#[test]
fn n1_a_thousand_jobs_launched_and_reaped_keep_no_slot() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    // Sous Miri, 64 travaux (deux fois la table, et chaque taille de
    // descendance de 0 à 14 au moins quatre fois) : mille y prennent
    // cinq minutes.
    let jobs = if cfg!(miri) { 64 } else { 1000 };
    for round in 0..jobs {
        let (_, head) = child(&mut h, lead, Join::New);
        // Chaque travail laisse des orphelins, à tour de rôle dans son
        // groupe ou dans des groupes neufs.
        let join = if round % 2 == 0 { Join::Own } else { Join::New };
        for _ in 0..(round % 15) {
            child(&mut h, head, join);
        }
        if round % 3 == 0 {
            let job = group_of(&mut h, head);
            assert_eq!(reply(&h.call(lead, Request::EndJob(job))), Reply::Done);
        } else {
            assert_eq!(reply(&h.call(head, Request::Detach)), Reply::Done);
        }
        assert_eq!(h.s.clients(), 1, "tour {round}");
    }
}

#[test]
fn n1_a_dead_client_reported_by_the_terminal_frees_its_account() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let (head_slot, head) = child(&mut h, lead, Join::New);
    flood(&mut h, head);
    h.s.client_died(head_slot, head);
    h.drain();
    assert_eq!(h.s.clients(), 1);
    assert!(!h.s.discipline().hung_up(), "un client, pas le meneur");
    let lead_slot = h.s.leader().unwrap();
    h.s.client_died(lead_slot, lead);
    h.drain();
    assert!(h.s.discipline().hung_up());
}

#[test]
fn ma2_a_late_death_notice_spares_the_new_occupant() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let (slot, old) = child(&mut h, lead, Join::New);
    assert_eq!(reply(&h.call(old, Request::Detach)), Reply::Done);
    h.drain();
    let (again, new) = child(&mut h, lead, Join::New);
    assert_eq!(again, slot, "la place est redonnée");
    assert_ne!(new, old);
    // L'avis de mort de l'ancien occupant arrive en retard.
    h.s.client_died(slot, old);
    h.drain();
    assert_eq!(h.s.clients(), 2, "le nouvel occupant reste");
    assert!(matches!(
        reply(&h.call(new, Request::GetGroup)),
        Reply::Group(_)
    ));
    // Pas plus pour une étiquette inventée sur la place du meneur.
    let lead_slot = h.s.leader().unwrap();
    h.s.client_died(lead_slot, new);
    h.drain();
    assert!(!h.s.discipline().hung_up());
}

#[test]
fn ma1_a_refused_attach_consumes_no_group_number() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let mut last = None;
    let mut some = None;
    loop {
        let (r, attached) = h.raw(lead, Request::Attach(Join::New));
        match reply(&r) {
            Reply::Group(g) => {
                last = Some(g.get());
                some = attached.map(|(_, tag)| tag);
            }
            Reply::Refused(Refusal::TooManyClients) => break,
            other => panic!("{other:?}"),
        }
    }
    h.drain();
    // Mille refus, table pleine.
    for _ in 0..1000 {
        let (r, _) = h.raw(lead, Request::Attach(Join::New));
        assert_eq!(reply(&r), Reply::Refused(Refusal::TooManyClients));
    }
    assert_eq!(reply(&h.call(some.unwrap(), Request::Detach)), Reply::Done);
    h.drain();
    let (r, _) = h.raw(lead, Request::Attach(Join::New));
    assert_eq!(
        reply(&r),
        Reply::Group(gres_pty::Group::new(last.unwrap() + 1).unwrap()),
        "le numéro suivant le dernier donné"
    );
}

#[test]
fn m1_once_hung_up_nothing_acts_any_more() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let (_, fg) = foreground_child(&mut h, lead);
    h.s.hang_up();
    h.drain();
    assert_eq!(h.s.leader(), None, "le meneur perd la main");
    let size = gres_pty::Winsize {
        rows: 2,
        cols: 2,
        xpixel: 0,
        ypixel: 0,
    };
    let group = group_of(&mut h, fg);
    for tag in [lead, fg] {
        for request in [
            Request::SetAttr(When::Now, Termios::DEFAULT),
            Request::SetAttr(When::Flush, Termios::DEFAULT),
            Request::SetWinsize(size),
            Request::SetForeground(group),
            Request::EndJob(group),
            Request::Write(b"x"),
        ] {
            assert_eq!(
                reply(&h.call(tag, request)),
                Reply::Refused(Refusal::HungUp),
                "{request:?}"
            );
        }
        assert_eq!(reply(&h.call(tag, Request::Read(4))), Reply::Eof);
        assert!(matches!(
            reply(&h.call(tag, Request::GetAttr)),
            Reply::Attr(_)
        ));
        assert!(matches!(
            reply(&h.call(tag, Request::GetWinsize)),
            Reply::Winsize(_)
        ));
    }
    assert_ne!(h.s.winsize(), size);
    assert_eq!(reply(&h.call(fg, Request::Detach)), Reply::Done);
}

#[test]
fn m2_no_one_but_the_leader_is_in_the_leader_group() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let lead_group = group_of(&mut h, lead);
    let (_, own) = child(&mut h, lead, Join::Own);
    assert_ne!(
        group_of(&mut h, own),
        lead_group,
        "Own du meneur : un groupe neuf"
    );
    let (r, _) = h.raw(lead, Request::Attach(Join::Group(lead_group)));
    assert_eq!(reply(&r), Reply::Refused(Refusal::NoGroup));
    let (r, _) = h.raw(own, Request::Attach(Join::Group(lead_group)));
    assert_eq!(reply(&r), Reply::Refused(Refusal::NoGroup));
    // Le shell reprend le premier plan pour son invite : l'enfant ne la lit pas.
    assert_eq!(
        reply(&h.call(own, Request::Read(10))),
        Reply::Refused(Refusal::NotForeground)
    );
}

#[test]
fn m6_a_grandchild_cannot_join_a_group_its_grandparent_created() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let (_, job) = child(&mut h, lead, Join::New);
    let (_, other_job) = child(&mut h, lead, Join::New);
    let other_group = group_of(&mut h, other_job);
    let (_, grandchild) = child(&mut h, job, Join::New);
    let (r, _) = h.raw(grandchild, Request::Attach(Join::Group(other_group)));
    assert_eq!(reply(&r), Reply::Refused(Refusal::NoGroup));
    // Ni le groupe de son parent, que son parent a pourtant reçu du meneur.
    let job_group = group_of(&mut h, job);
    let (r, _) = h.raw(grandchild, Request::Attach(Join::Group(job_group)));
    assert_eq!(reply(&r), Reply::Refused(Refusal::NoGroup));
}

#[test]
fn m6_the_base_attaches_once_even_before_it_is_revoked() {
    let mut h = Host::new();
    let (first, _) = h.raw(BASE, Request::Attach(Join::Own));
    assert!(matches!(reply(&first), Reply::Group(_)));
    for join in [Join::Own, Join::New] {
        let (r, attached) = h.raw(BASE, Request::Attach(join));
        assert_eq!(reply(&r), Reply::Refused(Refusal::NotAttached));
        assert!(attached.is_none());
    }
    assert_eq!(h.s.clients(), 1);
}

#[test]
fn m6_the_foreground_cannot_go_back_to_a_dead_group() {
    let mut h = Host::new();
    let (_, lead) = leader(&mut h);
    let (_, fg) = foreground_child(&mut h, lead);
    let dead = group_of(&mut h, fg);
    assert_eq!(reply(&h.call(fg, Request::Detach)), Reply::Done);
    let lead_group = group_of(&mut h, lead);
    assert_eq!(
        reply(&h.call(lead, Request::SetForeground(lead_group))),
        Reply::Done
    );
    assert_eq!(
        reply(&h.call(lead, Request::SetForeground(dead))),
        Reply::Refused(Refusal::NoGroup)
    );
    // Et un groupe neuf ne reprend jamais son numéro.
    let (_, next) = child(&mut h, lead, Join::New);
    assert_ne!(group_of(&mut h, next), dead);
}
