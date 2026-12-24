//! Le protocole : aller-retour de chaque demande et de chaque réponse,
//! trames tronquées, trop longues, inattendues, champs hors bornes, et une
//! campagne d'octets au hasard (jamais de panique ; une trame acceptée se
//! réécrit à l'identique).

// Code d'essai : paniquer est sa façon d'échouer.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::cast_possible_truncation
)]

use gres_essai::{campaign, hostile};
use gres_pty::wire::{
    DATA_MAX, FRAME_MAX, HEADER, Join, Refusal, Reply, Request, VERSION, When, WireError,
};
use gres_pty::{Group, LocalFlags, Termios, Winsize, cc};

fn group(id: u32) -> Group {
    Group::new(id).unwrap()
}

const SIZE: Winsize = Winsize {
    rows: 50,
    cols: 132,
    xpixel: 1056,
    ypixel: 800,
};

fn requests(data: &[u8]) -> Vec<Request<'_>> {
    let mut raw = Termios::DEFAULT;
    raw.lflag = raw.lflag.without(LocalFlags::ICANON);
    raw.cc[cc::VMIN] = 0;
    vec![
        Request::Attach(Join::Group(group(7))),
        Request::Attach(Join::Group(group(u32::MAX - 1))),
        Request::Attach(Join::Own),
        Request::Attach(Join::New),
        Request::Detach,
        Request::Write(&data[..1]),
        Request::Write(data),
        Request::Read(1),
        Request::Read(DATA_MAX as u16),
        Request::GetAttr,
        Request::SetAttr(When::Now, Termios::DEFAULT),
        Request::SetAttr(When::Drain, raw),
        Request::SetAttr(When::Flush, raw),
        Request::GetWinsize,
        Request::SetWinsize(SIZE),
        Request::GetForeground,
        Request::SetForeground(group(42)),
        Request::GetGroup,
        Request::EndJob(group(9)),
    ]
}

fn replies(data: &[u8]) -> Vec<Reply<'_>> {
    vec![
        Reply::Done,
        Reply::Written(1),
        Reply::Written(DATA_MAX as u16),
        Reply::Data(&[]),
        Reply::Data(data),
        Reply::Eof,
        Reply::Wait,
        Reply::Attr(Termios::DEFAULT),
        Reply::Winsize(SIZE),
        Reply::Foreground(None),
        Reply::Foreground(Some(group(3))),
        Reply::Group(group(9)),
        Reply::Refused(Refusal::BadRequest),
        Reply::Refused(Refusal::NotAttached),
        Reply::Refused(Refusal::TooManyClients),
        Reply::Refused(Refusal::NotLeader),
        Reply::Refused(Refusal::HungUp),
        Reply::Refused(Refusal::Unsupported),
        Reply::Refused(Refusal::NotForeground),
        Reply::Refused(Refusal::NoGroup),
        Reply::Refused(Refusal::Quota),
        Reply::Refused(Refusal::GroupsExhausted),
    ]
}

fn data() -> Vec<u8> {
    (0..DATA_MAX).map(|i| i as u8).collect()
}

#[test]
fn every_request_and_reply_goes_and_comes_back() {
    let data = data();
    let mut out = [0u8; FRAME_MAX];
    for request in requests(&data) {
        let n = request.encode(&mut out).unwrap();
        assert!((HEADER..=FRAME_MAX).contains(&n));
        assert_eq!(Request::decode(&out[..n]), Ok(request));
        assert!(
            Reply::decode(&out[..n]).is_err(),
            "une demande n'est pas une réponse"
        );
    }
    for reply in replies(&data) {
        let n = reply.encode(&mut out).unwrap();
        assert_eq!(Reply::decode(&out[..n]), Ok(reply));
        assert!(
            Request::decode(&out[..n]).is_err(),
            "une réponse n'est pas une demande"
        );
    }
}

#[test]
fn encode_refuses_what_decode_would_refuse() {
    let mut out = [0u8; FRAME_MAX];
    let big = vec![0u8; DATA_MAX + 1];
    assert_eq!(Request::Write(&[]).encode(&mut out), Err(WireError::Value));
    assert_eq!(Request::Write(&big).encode(&mut out), Err(WireError::Value));
    assert_eq!(Request::Read(0).encode(&mut out), Err(WireError::Value));
    assert_eq!(
        Request::Read(DATA_MAX as u16 + 1).encode(&mut out),
        Err(WireError::Value)
    );
    assert_eq!(Reply::Data(&big).encode(&mut out), Err(WireError::Value));
    assert_eq!(Reply::Written(0).encode(&mut out), Err(WireError::Value));
}

#[test]
fn truncated_frames_are_refused() {
    let data = data();
    let mut out = [0u8; FRAME_MAX];
    for request in requests(&data) {
        let n = request.encode(&mut out).unwrap();
        for cut in 0..n {
            let refused = Request::decode(&out[..cut]);
            // Une écriture coupée reste une écriture, plus courte.
            if let Ok(Request::Write(bytes)) = refused {
                assert!(matches!(request, Request::Write(_)) && !bytes.is_empty());
                continue;
            }
            assert!(refused.is_err(), "{request:?} coupée à {cut} : {refused:?}");
            if cut < HEADER {
                assert_eq!(refused, Err(WireError::Size));
            }
        }
    }
    for reply in replies(&data) {
        let n = reply.encode(&mut out).unwrap();
        for cut in 0..n {
            // Des données coupées restent des données : seule une réponse
            // de taille fixe coupée est refusée.
            if let Ok(decoded) = Reply::decode(&out[..cut]) {
                assert!(
                    matches!(decoded, Reply::Data(_)),
                    "{reply:?} coupée à {cut}"
                );
            }
        }
    }
}

#[test]
fn too_long_frames_are_refused() {
    let mut frame = vec![0u8; FRAME_MAX + 1];
    frame[0] = 0x03;
    frame[1] = VERSION;
    assert_eq!(Request::decode(&frame), Err(WireError::Size));
    frame[0] = 0x83;
    assert_eq!(Reply::decode(&frame), Err(WireError::Size));
    assert_eq!(Request::decode(&vec![0u8; 1 << 16]), Err(WireError::Size));
}

#[test]
fn header_faults_are_refused() {
    let mut out = [0u8; FRAME_MAX];
    let n = Request::GetAttr.encode(&mut out).unwrap();
    let mut frame = out[..n].to_vec();
    frame[1] = VERSION + 1;
    assert_eq!(Request::decode(&frame), Err(WireError::Version));
    frame[1] = VERSION;
    frame[2] = 1;
    assert_eq!(Request::decode(&frame), Err(WireError::Reserved));
    frame[2] = 0;
    frame[4] = 1;
    assert_eq!(
        Request::decode(&frame),
        Err(WireError::Value),
        "argument non nul"
    );
    frame[4] = 0;
    frame.push(0);
    assert_eq!(
        Request::decode(&frame),
        Err(WireError::Body),
        "corps en trop"
    );
}

#[test]
fn unknown_codes_are_refused() {
    let known_requests = 0x01..=0x0C;
    let known_replies = [0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0xFF];
    for op in 0..=255u8 {
        let frame = [op, VERSION, 0, 0, 0, 0, 0, 0];
        if !known_requests.contains(&op) {
            assert_eq!(Request::decode(&frame), Err(WireError::Code), "{op:#x}");
        }
        if !known_replies.contains(&op) {
            assert_eq!(Reply::decode(&frame), Err(WireError::Code), "{op:#x}");
        }
    }
}

fn frame(op: u8, arg: u32, body: &[u8]) -> Vec<u8> {
    let mut f = vec![op, VERSION, 0, 0];
    f.extend(arg.to_le_bytes());
    f.extend(body);
    f
}

#[test]
fn fields_out_of_bounds_are_refused() {
    // Inscription : 0 et `u32::MAX` sont `Own` et `New`, tout argument
    // est lisible ; groupe nul au premier plan, lectures de 0 ou de plus
    // que DATA_MAX, écriture vide.
    assert_eq!(
        Request::decode(&frame(0x01, 0, &[])),
        Ok(Request::Attach(Join::Own))
    );
    assert_eq!(
        Request::decode(&frame(0x01, u32::MAX, &[])),
        Ok(Request::Attach(Join::New))
    );
    let mut out = [0u8; FRAME_MAX];
    assert_eq!(
        Request::Attach(Join::Group(Group::new(u32::MAX).unwrap())).encode(&mut out),
        Err(WireError::Value),
        "se lirait New"
    );
    assert_eq!(Request::decode(&frame(0x0A, 0, &[])), Err(WireError::Value));
    assert_eq!(
        Request::decode(&frame(0x0C, 0, &[])),
        Err(WireError::Value),
        "fin du groupe 0"
    );
    assert_eq!(Request::decode(&frame(0x04, 0, &[])), Err(WireError::Value));
    assert_eq!(
        Request::decode(&frame(0x04, DATA_MAX as u32 + 1, &[])),
        Err(WireError::Value)
    );
    assert_eq!(
        Request::decode(&frame(0x04, u32::MAX, &[])),
        Err(WireError::Value)
    );
    assert_eq!(Request::decode(&frame(0x03, 0, &[])), Err(WireError::Body));
    // Réglages : moment inconnu, drapeaux inconnus, VMIN 2, VTIME, taille.
    let mut t = [0u8; 20];
    Termios::DEFAULT.encode(&mut t);
    assert!(Request::decode(&frame(0x06, 2, &t)).is_ok());
    assert_eq!(Request::decode(&frame(0x06, 3, &t)), Err(WireError::Value));
    for (at, value) in [
        (3, 0x80),
        (7, 0x80),
        (11, 0x80),
        (12 + cc::VMIN, 2),
        (12 + cc::VTIME, 1),
    ] {
        let mut bad = t;
        bad[at] |= value;
        assert_eq!(
            Request::decode(&frame(0x06, 0, &bad)),
            Err(WireError::Value),
            "{at}"
        );
    }
    assert_eq!(
        Request::decode(&frame(0x06, 0, &t[..19])),
        Err(WireError::Body)
    );
    assert_eq!(
        Request::decode(&frame(0x08, 0, &[0; 7])),
        Err(WireError::Body)
    );
    assert_eq!(
        Request::decode(&frame(0x08, 0, &[0; 9])),
        Err(WireError::Body)
    );
    // Réponses : compte nul, refus inconnu, corps inattendus.
    assert_eq!(Reply::decode(&frame(0x82, 0, &[])), Err(WireError::Value));
    assert_eq!(
        Reply::decode(&frame(0x89, 0, &[])),
        Err(WireError::Value),
        "groupe nul"
    );
    assert_eq!(Request::decode(&frame(0x0B, 1, &[])), Err(WireError::Value));
    assert_eq!(Reply::decode(&frame(0xFF, 0, &[])), Err(WireError::Value));
    assert_eq!(Reply::decode(&frame(0xFF, 11, &[])), Err(WireError::Value));
    assert_eq!(Reply::decode(&frame(0x81, 0, &[1])), Err(WireError::Body));
    assert_eq!(Reply::decode(&frame(0x83, 1, &[])), Err(WireError::Value));
    assert_eq!(
        Reply::decode(&frame(0x85, 0, &t[..4])),
        Err(WireError::Body)
    );
}

#[test]
fn a_client_refuses_a_reply_that_does_not_answer() {
    let data = data();
    let write = Request::Write(&data[..4]);
    assert!(Reply::Written(4).answers(&write));
    assert!(!Reply::Written(5).answers(&write), "plus qu'écrit");
    assert!(!Reply::Done.answers(&write));
    let read = Request::Read(4);
    assert!(Reply::Data(&data[..4]).answers(&read));
    assert!(!Reply::Data(&data[..5]).answers(&read), "plus que demandé");
    assert!(Reply::Wait.answers(&read) && Reply::Eof.answers(&read));
    assert!(!Reply::Attr(Termios::DEFAULT).answers(&read));
    assert!(Reply::Refused(Refusal::HungUp).answers(&read));
    assert!(Reply::Winsize(SIZE).answers(&Request::GetWinsize));
    assert!(!Reply::Done.answers(&Request::GetAttr));
    assert!(Reply::Foreground(None).answers(&Request::GetForeground));
    assert!(Reply::Done.answers(&Request::Detach));
    assert!(Reply::Group(group(2)).answers(&Request::GetGroup));
    assert!(!Reply::Foreground(None).answers(&Request::GetGroup));
}

#[test]
fn random_frames_never_panic_and_accepted_ones_are_canonical() {
    let data = data();
    let valid: Vec<Vec<u8>> = requests(&data)
        .iter()
        .map(|r| {
            let mut out = [0u8; FRAME_MAX];
            let n = r.encode(&mut out).unwrap();
            out[..n].to_vec()
        })
        .chain(replies(&data).iter().map(|r| {
            let mut out = [0u8; FRAME_MAX];
            let n = r.encode(&mut out).unwrap();
            out[..n].to_vec()
        }))
        .collect();
    campaign("pty-wire", 4000, |rng| {
        let mut bytes = match rng.index(4) {
            0 => {
                let mut b = vec![0u8; rng.index(FRAME_MAX + 20)];
                rng.fill(&mut b);
                b
            }
            1 => {
                let pick = rng.index(valid.len());
                hostile::truncated(rng, &valid[pick])
            }
            _ => valid[rng.index(valid.len())].clone(),
        };
        if !bytes.is_empty() && rng.chance(2, 3) {
            let at = rng.index(bytes.len());
            bytes[at] ^= 1 << rng.index(8);
        }
        if bytes.len() >= HEADER && rng.chance(1, 4) {
            bytes[1] = VERSION;
            bytes[2] = 0;
            bytes[3] = 0;
        }
        let mut out = [0u8; FRAME_MAX];
        if let Ok(request) = Request::decode(&bytes) {
            let n = request.encode(&mut out).unwrap();
            assert_eq!(&out[..n], &bytes[..], "{request:?}");
        }
        if let Ok(reply) = Reply::decode(&bytes) {
            let n = reply.encode(&mut out).unwrap();
            assert_eq!(&out[..n], &bytes[..], "{reply:?}");
        }
    });
}
