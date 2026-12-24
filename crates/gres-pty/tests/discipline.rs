//! La discipline de ligne : mode canonique, écho, effacements, fin de
//! saisie, interruptions, traductions, mode brut, bornes, et une campagne
//! de touches et de lectures au hasard qui garde les invariants.

// Code d'essai : paniquer est sa façon d'échouer.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::cast_possible_truncation
)]

use gres_essai::campaign;
use gres_pty::discipline::{INPUT_MAX, LINE_MAX, LINES_MAX};
use gres_pty::wire::When;
use gres_pty::{Discipline, Input, InputFlags, LocalFlags, OutputFlags, Read, Termios, bits, cc};

/// Une discipline et ce qu'elle a montré.
struct Tty {
    d: Discipline,
    shown: Vec<u8>,
}

impl Tty {
    fn new() -> Self {
        Self {
            d: Discipline::new(),
            shown: Vec::new(),
        }
    }

    fn with(termios: Termios) -> Self {
        let mut tty = Self::new();
        tty.d.set_termios(termios, When::Now, &mut |_: &[u8]| {});
        tty
    }

    fn keys(&mut self, bytes: &[u8]) -> Vec<Input> {
        let shown = &mut self.shown;
        bytes
            .iter()
            .map(|&b| self.d.key(b, &mut |s: &[u8]| shown.extend_from_slice(s)))
            .collect()
    }

    fn shown(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.shown)
    }

    fn read(&mut self, n: usize) -> Result<Vec<u8>, Read> {
        let mut out = vec![0u8; n];
        match self.d.read(&mut out) {
            Read::Data(k) => {
                out.truncate(k);
                Ok(out)
            }
            other => Err(other),
        }
    }
}

fn raw() -> Termios {
    let mut t = Termios::DEFAULT;
    t.lflag = t.lflag.without(LocalFlags::ICANON.with(LocalFlags::ECHO));
    t
}

#[test]
fn canonical_line_is_echoed_and_read_whole() {
    let mut tty = Tty::new();
    assert_eq!(tty.keys(b"ab"), [Input::Edited, Input::Edited]);
    assert_eq!(tty.read(10), Err(Read::Wait));
    assert_eq!(tty.keys(b"\r"), [Input::Ready]);
    assert_eq!(tty.shown(), b"ab\r\n");
    assert_eq!(tty.read(10).unwrap(), b"ab\n");
    assert_eq!(tty.read(10), Err(Read::Wait));
    assert!(tty.d.consistent());
}

#[test]
fn a_read_returns_one_line_at_most_and_may_split_it() {
    let mut tty = Tty::new();
    tty.keys(b"a\rbc\r");
    assert_eq!(tty.read(10).unwrap(), b"a\n");
    assert_eq!(tty.read(1).unwrap(), b"b");
    assert_eq!(tty.read(10).unwrap(), b"c\n");
    assert!(tty.d.consistent());
}

#[test]
fn erase_removes_a_whole_utf8_character() {
    let mut tty = Tty::new();
    tty.keys("aé".as_bytes());
    tty.shown();
    tty.keys(&[0x7F]);
    assert_eq!(tty.d.line(), b"a");
    assert_eq!(tty.shown(), b"\x08 \x08");
    tty.keys(&[0x7F, 0x7F]);
    assert_eq!(tty.d.line(), b"");
    assert_eq!(tty.shown(), b"\x08 \x08", "rien à effacer : rien de montré");
}

#[test]
fn stray_continuation_bytes_are_erased_without_panic() {
    let mut tty = Tty::new();
    tty.keys(&[0x80, 0x80, 0x80]);
    tty.keys(&[0x7F]);
    assert_eq!(tty.d.line(), b"");
}

#[test]
fn a_control_character_is_shown_and_erased_as_two_columns() {
    let mut tty = Tty::new();
    tty.keys(&[0x01]);
    assert_eq!(tty.shown(), b"^A");
    tty.keys(&[0x7F]);
    assert_eq!(tty.shown(), b"\x08 \x08\x08 \x08");
}

#[test]
fn erasing_a_tab_goes_back_to_the_column_before_it() {
    let mut tty = Tty::new();
    tty.d.write(b"$ ", &mut |_: &[u8]| {});
    tty.keys(b"ab\t");
    tty.shown();
    tty.keys(&[0x7F]);
    // « $ ab » finit colonne 4, la tabulation menait colonne 8 : quatre
    // colonnes effacées.
    assert_eq!(tty.shown(), b"\x08 \x08".repeat(4));
    assert_eq!(tty.d.line(), b"ab");
}

#[test]
fn erasing_a_tab_counts_from_where_the_output_left_the_cursor() {
    let mut tty = Tty::new();
    // La sortie laisse le curseur colonne 8 ; la tabulation tapée mène à 16.
    tty.d.write(b"abc\t", &mut |_: &[u8]| {});
    tty.keys(b"\t");
    tty.shown();
    tty.keys(&[0x7F]);
    assert_eq!(tty.shown(), b"\x08 \x08".repeat(8));
}

#[test]
fn erasing_a_long_line_of_tabs_costs_one_pass() {
    let mut tty = Tty::new();
    let tabs = vec![b'\t'; LINE_MAX - 2];
    tty.keys(&tabs);
    tty.shown();
    tty.keys(&[0x15]);
    assert_eq!(tty.d.line(), b"");
    // Huit colonnes par tabulation, saturées à `u16::MAX` : la sortie est
    // bornée par la largeur, pas par le carré de la ligne.
    assert!(tty.shown().len() <= 3 * usize::from(u16::MAX));
    // Mot effacé : la même ligne, d'un coup.
    let tabs = &tabs[..LINE_MAX - 5];
    tty.keys(tabs);
    tty.keys(b"mot");
    tty.shown();
    tty.keys(&[0x17]);
    assert_eq!(tty.d.line(), tabs);
    assert_eq!(tty.shown(), b"\x08 \x08".repeat(3));
}

#[test]
fn switching_to_raw_with_a_full_queue_counts_what_is_lost() {
    let mut tty = Tty::new();
    // La saisie prête presque pleine : deux lignes de 4095 octets.
    let line = [b'x'; LINE_MAX - 1];
    for _ in 0..2 {
        tty.keys(&line[..LINE_MAX - 2]);
        tty.keys(b"\r");
    }
    tty.keys(&[0x04]);
    tty.keys(b"reste de la ligne");
    let before = tty.d.dropped();
    tty.shown();
    tty.d.set_termios(raw(), When::Now, &mut |b: &[u8]| {
        tty.shown.extend_from_slice(b)
    });
    let free = INPUT_MAX - 2 * (LINE_MAX - 1);
    let lost = "reste de la ligne".len().saturating_sub(free);
    // La fin de saisie en attente est perdue aussi.
    assert_eq!(tty.d.dropped() - before, (lost + 1) as u64);
    assert_eq!(tty.shown(), b"\x07", "la cloche sonne");
    assert!(tty.d.consistent());
}

#[test]
fn read_bytes_are_wiped_from_the_queue_and_debug_shows_none() {
    let mut tty = Tty::new();
    tty.keys(b"secret\r");
    let mut out = [0u8; 16];
    tty.d.read(&mut out);
    let shown = format!("{:?}", tty.d);
    assert!(!shown.contains("115"), "aucun octet de saisie : {shown}");
    assert!(!shown.contains("secret"));
}

#[test]
fn word_erase_takes_blanks_then_a_word() {
    let mut tty = Tty::new();
    tty.keys(b"foo bar  ");
    tty.keys(&[0x17]);
    assert_eq!(tty.d.line(), b"foo ");
    let mut no_iexten = Termios::DEFAULT;
    no_iexten.lflag = no_iexten.lflag.without(LocalFlags::IEXTEN);
    let mut tty = Tty::with(no_iexten);
    tty.keys(b"foo");
    tty.keys(&[0x17]);
    assert_eq!(tty.d.line(), b"foo\x17", "sans IEXTEN, ^W est un caractère");
}

#[test]
fn kill_erases_the_line_visibly_or_echoes_and_newlines() {
    let mut tty = Tty::new();
    tty.keys(b"abc");
    tty.shown();
    tty.keys(&[0x15]);
    assert_eq!(tty.d.line(), b"");
    assert_eq!(tty.shown(), b"\x08 \x08".repeat(3));
    let mut plain = Termios::DEFAULT;
    plain.lflag = plain.lflag.without(LocalFlags::ECHOE);
    let mut tty = Tty::with(plain);
    tty.keys(b"abc");
    tty.shown();
    tty.keys(&[0x15]);
    assert_eq!(tty.shown(), b"^U\r\n");
    assert_eq!(tty.d.line(), b"");
}

#[test]
fn erase_without_echoe_echoes_the_erase_character() {
    let mut plain = Termios::DEFAULT;
    plain.lflag = plain.lflag.without(LocalFlags::ECHOE);
    let mut tty = Tty::with(plain);
    tty.keys(b"ab");
    tty.shown();
    tty.keys(&[0x7F]);
    assert_eq!(tty.shown(), b"^?");
    assert_eq!(tty.d.line(), b"a");
}

#[test]
fn end_of_input_at_line_start_and_in_a_line() {
    let mut tty = Tty::new();
    assert_eq!(tty.keys(&[0x04]), [Input::Ready]);
    assert_eq!(tty.read(10), Err(Read::Eof));
    tty.keys(b"ab\x04");
    assert_eq!(
        tty.read(10).unwrap(),
        b"ab",
        "la ligne part sans fin de ligne"
    );
    assert_eq!(tty.read(10), Err(Read::Wait));
    assert_eq!(tty.shown(), b"ab", "VEOF n'a pas d'écho");
}

#[test]
fn interrupt_flushes_echoes_and_signals() {
    let mut tty = Tty::new();
    tty.keys(b"done\rab");
    tty.shown();
    assert_eq!(tty.keys(&[0x03]), [Input::Signal(bits::INT)]);
    assert_eq!(tty.shown(), b"^C");
    assert_eq!(tty.d.line(), b"");
    assert_eq!(tty.read(10), Err(Read::Wait), "saisie prête jetée aussi");
    assert_eq!(tty.keys(&[0x1C]), [Input::Signal(bits::QUIT)]);
}

#[test]
fn noflsh_keeps_input_and_isig_off_makes_ctrl_c_a_character() {
    let mut keep = Termios::DEFAULT;
    keep.lflag = keep.lflag.with(LocalFlags::NOFLSH);
    let mut tty = Tty::with(keep);
    tty.keys(b"ab\x03");
    assert_eq!(tty.d.line(), b"ab");
    let mut no_isig = Termios::DEFAULT;
    no_isig.lflag = no_isig.lflag.without(LocalFlags::ISIG);
    let mut tty = Tty::with(no_isig);
    assert_eq!(tty.keys(&[0x03]), [Input::Edited]);
    assert_eq!(tty.d.line(), b"\x03");
}

#[test]
fn a_disabled_control_character_is_ordinary() {
    let mut t = Termios::DEFAULT;
    t.cc[cc::VINTR] = 0;
    let mut tty = Tty::with(t);
    assert_eq!(tty.keys(&[0x03]), [Input::Edited]);
    // Un octet nul n'est pas pris pour un caractère désactivé.
    assert_eq!(tty.keys(&[0x00]), [Input::Edited]);
}

#[test]
fn echonl_echoes_newline_without_echo() {
    let mut t = Termios::DEFAULT;
    t.lflag = t.lflag.without(LocalFlags::ECHO).with(LocalFlags::ECHONL);
    let mut tty = Tty::with(t);
    tty.keys(b"secret\r");
    assert_eq!(tty.shown(), b"\r\n");
    assert_eq!(tty.read(10).unwrap(), b"secret\n");
}

#[test]
fn carriage_return_translations() {
    let mut t = Termios::DEFAULT;
    t.iflag = InputFlags::EMPTY;
    let mut tty = Tty::with(t);
    tty.keys(b"a\r");
    assert_eq!(tty.d.line(), b"a\r", "sans ICRNL, \\r n'est pas une fin");
    t.iflag = InputFlags::IGNCR;
    let mut tty = Tty::with(t);
    assert_eq!(tty.keys(b"\r"), [Input::Refused]);
    t.iflag = InputFlags::INLCR;
    let mut tty = Tty::with(t);
    tty.keys(b"\n");
    assert_eq!(tty.d.line(), b"\r");
}

#[test]
fn output_translation() {
    let mut tty = Tty::new();
    let mut shown = Vec::new();
    tty.d
        .write(b"a\nb\n\n", &mut |s: &[u8]| shown.extend_from_slice(s));
    assert_eq!(shown, b"a\r\nb\r\n\r\n");
    let mut t = Termios::DEFAULT;
    t.oflag = OutputFlags::ONLCR;
    let mut tty = Tty::with(t);
    let mut shown = Vec::new();
    tty.d
        .write(b"a\nb", &mut |s: &[u8]| shown.extend_from_slice(s));
    assert_eq!(shown, b"a\nb", "sans OPOST, rien n'est traduit");
}

#[test]
fn raw_mode_reads_what_is_there() {
    let mut tty = Tty::with(raw());
    assert_eq!(tty.read(10), Err(Read::Wait), "VMIN 1 : attendre");
    assert_eq!(tty.keys(b"\x1b[A"), [Input::Ready; 3]);
    assert_eq!(tty.shown(), b"");
    assert_eq!(tty.read(2).unwrap(), b"\x1b[");
    assert_eq!(tty.read(10).unwrap(), b"A");
    let mut t = raw();
    t.cc[cc::VMIN] = 0;
    tty.d.set_termios(t, When::Now, &mut |_: &[u8]| {});
    assert_eq!(tty.read(10).unwrap(), b"", "VMIN 0 : rien, tout de suite");
    // ^D et DEL ne sont rien de spécial en mode brut.
    tty.keys(&[0x04, 0x7F]);
    assert_eq!(tty.read(10).unwrap(), [0x04, 0x7F]);
    // ^C reste une interruption (ISIG).
    assert_eq!(tty.keys(&[0x03]), [Input::Signal(bits::INT)]);
}

#[test]
fn switching_modes_keeps_the_input() {
    let mut tty = Tty::new();
    tty.keys(b"done\rhalf");
    tty.d.set_termios(raw(), When::Now, &mut |_: &[u8]| {});
    assert!(tty.d.consistent());
    assert_eq!(tty.read(100).unwrap(), b"done\nhalf");
    tty.keys(b"xy");
    tty.d
        .set_termios(Termios::DEFAULT, When::Now, &mut |_: &[u8]| {});
    assert!(tty.d.consistent());
    assert_eq!(tty.read(100).unwrap(), b"xy", "devenu une ligne");
    tty.keys(b"zz");
    tty.d.set_termios(raw(), When::Flush, &mut |_: &[u8]| {});
    assert_eq!(tty.read(100), Err(Read::Wait), "TCSAFLUSH jette");
}

#[test]
fn a_full_line_refuses_more_but_accepts_its_end() {
    let mut tty = Tty::new();
    // La dernière place reste à la fin de ligne.
    let fill = vec![b'x'; LINE_MAX - 1];
    assert!(tty.keys(&fill).iter().all(|&i| i == Input::Edited));
    tty.shown();
    assert_eq!(tty.keys(b"y"), [Input::Refused]);
    assert_eq!(tty.shown(), b"\x07");
    assert_eq!(tty.keys(b"\r"), [Input::Ready]);
    let mut got = Vec::new();
    while let Ok(part) = tty.read(248) {
        got.extend(part);
        if got.last() == Some(&b'\n') {
            break;
        }
    }
    assert_eq!(got.len(), LINE_MAX);
    assert!(tty.d.consistent());
}

#[test]
fn too_many_pending_lines_keep_the_last_in_edition() {
    let mut tty = Tty::new();
    for _ in 0..LINES_MAX {
        assert_eq!(tty.keys(b"\r"), [Input::Ready]);
    }
    tty.keys(b"z");
    tty.shown();
    assert_eq!(tty.keys(b"\r"), [Input::Refused]);
    assert_eq!(tty.shown(), b"\x07");
    assert_eq!(tty.d.line(), b"z", "la ligne reste éditable");
    assert_eq!(tty.keys(&[0x04]), [Input::Refused]);
    assert_eq!(tty.read(10).unwrap(), b"\n");
    assert_eq!(tty.keys(b"\r"), [Input::Ready]);
    assert!(tty.d.consistent());
}

#[test]
fn raw_overflow_is_dropped_and_counted() {
    let mut tty = Tty::with(raw());
    let flood = vec![b'a'; INPUT_MAX + 10];
    tty.keys(&flood);
    assert_eq!(tty.d.pending(), INPUT_MAX);
    assert_eq!(tty.d.dropped(), 10);
    assert_eq!(tty.shown(), b"", "pas de cloche en mode brut");
}

#[test]
fn hang_up_ends_input() {
    let mut tty = Tty::new();
    tty.keys(b"ab\r");
    tty.d.hang_up();
    assert_eq!(tty.read(10), Err(Read::Eof));
    assert_eq!(tty.keys(b"c"), [Input::Refused]);
    assert!(tty.d.readable());
}

/// Des réglages tirés au hasard, toujours acceptés par le serveur.
fn random_termios(rng: &mut gres_essai::Rng) -> Termios {
    let mut t = Termios::DEFAULT;
    t.iflag = InputFlags::from_bits(rng.below(8) as u32).unwrap();
    t.oflag = OutputFlags::from_bits(rng.below(4) as u32).unwrap();
    t.lflag = LocalFlags::from_bits(rng.below(512) as u32).unwrap();
    for c in &mut t.cc[..cc::VMIN] {
        if rng.chance(1, 4) {
            *c = rng.byte() & 0x1F;
        }
    }
    t.cc[cc::VMIN] = rng.below(2) as u8;
    t
}

#[test]
fn random_keys_and_reads_keep_the_invariants() {
    campaign("pty-discipline", 300, |rng| {
        let mut d = Discipline::new();
        let mut shown = 0usize;
        // Saisie brute devenue une ligne : elle peut tenir des fins de ligne.
        let mut was_raw = false;
        for _ in 0..rng.index(600) {
            match rng.index(20) {
                0 => {
                    let t = random_termios(rng);
                    was_raw |= !t.lflag.contains(LocalFlags::ICANON);
                    d.set_termios(
                        t,
                        rng.pick(&[When::Now, When::Drain, When::Flush]),
                        &mut |_: &[u8]| {},
                    );
                }
                1 => {
                    let mut out = vec![0u8; rng.index(300)];
                    let was_canonical = d.termios().lflag.contains(LocalFlags::ICANON);
                    if let Read::Data(n) = d.read(&mut out) {
                        assert!(n <= out.len());
                        if was_canonical && !was_raw {
                            // Une ligne au plus : une fin de ligne au plus, et
                            // seulement à la fin.
                            let newline = out[..n].iter().position(|&b| b == b'\n');
                            assert!(newline.is_none_or(|at| at + 1 == n));
                        }
                    }
                }
                2 => d.write(&[rng.byte(), b'\n', rng.byte()], &mut |s: &[u8]| {
                    shown += s.len()
                }),
                3 if rng.chance(1, 50) => d.hang_up(),
                _ => {
                    let byte = if rng.chance(1, 2) {
                        rng.pick(&[0x03, 0x04, 0x7F, 0x15, 0x17, b'\r', b'\n', b'\t', 0xC3])
                    } else {
                        rng.byte()
                    };
                    d.key(byte, &mut |s: &[u8]| shown += s.len());
                }
            }
            assert!(d.consistent());
        }
    });
}
