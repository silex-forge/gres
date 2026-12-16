//! Lecture sûre de données hostiles : ce que tout lecteur de format de
//! Silex utilise pour ne jamais lire hors bornes, ne jamais déborder et ne
//! jamais paniquer, quoi que porte l'entrée.
//!
//! - [`Reader`] : curseur borné sur une tranche (petit- et gros-boutiste,
//!   sous-tranches, sauts, étiquettes) ; une lecture refusée ne déplace
//!   pas le curseur ;
//! - lectures à une position ([`u32_le_at`], [`array_at`]…) et tranches à
//!   décalage de 64 bits ([`slice()`]) ;
//! - arithmétique de décalages et de tailles vérifiée ([`add`], [`mul`],
//!   [`sub`], [`to_usize`], [`aligned`], [`align_up`]) ;
//! - intervalles ([`Span`]) : construction vérifiée, inclusion,
//!   chevauchement, première paire qui se chevauche ([`first_overlap`]) ;
//! - texte : UTF-16 petit-boutiste ([`utf16_le`], [`utf16_until_nul`],
//!   [`utf16_to_utf8`]) et UTF-8 ([`utf8`]), bornés, dans la mémoire de
//!   l'appelant ;
//! - plafonds explicites : [`Budget`] (nombre d'entrées, d'octets) et
//!   [`Depth`] (profondeur d'imbrication).
//!
//! Chaque refus est une [`Error`]. **Pas de cryptographie ici**, ni de
//! comparaison à temps constant : c'est Onyx, la seule couche
//! cryptographique de Silex.
#![no_std]
#![forbid(unsafe_code)]

use core::ops::Range;

/// Pourquoi une lecture ou un calcul est refusé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Error {
    /// Moins d'octets que demandé.
    Short,
    /// Un calcul de décalage ou de taille déborde.
    Overflow,
    /// Hors de la plage permise, ou plage à l'envers.
    OutOfRange,
    /// Valeur non alignée, ou alignement qui n'est pas une puissance de
    /// deux.
    Misaligned,
    /// Pas les octets attendus (étiquette, signature).
    Mismatch,
    /// UTF-16 invalide (moitié de paire seule).
    Utf16,
    /// UTF-8 invalide.
    Utf8,
    /// Un plafond est atteint (compte, profondeur, place de sortie).
    Limit,
}

// --- arithmétique

/// `a + b`, ou [`Error::Overflow`].
///
/// # Errors
///
/// [`Error::Overflow`].
pub const fn add(a: u64, b: u64) -> Result<u64, Error> {
    match a.checked_add(b) {
        Some(sum) => Ok(sum),
        None => Err(Error::Overflow),
    }
}

/// `a × b`, ou [`Error::Overflow`].
///
/// # Errors
///
/// [`Error::Overflow`].
pub const fn mul(a: u64, b: u64) -> Result<u64, Error> {
    match a.checked_mul(b) {
        Some(product) => Ok(product),
        None => Err(Error::Overflow),
    }
}

/// `a − b`, ou [`Error::Overflow`] s'il passerait sous zéro.
///
/// # Errors
///
/// [`Error::Overflow`].
pub const fn sub(a: u64, b: u64) -> Result<u64, Error> {
    match a.checked_sub(b) {
        Some(difference) => Ok(difference),
        None => Err(Error::Overflow),
    }
}

/// `value` en `usize`, ou [`Error::Overflow`].
///
/// # Errors
///
/// [`Error::Overflow`].
pub fn to_usize(value: u64) -> Result<usize, Error> {
    usize::try_from(value).map_err(|_| Error::Overflow)
}

/// `value`, s'il est multiple de `align`, une puissance de deux.
///
/// # Errors
///
/// [`Error::Misaligned`].
pub const fn aligned(value: u64, align: u64) -> Result<u64, Error> {
    if !align.is_power_of_two() || value & (align.wrapping_sub(1)) != 0 {
        return Err(Error::Misaligned);
    }
    Ok(value)
}

/// Le premier multiple de `align` (une puissance de deux) qui n'est pas
/// sous `value`.
///
/// # Errors
///
/// [`Error::Misaligned`] si `align` n'est pas une puissance de deux,
/// [`Error::Overflow`] si le résultat ne tient pas.
pub const fn align_up(value: u64, align: u64) -> Result<u64, Error> {
    if !align.is_power_of_two() {
        return Err(Error::Misaligned);
    }
    let mask = align.wrapping_sub(1);
    match value.checked_add(mask) {
        Some(raised) => Ok(raised & !mask),
        None => Err(Error::Overflow),
    }
}

// --- lectures à une position

/// La plage `at..at + len` de `bytes`, décalage et longueur de 64 bits.
///
/// # Errors
///
/// [`Error::Overflow`] si la fin ne se calcule pas, [`Error::Short`] si
/// elle sort de `bytes`.
pub fn slice(bytes: &[u8], at: u64, len: u64) -> Result<&[u8], Error> {
    let end = to_usize(add(at, len)?)?;
    let start = to_usize(at)?;
    bytes.get(start..end).ok_or(Error::Short)
}

fn window(len: usize, at: usize, n: usize) -> Result<Range<usize>, Error> {
    match at.checked_add(n) {
        Some(end) if end <= len => Ok(at..end),
        _ => Err(Error::Short),
    }
}

/// Les `N` octets à `at`.
///
/// # Errors
///
/// [`Error::Short`].
pub fn array_at<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N], Error> {
    let range = window(bytes.len(), at, N)?;
    bytes
        .get(range)
        .and_then(|b| b.try_into().ok())
        .ok_or(Error::Short)
}

macro_rules! at_functions {
    ($($(#[$doc:meta])* $name:ident: $ty:ty = $from:ident;)*) => {$(
        $(#[$doc])*
        ///
        /// # Errors
        ///
        /// [`Error::Short`].
        pub fn $name(bytes: &[u8], at: usize) -> Result<$ty, Error> {
            array_at(bytes, at).map(<$ty>::$from)
        }
    )*};
}

at_functions! {
    /// L'entier de 16 bits petit-boutiste à `at`.
    u16_le_at: u16 = from_le_bytes;
    /// L'entier de 16 bits gros-boutiste à `at`.
    u16_be_at: u16 = from_be_bytes;
    /// L'entier de 32 bits petit-boutiste à `at`.
    u32_le_at: u32 = from_le_bytes;
    /// L'entier de 32 bits gros-boutiste à `at`.
    u32_be_at: u32 = from_be_bytes;
    /// L'entier de 64 bits petit-boutiste à `at`.
    u64_le_at: u64 = from_le_bytes;
    /// L'entier de 64 bits gros-boutiste à `at`.
    u64_be_at: u64 = from_be_bytes;
}

// --- curseur

/// Curseur borné sur une tranche : aucune lecture hors de la tranche n'est
/// possible, et une lecture refusée ne le déplace pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

macro_rules! reader_integers {
    ($($(#[$doc:meta])* $name:ident: $ty:ty = $from:ident;)*) => {$(
        $(#[$doc])*
        ///
        /// # Errors
        ///
        /// [`Error::Short`].
        pub fn $name(&mut self) -> Result<$ty, Error> {
            self.array().map(<$ty>::$from)
        }
    )*};
}

impl<'a> Reader<'a> {
    /// Curseur au début de `bytes`.
    #[must_use]
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// Octets déjà lus.
    #[must_use]
    pub const fn position(&self) -> usize {
        self.at
    }

    /// Octets de la tranche entière.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Octets qui restent à lire.
    #[must_use]
    pub const fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.at)
    }

    /// Plus rien à lire.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    /// Ce qui reste à lire, sans avancer.
    #[must_use]
    pub fn rest(&self) -> &'a [u8] {
        self.bytes.get(self.at..).unwrap_or_default()
    }

    /// Les `n` octets suivants.
    ///
    /// # Errors
    ///
    /// [`Error::Short`] ; le curseur ne bouge pas.
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let range = window(self.bytes.len(), self.at, n)?;
        let taken = self.bytes.get(range.clone()).ok_or(Error::Short)?;
        self.at = range.end;
        Ok(taken)
    }

    /// Saute `n` octets.
    ///
    /// # Errors
    ///
    /// [`Error::Short`] ; le curseur ne bouge pas.
    pub fn skip(&mut self, n: usize) -> Result<(), Error> {
        self.bytes(n).map(|_| ())
    }

    /// Un curseur sur les `n` octets suivants seulement ; celui-ci passe
    /// après eux.
    ///
    /// # Errors
    ///
    /// [`Error::Short`] ; le curseur ne bouge pas.
    pub fn sub(&mut self, n: usize) -> Result<Self, Error> {
        self.bytes(n).map(Self::new)
    }

    /// Les `N` octets suivants.
    ///
    /// # Errors
    ///
    /// [`Error::Short`] ; le curseur ne bouge pas.
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let value = array_at(self.bytes, self.at)?;
        self.at = window(self.bytes.len(), self.at, N)?.end;
        Ok(value)
    }

    /// Les octets suivants doivent être `expected` (une signature).
    ///
    /// # Errors
    ///
    /// [`Error::Short`] ou [`Error::Mismatch`] ; le curseur ne bouge pas.
    pub fn tag(&mut self, expected: &[u8]) -> Result<(), Error> {
        let range = window(self.bytes.len(), self.at, expected.len())?;
        if self.bytes.get(range.clone()) != Some(expected) {
            return Err(Error::Mismatch);
        }
        self.at = range.end;
        Ok(())
    }

    /// Un octet.
    ///
    /// # Errors
    ///
    /// [`Error::Short`].
    pub fn u8(&mut self) -> Result<u8, Error> {
        self.array::<1>().map(|[byte]| byte)
    }

    reader_integers! {
        /// Un entier de 16 bits petit-boutiste.
        u16_le: u16 = from_le_bytes;
        /// Un entier de 16 bits gros-boutiste.
        u16_be: u16 = from_be_bytes;
        /// Un entier de 32 bits petit-boutiste.
        u32_le: u32 = from_le_bytes;
        /// Un entier de 32 bits gros-boutiste.
        u32_be: u32 = from_be_bytes;
        /// Un entier de 64 bits petit-boutiste.
        u64_le: u64 = from_le_bytes;
        /// Un entier de 64 bits gros-boutiste.
        u64_be: u64 = from_be_bytes;
    }
}

// --- intervalles

/// Intervalle semi-ouvert `[start, end)` de positions (octets, secteurs,
/// blocs), dont la fin a été calculée sans débordement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    start: u64,
    end: u64,
}

impl Span {
    /// `len` positions à partir de `start`.
    ///
    /// # Errors
    ///
    /// [`Error::Overflow`] si la fin ne tient pas sur 64 bits.
    pub const fn new(start: u64, len: u64) -> Result<Self, Error> {
        match start.checked_add(len) {
            Some(end) => Ok(Self { start, end }),
            None => Err(Error::Overflow),
        }
    }

    /// De `first` à `last` compris (comme les tables de partitions).
    ///
    /// # Errors
    ///
    /// [`Error::OutOfRange`] si `first` > `last`, [`Error::Overflow`] si
    /// `last` + 1 ne tient pas.
    pub const fn inclusive(first: u64, last: u64) -> Result<Self, Error> {
        if first > last {
            return Err(Error::OutOfRange);
        }
        match last.checked_add(1) {
            Some(end) => Ok(Self { start: first, end }),
            None => Err(Error::Overflow),
        }
    }

    /// Première position.
    #[must_use]
    pub const fn start(&self) -> u64 {
        self.start
    }

    /// Position qui suit la dernière.
    #[must_use]
    pub const fn end(&self) -> u64 {
        self.end
    }

    /// Dernière position ; `None` si l'intervalle est vide.
    #[must_use]
    pub const fn last(&self) -> Option<u64> {
        if self.is_empty() {
            None
        } else {
            self.end.checked_sub(1)
        }
    }

    /// Nombre de positions.
    #[must_use]
    pub const fn len(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }

    /// Aucune position.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.start >= self.end
    }

    /// `position` y est.
    #[must_use]
    pub const fn contains(&self, position: u64) -> bool {
        self.start <= position && position < self.end
    }

    /// `other` y est tout entier.
    #[must_use]
    pub const fn contains_span(&self, other: &Self) -> bool {
        self.start <= other.start && other.end <= self.end
    }

    /// Une position au moins est dans les deux.
    #[must_use]
    pub const fn overlaps(&self, other: &Self) -> bool {
        !self.is_empty() && !other.is_empty() && self.start < other.end && other.start < self.end
    }

    /// Lui-même, s'il est tout entier dans `limit`.
    ///
    /// # Errors
    ///
    /// [`Error::OutOfRange`].
    pub const fn within(self, limit: &Self) -> Result<Self, Error> {
        if limit.contains_span(&self) {
            Ok(self)
        } else {
            Err(Error::OutOfRange)
        }
    }
}

/// Les rangs de la première paire d'intervalles qui se chevauchent (dans
/// l'ordre de `spans`), ou `None`. Toute paire est comparée, sans
/// allocation : n²/2 comparaisons, pour des listes courtes et plafonnées.
#[must_use]
pub fn first_overlap(spans: &[Span]) -> Option<(usize, usize)> {
    spans.iter().enumerate().find_map(|(i, a)| {
        let later = spans.get(i.saturating_add(1)..)?;
        let j = later.iter().position(|b| a.overlaps(b))?;
        Some((i, i.saturating_add(1).saturating_add(j)))
    })
}

// --- texte

/// Les unités UTF-16 petit-boutistes de `bytes`, rangées dans `out` ;
/// rend leur nombre.
///
/// # Errors
///
/// [`Error::Short`] si `bytes` a un nombre impair d'octets,
/// [`Error::Limit`] si `out` est trop court.
pub fn utf16_le(bytes: &[u8], out: &mut [u16]) -> Result<usize, Error> {
    if !bytes.len().is_multiple_of(2) {
        return Err(Error::Short);
    }
    let count = bytes.len() / 2;
    let out = out.get_mut(..count).ok_or(Error::Limit)?;
    for (unit, pair) in out.iter_mut().zip(bytes.chunks_exact(2)) {
        *unit = u16_le_at(pair, 0)?;
    }
    Ok(count)
}

/// Les unités jusqu'à la première nulle (exclue), ou toutes.
#[must_use]
pub fn utf16_until_nul(units: &[u16]) -> &[u16] {
    let len = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    units.get(..len).unwrap_or(units)
}

/// `units` (UTF-16) écrit en UTF-8 dans `out` ; rend le texte.
///
/// # Errors
///
/// [`Error::Utf16`] pour une moitié de paire seule, [`Error::Limit`] si
/// `out` est trop court (rien n'est coupé au milieu d'un caractère).
pub fn utf16_to_utf8<'b>(units: &[u16], out: &'b mut [u8]) -> Result<&'b str, Error> {
    let mut len = 0usize;
    for decoded in char::decode_utf16(units.iter().copied()) {
        let c = decoded.map_err(|_| Error::Utf16)?;
        let end = len.checked_add(c.len_utf8()).ok_or(Error::Limit)?;
        let place = out.get_mut(len..end).ok_or(Error::Limit)?;
        c.encode_utf8(place);
        len = end;
    }
    let written = out.get(..len).ok_or(Error::Limit)?;
    core::str::from_utf8(written).map_err(|_| Error::Utf8)
}

/// Le texte UTF-8 de `bytes`, jusqu'au premier octet nul (exclu), de
/// `max` octets au plus.
///
/// # Errors
///
/// [`Error::Limit`] au-delà de `max` octets, [`Error::Utf8`] si le texte
/// n'est pas de l'UTF-8.
pub fn utf8(bytes: &[u8], max: usize) -> Result<&str, Error> {
    let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    if len > max {
        return Err(Error::Limit);
    }
    let text = bytes.get(..len).ok_or(Error::Short)?;
    core::str::from_utf8(text).map_err(|_| Error::Utf8)
}

// --- plafonds

/// Un plafond qui se consomme : entrées lues, octets alloués, tours de
/// boucle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    left: u64,
}

impl Budget {
    /// `max` unités à prendre, au plus.
    #[must_use]
    pub const fn new(max: u64) -> Self {
        Self { left: max }
    }

    /// Unités qui restent.
    #[must_use]
    pub const fn left(&self) -> u64 {
        self.left
    }

    /// Prend `n` unités.
    ///
    /// # Errors
    ///
    /// [`Error::Limit`] s'il n'en reste pas assez ; rien n'est pris.
    pub const fn take(&mut self, n: u64) -> Result<(), Error> {
        match self.left.checked_sub(n) {
            Some(left) => {
                self.left = left;
                Ok(())
            }
            None => Err(Error::Limit),
        }
    }
}

/// Profondeur d'imbrication bornée : chaque niveau en ouvre un autre, ou
/// refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Depth {
    level: u32,
    max: u32,
}

impl Depth {
    /// La racine, qui permet `max` niveaux sous elle.
    #[must_use]
    pub const fn new(max: u32) -> Self {
        Self { level: 0, max }
    }

    /// Niveau courant, 0 à la racine.
    #[must_use]
    pub const fn level(&self) -> u32 {
        self.level
    }

    /// Le niveau suivant.
    ///
    /// # Errors
    ///
    /// [`Error::Limit`] au-delà du plafond.
    pub const fn enter(&self) -> Result<Self, Error> {
        if self.level >= self.max {
            return Err(Error::Limit);
        }
        Ok(Self {
            level: self.level.saturating_add(1),
            max: self.max,
        })
    }
}
