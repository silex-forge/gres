//! Les clients d'un terminal : inscription, identité par étiquette,
//! meneur, premier plan, lectures qui attendent, signaux du clavier,
//! taille, fermeture (le modèle d'accès lui-même : `acces.rs`) ; et une campagne de clients hostiles
//! (trames, étiquettes et poignées au hasard) qui ne fait jamais paniquer
//! le serveur et ne le sort jamais de ses bornes.

// Code d'essai : paniquer est sa façon d'échouer.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::cast_possible_truncation
)]

use std::collections::HashMap;

use gres_essai::campaign;
use gres_pty::session::{CLIENT_TAG, CLIENTS_MAX};
use gres_pty::wire::{FRAME_MAX, Join, Refusal, Reply, Request, When};
use gres_pty::{Group, LocalFlags, Session, Termios, Winsize, bits};

/// Le terminal tel que son hôte le servirait : notifications et places
/// libérées relevées après chaque appel.
struct Host {
    s: Session,
    shown: Vec<u8>,
    notes: HashMap<usize, u64>,
    released: Vec<(usize, u64)>,
}

/// Le tag de base, celui de la poignée donnée au lancement.
const BASE: u64 = 0;

impl Host {
    fn new() -> Self {
        Self {
            s: Session::new(),
            shown: Vec::new(),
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

    /// Une demande ; rend la réponse décodée (copiée) et l'inscription.
    fn call_raw(
        &mut self,
        tag: u64,
        frame: &[u8],
        handles: usize,
    ) -> (Vec<u8>, Option<(usize, u64)>) {
        let mut out = [0u8; FRAME_MAX];
        let shown = &mut self.shown;
        let served = self
            .s
            .serve(tag, frame, handles, &mut out, &mut |b: &[u8]| {
                shown.extend_from_slice(b);
            });
        self.drain();
        assert!(served.len <= FRAME_MAX);
        let reply = out[..served.len].to_vec();
        assert!(
            Reply::decode(&reply).is_ok(),
            "réponse illisible : {reply:?}"
        );
        (reply, served.attached.map(|a| (a.slot, a.tag)))
    }

    fn call(&mut self, tag: u64, request: Request<'_>) -> Vec<u8> {
        let mut frame = [0u8; FRAME_MAX];
        let n = request.encode(&mut frame).unwrap();
        let handles = usize::from(matches!(request, Request::Attach(_)));
        let (reply, _) = self.call_raw(tag, &frame[..n], handles);
        assert!(Reply::decode(&reply).unwrap().answers(&request));
        reply
    }

    /// Une inscription par la poignée `via` (la base : le meneur).
    fn attach(&mut self, via: u64, join: Join) -> (usize, u64) {
        let mut frame = [0u8; FRAME_MAX];
        let n = Request::Attach(join).encode(&mut frame).unwrap();
        let (reply, attached) = self.call_raw(via, &frame[..n], 1);
        assert!(matches!(Reply::decode(&reply), Ok(Reply::Group(_))));
        attached.unwrap()
    }

    fn leader(&mut self) -> (usize, u64) {
        self.attach(BASE, Join::Own)
    }

    fn group(&mut self, tag: u64) -> Group {
        match reply(&self.call(tag, Request::GetGroup)) {
            Reply::Group(g) => g,
            other => panic!("{other:?}"),
        }
    }

    fn keys(&mut self, bytes: &[u8]) {
        let shown = &mut self.shown;
        self.s
            .key(bytes, &mut |b: &[u8]| shown.extend_from_slice(b));
        self.drain();
    }

    fn note(&mut self, slot: usize) -> u64 {
        self.notes.remove(&slot).unwrap_or(0)
    }
}

fn reply(bytes: &[u8]) -> Reply<'_> {
    Reply::decode(bytes).unwrap()
}

fn g(id: u32) -> Group {
    Group::new(id).unwrap()
}

#[test]
fn the_leader_gets_a_new_group_in_the_foreground() {
    let mut h = Host::new();
    let (slot, tag) = h.leader();
    assert!(tag & CLIENT_TAG != 0);
    assert_eq!(h.s.leader(), Some(slot));
    let lead_group = h.group(tag);
    assert_eq!(h.s.foreground(), Some(lead_group));
    assert_eq!(
        reply(&h.call(tag, Request::GetForeground)),
        Reply::Foreground(Some(lead_group))
    );
    let (other, other_tag) = h.attach(tag, Join::New);
    assert_ne!(other, slot);
    assert_ne!(h.group(other_tag), lead_group, "groupe neuf");
    // Le groupe du meneur n'a que lui : `Own` y vaut un groupe neuf.
    let (_, own) = h.attach(tag, Join::Own);
    assert_ne!(h.group(own), lead_group);
    assert_eq!(h.s.leader(), Some(slot), "le meneur reste");
    assert_eq!(h.s.foreground(), Some(lead_group));
}

#[test]
fn only_attach_comes_through_the_base_handle() {
    let mut h = Host::new();
    let refused = Reply::Refused(Refusal::NotAttached);
    assert_eq!(reply(&h.call(BASE, Request::Read(10))), refused);
    assert_eq!(reply(&h.call(BASE, Request::Write(b"x"))), refused);
    assert_eq!(
        reply(&h.call(CLIENT_TAG | 3, Request::GetAttr)),
        refused,
        "étiquette inventée"
    );
    assert!(h.shown.is_empty());
}

#[test]
fn handles_must_match_the_request() {
    let mut h = Host::new();
    let mut frame = [0u8; FRAME_MAX];
    let n = Request::Attach(Join::Own).encode(&mut frame).unwrap();
    for handles in [0, 2, 4] {
        let (r, attached) = h.call_raw(BASE, &frame[..n], handles);
        assert_eq!(reply(&r), Reply::Refused(Refusal::BadRequest));
        assert!(attached.is_none());
    }
    let (_, tag) = h.leader();
    let n = Request::Write(b"x").encode(&mut frame).unwrap();
    let (r, _) = h.call_raw(tag, &frame[..n], 1);
    assert_eq!(reply(&r), Reply::Refused(Refusal::BadRequest));
    let (r, _) = h.call_raw(tag, &[0xEE; 3], 0);
    assert_eq!(reply(&r), Reply::Refused(Refusal::BadRequest));
}

#[test]
fn writes_are_translated_to_the_screen() {
    let mut h = Host::new();
    let (_, tag) = h.leader();
    assert_eq!(
        reply(&h.call(tag, Request::Write(b"a\nb"))),
        Reply::Written(3)
    );
    assert_eq!(h.shown, b"a\r\nb");
}

#[test]
fn a_read_waits_then_is_woken_by_a_line() {
    let mut h = Host::new();
    let (slot, tag) = h.leader();
    assert_eq!(reply(&h.call(tag, Request::Read(100))), Reply::Wait);
    h.keys(b"hi");
    assert_eq!(h.note(slot), 0, "ligne pas finie");
    h.keys(b"\r");
    assert_eq!(h.note(slot), bits::READY);
    assert_eq!(
        reply(&h.call(tag, Request::Read(100))),
        Reply::Data(b"hi\n")
    );
    assert_eq!(h.shown, b"hi\r\n");
}

#[test]
fn the_foreground_moves_and_reads_follow_it() {
    let mut h = Host::new();
    let (lead, lead_tag) = h.leader();
    let (bg, bg_tag) = h.attach(lead_tag, Join::New);
    let bg_group = h.group(bg_tag);
    assert_eq!(
        reply(&h.call(bg_tag, Request::Read(10))),
        Reply::Refused(Refusal::NotForeground)
    );
    assert_eq!(reply(&h.call(lead_tag, Request::Read(10))), Reply::Wait);
    h.keys(b"x\r");
    assert_eq!(h.note(lead), bits::READY);
    assert_eq!(h.note(bg), 0, "hors du premier plan : rien");
    // Seul le meneur change le premier plan.
    assert_eq!(
        reply(&h.call(bg_tag, Request::SetForeground(bg_group))),
        Reply::Refused(Refusal::NotLeader)
    );
    assert_eq!(
        reply(&h.call(lead_tag, Request::Read(10))),
        Reply::Data(b"x\n")
    );
    assert_eq!(reply(&h.call(lead_tag, Request::Read(10))), Reply::Wait);
    assert_eq!(
        reply(&h.call(lead_tag, Request::SetForeground(bg_group))),
        Reply::Done
    );
    assert_eq!(
        h.note(lead),
        bits::READY,
        "la lecture en attente redemande, et reçoit son refus"
    );
    assert_eq!(
        reply(&h.call(lead_tag, Request::Read(10))),
        Reply::Refused(Refusal::NotForeground)
    );
    h.keys(b"y\r");
    assert_eq!(
        reply(&h.call(bg_tag, Request::Read(10))),
        Reply::Data(b"y\n")
    );
}

#[test]
fn keyboard_signals_go_to_the_foreground_group_only() {
    let mut h = Host::new();
    let (lead, lead_tag) = h.leader();
    let (child, child_tag) = h.attach(lead_tag, Join::New);
    let job = h.group(child_tag);
    let (sibling, _) = h.attach(lead_tag, Join::Group(job));
    h.call(lead_tag, Request::SetForeground(job));
    h.notes.clear();
    h.keys(&[0x03]);
    assert_eq!(h.note(child), bits::INT);
    assert_eq!(h.note(sibling), bits::INT);
    assert_eq!(h.note(lead), 0);
    assert!(h.shown.ends_with(b"^C"));
    h.keys(&[0x1C]);
    assert_eq!(h.note(child), bits::QUIT);
}

#[test]
fn resize_signals_winch_once() {
    let mut h = Host::new();
    let (slot, tag) = h.leader();
    let size = Winsize {
        rows: 40,
        cols: 100,
        xpixel: 0,
        ypixel: 0,
    };
    h.s.resize(size);
    h.drain();
    assert_eq!(h.note(slot), bits::WINCH);
    h.s.resize(size);
    h.drain();
    assert_eq!(h.note(slot), 0, "même taille : rien");
    assert_eq!(
        reply(&h.call(tag, Request::GetWinsize)),
        Reply::Winsize(size)
    );
    let other = Winsize { rows: 10, ..size };
    assert_eq!(reply(&h.call(tag, Request::SetWinsize(other))), Reply::Done);
    assert_eq!(h.note(slot), bits::WINCH);
}

#[test]
fn settings_are_shared_by_all_clients() {
    let mut h = Host::new();
    let (_, a) = h.leader();
    let (_, b) = h.attach(a, Join::Own);
    let b_group = h.group(b);
    assert_eq!(
        reply(&h.call(a, Request::SetForeground(b_group))),
        Reply::Done
    );
    let mut raw = Termios::DEFAULT;
    raw.lflag = raw.lflag.without(LocalFlags::ICANON.with(LocalFlags::ECHO));
    assert_eq!(
        reply(&h.call(a, Request::SetAttr(When::Now, raw))),
        Reply::Done
    );
    assert_eq!(reply(&h.call(b, Request::GetAttr)), Reply::Attr(raw));
    h.keys(b"q");
    assert_eq!(reply(&h.call(b, Request::Read(10))), Reply::Data(b"q"));
}

#[test]
fn switching_to_raw_wakes_a_reader_of_a_partial_line() {
    let mut h = Host::new();
    let (slot, tag) = h.leader();
    h.keys(b"half");
    assert_eq!(reply(&h.call(tag, Request::Read(10))), Reply::Wait);
    let mut raw = Termios::DEFAULT;
    raw.lflag = raw.lflag.without(LocalFlags::ICANON);
    h.call(tag, Request::SetAttr(When::Now, raw));
    assert_eq!(h.note(slot), bits::READY);
}

#[test]
fn hang_up_tells_everyone_and_ends_reads() {
    let mut h = Host::new();
    let (a, a_tag) = h.leader();
    let (b, _) = h.attach(a_tag, Join::New);
    h.s.hang_up();
    h.drain();
    assert_eq!(h.note(a), bits::HUP | bits::READY);
    assert_eq!(h.note(b), bits::HUP | bits::READY);
    assert_eq!(reply(&h.call(a_tag, Request::Read(10))), Reply::Eof);
    assert_eq!(
        reply(&h.call(a_tag, Request::Write(b"x"))),
        Reply::Refused(Refusal::HungUp)
    );
    let mut frame = [0u8; FRAME_MAX];
    let n = Request::Attach(Join::Own).encode(&mut frame).unwrap();
    let (r, attached) = h.call_raw(a_tag, &frame[..n], 1);
    assert_eq!(reply(&r), Reply::Refused(Refusal::HungUp));
    assert!(attached.is_none());
}

#[test]
fn detach_releases_the_slot_and_its_tag() {
    let mut h = Host::new();
    let (_, lead_tag) = h.leader();
    let (child, child_tag) = h.attach(lead_tag, Join::Own);
    assert_eq!(reply(&h.call(child_tag, Request::Detach)), Reply::Done);
    assert_eq!(h.released, [(child, child_tag)]);
    assert!(
        !h.s.discipline().hung_up(),
        "un enfant part, la session reste"
    );
    assert_eq!(
        reply(&h.call(child_tag, Request::GetAttr)),
        Reply::Refused(Refusal::NotAttached)
    );
    // La place revient avec une autre étiquette.
    let (again, tag) = h.attach(lead_tag, Join::Own);
    assert_eq!(again, child);
    assert_ne!(tag, child_tag);
    // L'ancienne étiquette ne nomme pas le nouveau client de la place.
    assert_eq!(
        reply(&h.call(child_tag, Request::GetAttr)),
        Reply::Refused(Refusal::NotAttached)
    );
    let forged = CLIENT_TAG | again as u64;
    assert_ne!(forged, tag);
    assert_eq!(
        reply(&h.call(forged, Request::Write(b"x"))),
        Reply::Refused(Refusal::NotAttached),
        "la place seule ne suffit pas"
    );
}

#[test]
fn hostile_clients_never_break_the_server() {
    campaign("pty-session", 200, |rng| {
        let mut h = Host::new();
        let mut tags = vec![BASE];
        for _ in 0..rng.index(300) {
            let tag = if rng.chance(1, 8) {
                rng.next_u64()
            } else {
                tags[rng.index(tags.len())]
            };
            match rng.index(10) {
                0 => {
                    let mut frame = vec![0u8; rng.index(FRAME_MAX + 8)];
                    rng.fill(&mut frame);
                    if frame.len() > 4 && rng.chance(1, 2) {
                        frame[1] = 1;
                        frame[2] = 0;
                        frame[3] = 0;
                        frame[0] = (rng.index(11) as u8) | if rng.chance(1, 8) { 0x80 } else { 0 };
                    }
                    let (_, attached) = h.call_raw(tag, &frame, rng.index(5));
                    if let Some((_, t)) = attached {
                        tags.push(t);
                    }
                }
                1 => {
                    let mut frame = [0u8; FRAME_MAX];
                    let join = match rng.index(3) {
                        0 => Join::Own,
                        1 => Join::New,
                        _ => Join::Group(g(1 + rng.below(6) as u32)),
                    };
                    let n = Request::Attach(join).encode(&mut frame).unwrap();
                    let (_, attached) = h.call_raw(tag, &frame[..n], 1);
                    if let Some((_, t)) = attached {
                        tags.push(t);
                    }
                }
                2 => {
                    let mut frame = [0u8; FRAME_MAX];
                    let request = match rng.index(6) {
                        0 => Request::Read(1 + rng.below(248) as u16),
                        1 => Request::Write(b"out\n"),
                        2 => Request::SetForeground(g(1 + rng.below(6) as u32)),
                        3 => Request::Detach,
                        4 => {
                            let mut t = Termios::DEFAULT;
                            if rng.chance(1, 2) {
                                t.lflag = t.lflag.without(LocalFlags::ICANON);
                            }
                            Request::SetAttr(When::Now, t)
                        }
                        _ => Request::GetForeground,
                    };
                    let n = request.encode(&mut frame).unwrap();
                    let (r, _) = h.call_raw(tag, &frame[..n], 0);
                    assert!(Reply::decode(&r).unwrap().answers(&request));
                }
                3 => h.s.resize(Winsize {
                    rows: rng.below(300) as u16,
                    cols: rng.below(300) as u16,
                    xpixel: 0,
                    ypixel: 0,
                }),
                4 if rng.chance(1, 40) => h.s.hang_up(),
                _ => {
                    let mut keys = vec![0u8; rng.index(40)];
                    rng.fill(&mut keys);
                    if rng.chance(1, 2) {
                        keys.push(b'\r');
                    }
                    h.keys(&keys);
                }
            }
            h.drain();
            assert!(h.s.clients() <= CLIENTS_MAX);
            assert!(h.s.discipline().consistent());
            if let Some(leader) = h.s.leader() {
                assert!(h.s.group_of(leader).is_some(), "le meneur est inscrit");
            }
            assert!(h.notes.values().all(|&b| b & !bits::ALL == 0));
            assert!(
                h.released
                    .iter()
                    .all(|&(slot, t)| slot < CLIENTS_MAX && t & CLIENT_TAG != 0)
            );
        }
    });
}
