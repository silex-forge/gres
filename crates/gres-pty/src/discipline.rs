//! La discipline de ligne : ce que le terminal fait des octets du clavier
//! avant qu'un processus les lise, et des octets d'un processus avant
//! qu'ils arrivent à l'écran.
//!
//! Bornes, toutes fixes :
//! - ligne en cours d'édition : [`LINE_MAX`] octets, fin de ligne comprise
//!   (au-delà, la touche est refusée et la cloche sonne, sauf les
//!   caractères d'édition, de fin et d'interruption) ;
//! - saisie prête à lire : [`INPUT_MAX`] octets et [`LINES_MAX`] lignes
//!   (ou fins de saisie) en attente ; une ligne qui n'y entre pas reste en
//!   édition, la cloche sonne ; en mode brut, l'octet de trop est perdu,
//!   sans cloche, et compté ([`Discipline::dropped`]) ;
//! - aucun travail sans borne : une touche coûte au plus deux parcours de
//!   la ligne en cours (effacer un mot ou la ligne entière compris).
//!
//! Ce qui a été tapé ne reste pas en mémoire plus que nécessaire : un
//! octet lu, effacé, jeté ou passé d'un tampon à l'autre est mis à zéro
//! là où il était, et `Debug` ne montre aucun tampon.
//!
//! Le texte est pris comme de l'UTF-8 (`IUTF8` toujours) : effacer retire
//! un caractère entier. Un caractère large (deux colonnes) est compté pour
//! une : son effacement visible laisse une colonne, limite connue.

use crate::{InputFlags, LocalFlags, OutputFlags, Termios, bits, cc, wipe, wire::When};

/// Octets de la ligne en édition, fin de ligne comprise.
pub const LINE_MAX: usize = 4096;
/// Octets de saisie prêts à lire, au plus (puissance de deux).
pub const INPUT_MAX: usize = 8192;
/// Lignes (ou fins de saisie) prêtes à lire, au plus (puissance de deux).
pub const LINES_MAX: usize = 64;

const _: () = assert!(INPUT_MAX.is_power_of_two() && LINES_MAX.is_power_of_two());
const _: () = assert!(LINE_MAX <= INPUT_MAX && INPUT_MAX <= u16::MAX as usize);

const BELL: &[u8] = b"\x07";
const RUBOUT: &[u8] = b"\x08 \x08";

/// Où va ce que le terminal montre : l'émulateur, ou l'essai.
pub trait Screen {
    /// Montrer `bytes`.
    fn show(&mut self, bytes: &[u8]);
}

impl<F: FnMut(&[u8])> Screen for F {
    fn show(&mut self, bytes: &[u8]) {
        self(bytes);
    }
}

/// Ce qu'une touche a produit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// Rien à lire de neuf (caractère ajouté à la ligne, effacement).
    Edited,
    /// Il y a de quoi lire : ligne finie, fin de saisie, octet brut.
    Ready,
    /// Un caractère d'interruption : les bits de [`bits`] à lever au groupe
    /// de premier plan.
    Signal(u64),
    /// Refusée (tampon plein) ; ignorée (`IGNCR`).
    Refused,
}

/// Ce qu'une lecture rend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    /// `n` octets copiés (zéro : rien de prêt, `VMIN` 0).
    Data(usize),
    /// Fin de saisie.
    Eof,
    /// Rien de prêt : attendre.
    Wait,
}

/// File circulaire de taille fixe (puissance de deux) ; une place vidée
/// reprend la valeur `zero`.
#[derive(Clone)]
struct Ring<T: Copy, const N: usize> {
    items: [T; N],
    head: usize,
    len: usize,
    zero: T,
}

impl<T: Copy, const N: usize> Ring<T, N> {
    const fn new(zero: T) -> Self {
        Self {
            items: [zero; N],
            head: 0,
            len: 0,
            zero,
        }
    }

    const fn mask(at: usize) -> usize {
        at & N.wrapping_sub(1)
    }

    const fn free(&self) -> usize {
        N.saturating_sub(self.len)
    }

    fn push(&mut self, item: T) -> bool {
        if self.len >= N {
            return false;
        }
        if let Some(slot) = self
            .items
            .get_mut(Self::mask(self.head.wrapping_add(self.len)))
        {
            *slot = item;
        }
        self.len = self.len.saturating_add(1);
        true
    }

    fn front_mut(&mut self) -> Option<&mut T> {
        if self.len == 0 {
            return None;
        }
        self.items.get_mut(Self::mask(self.head))
    }

    fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        let zero = self.zero;
        let item = self
            .items
            .get_mut(Self::mask(self.head))
            .map(|slot| core::mem::replace(slot, zero));
        self.head = Self::mask(self.head.wrapping_add(1));
        self.len = self.len.saturating_sub(1);
        item
    }

    fn clear(&mut self) {
        while self.pop().is_some() {}
        self.head = 0;
    }
}

impl<const N: usize> Ring<u8, N> {
    /// Tout le tampon à zéro (fin de vie).
    fn wipe(&mut self) {
        wipe(&mut self.items);
        self.head = 0;
        self.len = 0;
    }
}

/// La discipline de ligne d'un terminal. Ni `Clone`, ni `Debug` des
/// tampons ; ils sont effacés à la fin de vie.
pub struct Discipline {
    termios: Termios,
    line: [u8; LINE_MAX],
    line_len: usize,
    /// Colonne de l'écran où la ligne en édition commence.
    line_column: u16,
    /// Colonne du curseur, suivie d'après tout ce qui passe vers l'écran.
    column: u16,
    ready: Ring<u8, INPUT_MAX>,
    /// En mode canonique, longueur de chaque ligne prête (0 : fin de
    /// saisie) ; vide en mode brut.
    lines: Ring<u16, LINES_MAX>,
    dropped: u64,
    hung: bool,
}

impl Default for Discipline {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for Discipline {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Discipline")
            .field("termios", &self.termios)
            .field("line_len", &self.line_len)
            .field("pending", &self.ready.len)
            .field("lines", &self.lines.len)
            .field("dropped", &self.dropped)
            .field("hung", &self.hung)
            .finish_non_exhaustive()
    }
}

impl Drop for Discipline {
    fn drop(&mut self) {
        wipe(&mut self.line);
        self.ready.wipe();
    }
}

/// Un caractère de contrôle, écrit `^X` avec `ECHOCTL`.
const fn is_control(byte: u8) -> bool {
    (byte < 0x20 && byte != b'\t' && byte != b'\n') || byte == 0x7F
}

/// Octet de suite d'un caractère UTF-8.
const fn is_continuation(byte: u8) -> bool {
    byte & 0xC0 == 0x80
}

const fn is_blank(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

impl Discipline {
    /// Un terminal neuf, réglé par [`Termios::DEFAULT`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            termios: Termios::DEFAULT,
            line: [0; LINE_MAX],
            line_len: 0,
            line_column: 0,
            column: 0,
            ready: Ring::new(0),
            lines: Ring::new(0),
            dropped: 0,
            hung: false,
        }
    }

    /// Les réglages.
    #[must_use]
    pub const fn termios(&self) -> Termios {
        self.termios
    }

    /// Saisie perdue : octets refusés en mode brut (tampon plein), fin de
    /// ligne qui n'entre pas dans la saisie prête et fins de saisie en
    /// attente au passage en mode brut.
    #[must_use]
    pub const fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Octets prêts à lire.
    #[must_use]
    pub const fn pending(&self) -> usize {
        self.ready.len
    }

    /// La ligne en cours d'édition.
    #[must_use]
    pub fn line(&self) -> &[u8] {
        self.line.get(..self.line_len).unwrap_or(&[])
    }

    /// Une lecture trouverait quelque chose (données ou fin de saisie).
    #[must_use]
    pub const fn readable(&self) -> bool {
        if self.hung {
            return true;
        }
        if self.canonical() {
            self.lines.len > 0
        } else {
            self.ready.len > 0
        }
    }

    const fn canonical(&self) -> bool {
        self.termios.lflag.contains(LocalFlags::ICANON)
    }

    const fn local(&self, flag: LocalFlags) -> bool {
        self.termios.lflag.contains(flag)
    }

    /// Change les réglages (`tcsetattr`). La ligne en édition devient
    /// lisible au passage en mode brut (ce qui n'entre pas dans la saisie
    /// prête, et les fins de saisie en attente, sont perdus, comptés dans
    /// [`Discipline::dropped`], et la cloche sonne) ; la saisie prête
    /// devient une ligne au passage en mode canonique ; [`When::Flush`]
    /// jette la saisie.
    pub fn set_termios(&mut self, termios: Termios, when: When, screen: &mut impl Screen) {
        let was = self.canonical();
        self.termios = termios;
        if when == When::Flush {
            self.flush_input();
            return;
        }
        match (was, self.canonical()) {
            (true, false) => {
                let n = self.line_len.min(self.ready.free());
                for &byte in self.line.get(..n).unwrap_or(&[]) {
                    self.ready.push(byte);
                }
                let mut lost = self.line_len.saturating_sub(n);
                while let Some(len) = self.lines.pop() {
                    lost = lost.saturating_add(usize::from(len == 0));
                }
                self.clear_line();
                if lost > 0 {
                    self.dropped = self
                        .dropped
                        .saturating_add(u64::try_from(lost).unwrap_or(u64::MAX));
                    self.emit(BELL, screen);
                }
            }
            (false, true) => {
                self.lines.clear();
                if self.ready.len > 0 {
                    // `ready.len` ≤ INPUT_MAX ≤ u16::MAX (assertion plus haut).
                    self.lines
                        .push(u16::try_from(self.ready.len).unwrap_or(u16::MAX));
                }
            }
            _ => {}
        }
    }

    /// Jette la saisie : ligne en édition et saisie prête.
    pub fn flush_input(&mut self) {
        self.clear_line();
        self.ready.clear();
        self.lines.clear();
    }

    /// Le terminal est fermé : toute lecture rend la fin de saisie.
    pub fn hang_up(&mut self) {
        self.flush_input();
        self.hung = true;
    }

    /// Fermé.
    #[must_use]
    pub const fn hung_up(&self) -> bool {
        self.hung
    }

    /// Une touche : un octet venu du clavier.
    pub fn key(&mut self, byte: u8, screen: &mut impl Screen) -> Input {
        if self.hung {
            return Input::Refused;
        }
        let iflag = self.termios.iflag;
        let byte = match byte {
            b'\r' if iflag.contains(InputFlags::IGNCR) => return Input::Refused,
            b'\r' if iflag.contains(InputFlags::ICRNL) => b'\n',
            b'\n' if iflag.contains(InputFlags::INLCR) => b'\r',
            other => other,
        };
        if self.local(LocalFlags::ISIG) {
            let signal = if Some(byte) == self.termios.control(cc::VINTR) {
                bits::INT
            } else if Some(byte) == self.termios.control(cc::VQUIT) {
                bits::QUIT
            } else {
                0
            };
            if signal != 0 {
                if !self.local(LocalFlags::NOFLSH) {
                    self.flush_input();
                }
                if self.local(LocalFlags::ECHO) {
                    self.echo(byte, screen);
                }
                return Input::Signal(signal);
            }
        }
        if self.canonical() {
            self.canonical_key(byte, screen)
        } else {
            if !self.ready.push(byte) {
                self.dropped = self.dropped.saturating_add(1);
                return Input::Refused;
            }
            if self.local(LocalFlags::ECHO) {
                self.echo(byte, screen);
            }
            Input::Ready
        }
    }

    fn canonical_key(&mut self, byte: u8, screen: &mut impl Screen) -> Input {
        let termios = self.termios;
        let control = |index| termios.control(index) == Some(byte);
        if control(cc::VERASE) {
            if self.local(LocalFlags::ECHO) && !self.local(LocalFlags::ECHOE) {
                self.echo(byte, screen);
            }
            self.erase(screen);
            return Input::Edited;
        }
        if control(cc::VWERASE) && self.local(LocalFlags::IEXTEN) {
            let line = self.line();
            let word = line
                .len()
                .saturating_sub(line.iter().rev().take_while(|&&b| is_blank(b)).count());
            let start = line
                .get(..word)
                .unwrap_or(&[])
                .iter()
                .rposition(|&b| is_blank(b))
                .map_or(0, |at| at.saturating_add(1));
            self.erase_to(start, screen);
            return Input::Edited;
        }
        if control(cc::VKILL) {
            if self.local(LocalFlags::ECHO) && self.local(LocalFlags::ECHOE) {
                self.erase_to(0, screen);
            } else {
                self.clear_line();
                if self.local(LocalFlags::ECHO) {
                    self.echo(byte, screen);
                    if self.local(LocalFlags::ECHOK) {
                        self.emit(b"\n", screen);
                    }
                }
            }
            return Input::Edited;
        }
        if control(cc::VEOF) {
            // Fin de saisie : la ligne en cours part sans fin de ligne ;
            // ligne vide, une fin de saisie (lecture de zéro octet).
            return if self.commit() {
                Input::Ready
            } else {
                self.emit(BELL, screen);
                Input::Refused
            };
        }
        if byte == b'\n' {
            if !self.append(b'\n') || !self.commit() {
                self.unappend_newline();
                self.emit(BELL, screen);
                return Input::Refused;
            }
            if self.local(LocalFlags::ECHO) || self.local(LocalFlags::ECHONL) {
                self.emit(b"\n", screen);
            }
            return Input::Ready;
        }
        // Un octet de plus ; la dernière place reste à la fin de ligne.
        if self.line_len.saturating_add(1) >= LINE_MAX {
            self.emit(BELL, screen);
            return Input::Refused;
        }
        if self.line_len == 0 {
            self.line_column = self.column;
        }
        self.append(byte);
        if self.local(LocalFlags::ECHO) {
            self.echo(byte, screen);
        }
        Input::Edited
    }

    fn append(&mut self, byte: u8) -> bool {
        match self.line.get_mut(self.line_len) {
            Some(slot) => {
                *slot = byte;
                self.line_len = self.line_len.saturating_add(1);
                true
            }
            None => false,
        }
    }

    fn unappend_newline(&mut self) {
        if self.line().last() == Some(&b'\n') {
            self.line_len = self.line_len.saturating_sub(1);
        }
    }

    /// La ligne en édition passe dans la saisie prête, s'il y a la place.
    fn commit(&mut self) -> bool {
        if self.ready.free() < self.line_len || self.lines.free() == 0 {
            return false;
        }
        for &byte in self.line.get(..self.line_len).unwrap_or(&[]) {
            self.ready.push(byte);
        }
        // `line_len` ≤ LINE_MAX ≤ u16::MAX (assertion plus haut).
        self.lines
            .push(u16::try_from(self.line_len).unwrap_or(u16::MAX));
        self.clear_line();
        true
    }

    /// La ligne en édition vidée, ses octets effacés.
    fn clear_line(&mut self) {
        if let Some(used) = self.line.get_mut(..self.line_len) {
            wipe(used);
        }
        self.line_len = 0;
    }

    /// Efface le dernier caractère de la ligne (UTF-8 entier), et le montre.
    fn erase(&mut self, screen: &mut impl Screen) {
        let line = self.line();
        let start = line.iter().rposition(|&b| !is_continuation(b)).unwrap_or(0);
        self.erase_to(start, screen);
    }

    /// Ne garde que les `keep` premiers octets de la ligne, efface les
    /// autres, et le montre (`ECHO` et `ECHOE`) : autant de « recul,
    /// espace, recul » que de colonnes effacées, calculées en un seul
    /// parcours de la ligne, quelle que soit la quantité effacée.
    fn erase_to(&mut self, keep: usize, screen: &mut impl Screen) {
        if keep >= self.line_len {
            return;
        }
        let (from, to) = self.columns(keep);
        if let Some(gone) = self.line.get_mut(keep..self.line_len) {
            wipe(gone);
        }
        self.line_len = keep;
        if self.local(LocalFlags::ECHO) && self.local(LocalFlags::ECHOE) {
            for _ in from..to {
                self.emit(RUBOUT, screen);
            }
        }
    }

    /// Colonnes de l'écran après les `keep` premiers octets de la ligne en
    /// édition, et à sa fin.
    fn columns(&self, keep: usize) -> (u16, u16) {
        let ctl = self.local(LocalFlags::ECHOCTL);
        let mut at_keep = self.line_column;
        let mut column = self.line_column;
        for (i, &byte) in self.line().iter().enumerate() {
            if i == keep {
                at_keep = column;
            }
            column = if byte == b'\t' {
                (column | 7).saturating_add(1)
            } else if is_control(byte) {
                if ctl {
                    column.saturating_add(2)
                } else {
                    column
                }
            } else if is_continuation(byte) {
                column
            } else {
                column.saturating_add(1)
            };
        }
        (at_keep, column)
    }

    /// Écho d'un octet de saisie : `^X` pour un caractère de contrôle avec
    /// `ECHOCTL`.
    fn echo(&mut self, byte: u8, screen: &mut impl Screen) {
        if is_control(byte) && self.local(LocalFlags::ECHOCTL) {
            self.emit(&[b'^', byte ^ 0x40], screen);
        } else {
            self.emit(&[byte], screen);
        }
    }

    /// Ce qu'un processus écrit : traduit (`OPOST`, `ONLCR`) et montré.
    pub fn write(&mut self, bytes: &[u8], screen: &mut impl Screen) {
        self.emit(bytes, screen);
    }

    /// Vers l'écran, traduit et suivi en colonne.
    fn emit(&mut self, bytes: &[u8], screen: &mut impl Screen) {
        let oflag = self.termios.oflag;
        let onlcr = oflag.contains(OutputFlags::OPOST) && oflag.contains(OutputFlags::ONLCR);
        let mut rest = bytes;
        while !rest.is_empty() {
            // Jusqu'à la prochaine fin de ligne à traduire.
            let cut = if onlcr {
                rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len())
            } else {
                rest.len()
            };
            let (plain, tail) = rest.split_at(cut);
            if !plain.is_empty() {
                screen.show(plain);
            }
            for &byte in plain {
                self.track(byte);
            }
            match tail.split_first() {
                Some((_, after)) => {
                    screen.show(b"\r\n");
                    self.column = 0;
                    rest = after;
                }
                None => rest = &[],
            }
        }
    }

    fn track(&mut self, byte: u8) {
        self.column = match byte {
            b'\r' => 0,
            b'\t' => (self.column | 7).saturating_add(1),
            0x08 => self.column.saturating_sub(1),
            b if b < 0x20 || b == 0x7F || is_continuation(b) => self.column,
            _ => self.column.saturating_add(1),
        };
    }

    /// Lit au plus `out.len()` octets : une ligne au plus en mode
    /// canonique ; ce qui est prêt en mode brut.
    pub fn read(&mut self, out: &mut [u8]) -> Read {
        if self.hung {
            return Read::Eof;
        }
        let available = if self.canonical() {
            match self.lines.front_mut() {
                None => return Read::Wait,
                Some(0) => {
                    self.lines.pop();
                    return Read::Eof;
                }
                Some(&mut n) => usize::from(n),
            }
        } else if self.ready.len == 0 {
            return if self.termios.cc.get(cc::VMIN) == Some(&0) {
                Read::Data(0)
            } else {
                Read::Wait
            };
        } else {
            self.ready.len
        };
        let n = available.min(out.len());
        for slot in out.iter_mut().take(n) {
            *slot = self.ready.pop().unwrap_or(0);
        }
        if self.canonical()
            && let Some(left) = self.lines.front_mut()
        {
            // `n` ≤ `*left` : la ligne de tête.
            *left = left.saturating_sub(u16::try_from(n).unwrap_or(u16::MAX));
            if *left == 0 {
                self.lines.pop();
            }
        }
        Read::Data(n)
    }

    /// Les invariants (pour les essais) : la saisie prête est couverte
    /// exactement par les lignes en mode canonique, aucune ligne en mode
    /// brut, tout dans les bornes.
    #[must_use]
    pub fn consistent(&self) -> bool {
        let mut covered: usize = 0;
        let mut ring = self.lines.clone();
        while let Some(n) = ring.pop() {
            covered = covered.saturating_add(usize::from(n));
        }
        let lines_ok = if self.canonical() {
            covered == self.ready.len
        } else {
            self.lines.len == 0
        };
        lines_ok
            && self.line_len < LINE_MAX
            && self.ready.len <= INPUT_MAX
            && self.lines.len <= LINES_MAX
    }
}

#[cfg(test)]
mod tests {
    // Code d'essai : paniquer est sa façon d'échouer.
    #![allow(clippy::indexing_slicing, clippy::panic)]

    use super::*;

    fn keys(d: &mut Discipline, bytes: &[u8]) {
        for &b in bytes {
            d.key(b, &mut |_: &[u8]| {});
        }
    }

    #[test]
    fn typed_bytes_are_wiped_where_they_were() {
        let mut d = Discipline::new();
        keys(&mut d, b"secret");
        keys(&mut d, &[0x7F, 0x7F]);
        assert!(d.line[4..6].iter().all(|&b| b == 0), "effacés");
        keys(&mut d, b"\r");
        assert!(d.line.iter().all(|&b| b == 0), "ligne passée");
        let mut out = [0u8; 16];
        assert_eq!(d.read(&mut out), Read::Data(5));
        assert!(d.ready.items.iter().all(|&b| b == 0), "lue");
        keys(&mut d, b"autre\r");
        keys(&mut d, b"encore");
        d.flush_input();
        assert!(d.line.iter().all(|&b| b == 0) && d.ready.items.iter().all(|&b| b == 0));
        keys(&mut d, b"x\r");
        d.hang_up();
        assert!(d.ready.items.iter().all(|&b| b == 0), "fermé");
    }
}
