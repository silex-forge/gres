//! Table de partitions GPT, lue comme une donnée hostile, sans allocation.
//!
//! Deux façons de lire, pour deux sortes d'appelants :
//!
//! - **par le disque** : [`read`] prend un lecteur de secteurs
//!   ([`SectorRead`], fourni par l'appelant) et un tampon de l'appelant ; il
//!   y lit le secteur 1, vérifie l'en-tête, puis y lit les entrées et les
//!   vérifie ;
//! - **par les octets** : [`Header::parse`] sur les octets du secteur 1,
//!   puis [`Header::table`] sur ceux des entrées que l'en-tête désigne.
//!
//! Les deux rendent une [`Table`] **vérifiée en entier**, qui vit dans les
//! octets de l'appelant : ses partitions s'énumèrent
//! ([`Table::partitions`]) ou se cherchent par type et identifiant unique
//! ([`Table::find`]). Rien n'est relu du disque après la vérification.
//!
//! Rien n'est rendu d'une table douteuse. L'en-tête doit porter sa
//! signature, sa révision (1.0), sa propre somme (CRC-32) et des bornes qui
//! tiennent sur le disque ; les entrées, leur somme ; **chaque** entrée non
//! vide doit être bien formée et dans la zone utilisable, et aucune ne doit
//! en chevaucher une autre : une table où une partition déborde sur sa
//! voisine est refusée en entière. Une partition cherchée doit y être une
//! fois, pas deux.
//!
//! Limites, par décision : secteurs de 512 ou de 4 096 octets ;
//! [`MAX_ENTRIES`] entrées au plus, de 128, 256 ou 512 octets (la norme
//! veut 128 × 2ⁿ) ; seul l'en-tête principal est lu, la copie de fin de
//! disque ne l'est pas (un en-tête principal abîmé est une erreur, pas une
//! réparation) ; rien n'est jamais écrit.
#![no_std]
#![forbid(unsafe_code)]

use core::iter::FusedIterator;
use core::slice::ChunksExact;

use gres_crc32::Crc32;
use gres_secu::{Span, array_at, u32_le_at, u64_le_at};

/// Entrées d'une table, au plus (ce que posent les outils courants).
pub const MAX_ENTRIES: u32 = 128;
/// Octets d'une entrée, au plus.
pub const ENTRY_BYTES_MAX: usize = 512;
/// Octets des entrées, au plus : un tampon de cette taille suffit à
/// [`read`] pour toute table acceptée (16 Kio suffisent aux tables
/// courantes, 128 entrées de 128 octets).
pub const TABLE_BYTES_MAX: usize = 128 * ENTRY_BYTES_MAX;

/// Octets de l'en-tête que la norme définit.
const HEADER_BYTES: usize = 92;
/// Révision 1.0.
const REVISION: u32 = 0x0001_0000;
/// Octets d'une entrée que la norme définit (la suite est sommée, pas lue).
const ENTRY_BYTES: usize = 128;
/// Unités UTF-16 d'un nom.
const NAME_UNITS: usize = 36;

/// Un identifiant de 16 octets, dans l'ordre où le disque les porte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Guid(pub [u8; 16]);

impl Guid {
    /// L'identifiant écrit `AABBCCDD-EEFF-GGHH-IIJJ-KKLLMMNNOOPP` : sur le
    /// disque, les trois premiers groupes sont à l'envers.
    #[must_use]
    pub const fn from_fields(a: u32, b: u16, c: u16, d: [u8; 8]) -> Self {
        let [a0, a1, a2, a3] = a.to_le_bytes();
        let [b0, b1] = b.to_le_bytes();
        let [c0, c1] = c.to_le_bytes();
        let [d0, d1, d2, d3, d4, d5, d6, d7] = d;
        Self([
            a0, a1, a2, a3, b0, b1, c0, c1, d0, d1, d2, d3, d4, d5, d6, d7,
        ])
    }
}

/// Type « système de fichiers Linux »
/// (0FC63DAF-8483-4772-8E79-3D69D8477DE4).
pub const LINUX_FILESYSTEM: Guid = Guid::from_fields(
    0x0FC6_3DAF,
    0x8483,
    0x4772,
    [0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47, 0x7D, 0xE4],
);

/// Pourquoi la table n'est pas crue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Secteurs ni de 512 ni de 4 096 octets.
    SectorSize,
    /// Trop peu d'octets donnés (entrées, ou tampon de [`read`]).
    Short,
    /// Pas la signature « EFI PART », ou une autre révision.
    Signature,
    /// Taille d'en-tête impossible, ou somme de l'en-tête fausse.
    Header,
    /// Bornes de l'en-tête qui ne tiennent pas sur le disque.
    Bounds,
    /// Nombre ou taille d'entrées que la crate ne lit pas.
    Layout,
    /// Somme des entrées fausse.
    Table,
    /// Une entrée mal formée ou hors de la zone utilisable.
    Entry,
    /// Deux partitions se chevauchent.
    Overlap,
    /// La partition cherchée n'y est pas.
    Absent,
    /// La partition cherchée y est plus d'une fois.
    Ambiguous,
}

/// Refus de [`read`] : le disque a échoué, ou sa table n'est pas crue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError<E> {
    /// Le lecteur de secteurs a échoué ; son erreur, telle quelle.
    Device(E),
    /// La table n'est pas crue.
    Gpt(Error),
}

impl<E> From<Error> for ReadError<E> {
    fn from(error: Error) -> Self {
        Self::Gpt(error)
    }
}

/// Lecteur de secteurs, fourni par l'appelant.
pub trait SectorRead {
    /// Échec du périphérique.
    type Error;

    /// Octets d'un secteur.
    fn sector_size(&self) -> usize;

    /// Secteurs du disque.
    fn sector_count(&self) -> u64;

    /// Lit les `buf.len() / sector_size()` secteurs qui commencent au
    /// secteur `lba`. [`read`] ne demande que des secteurs entiers, au
    /// moins un, tous sur le disque.
    ///
    /// # Errors
    ///
    /// L'échec du périphérique, rendu tel quel dans
    /// [`ReadError::Device`].
    fn read_sectors(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Self::Error>;
}

/// Lit et vérifie la table du disque `dev` dans `buf`, le tampon de
/// l'appelant : il doit tenir un secteur et les entrées arrondies au
/// secteur ([`TABLE_BYTES_MAX`] suffit toujours). Deux lectures au plus :
/// le secteur 1, puis les entrées ; aucune hors du disque.
///
/// # Errors
///
/// [`ReadError::Device`] si le disque échoue ; [`ReadError::Gpt`] si la
/// table n'est pas crue ([`Error::Short`] : tampon trop petit).
pub fn read<'b, R: SectorRead + ?Sized>(
    dev: &mut R,
    buf: &'b mut [u8],
) -> Result<Table<'b>, ReadError<R::Error>> {
    let sector_size = dev.sector_size();
    if !supported(sector_size) {
        return Err(Error::SectorSize.into());
    }
    let disk_sectors = dev.sector_count();
    // Le secteur 1 doit être sur le disque.
    if disk_sectors < 2 {
        return Err(Error::Bounds.into());
    }
    let sector = buf.get_mut(..sector_size).ok_or(Error::Short)?;
    dev.read_sectors(1, sector).map_err(ReadError::Device)?;
    let header = Header::parse(sector, disk_sectors)?;
    // Au plus 64 Kio : tient dans `usize`.
    let area = usize::try_from(header.table_sectors())
        .ok()
        .and_then(|sectors| sectors.checked_mul(sector_size))
        .ok_or(Error::Short)?;
    let entries = buf.get_mut(..area).ok_or(Error::Short)?;
    dev.read_sectors(header.entries_lba, entries)
        .map_err(ReadError::Device)?;
    let buf: &'b [u8] = buf;
    Ok(header.table(buf)?)
}

fn supported(sector_size: usize) -> bool {
    sector_size == 512 || sector_size == 4096
}

/// Champ de l'en-tête ; un champ hors du secteur est un en-tête faux.
fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    u32_le_at(bytes, at).ok()
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    u64_le_at(bytes, at).ok()
}

/// Ce que l'en-tête dit, vérifié contre la taille du disque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// Octets d'un secteur.
    sector_size: usize,
    /// Premier secteur des entrées.
    entries_lba: u64,
    /// Nombre d'entrées, de 1 à [`MAX_ENTRIES`].
    count: u32,
    /// Octets d'une entrée : 128, 256 ou 512.
    entry_size: usize,
    /// Somme annoncée des entrées.
    entries_crc: u32,
    /// Premier et dernier secteurs où une partition peut être.
    usable: (u64, u64),
}

impl Header {
    /// Lit l'en-tête dans `sector`, les octets du secteur 1 d'un disque de
    /// `disk_sectors` secteurs de `sector.len()` octets.
    ///
    /// # Errors
    ///
    /// [`Error`] : rien n'est à croire de cette table.
    pub fn parse(sector: &[u8], disk_sectors: u64) -> Result<Self, Error> {
        let sector_size = sector.len();
        if !supported(sector_size) {
            return Err(Error::SectorSize);
        }
        if sector.get(..8) != Some(b"EFI PART") || u32_at(sector, 8) != Some(REVISION) {
            return Err(Error::Signature);
        }
        // La somme couvre la taille que l'en-tête annonce, son propre
        // champ compté comme nul.
        let size = u32_at(sector, 12)
            .and_then(|size| usize::try_from(size).ok())
            .filter(|size| (HEADER_BYTES..=sector_size).contains(size))
            .ok_or(Error::Header)?;
        let mut sum = Crc32::new();
        sum.update(sector.get(..16).ok_or(Error::Header)?);
        sum.update(&[0; 4]);
        sum.update(sector.get(20..size).ok_or(Error::Header)?);
        if Some(sum.finish()) != u32_at(sector, 16) {
            return Err(Error::Header);
        }
        let field = |at| u64_at(sector, at).ok_or(Error::Header);
        let (own, first, last, entries_lba) = (field(24)?, field(40)?, field(48)?, field(72)?);
        let count = u32_at(sector, 80).ok_or(Error::Header)?;
        let entry_size = u32_at(sector, 84)
            .and_then(|size| usize::try_from(size).ok())
            .ok_or(Error::Header)?;
        if !(1..=MAX_ENTRIES).contains(&count)
            || !matches!(entry_size, ENTRY_BYTES | 256 | ENTRY_BYTES_MAX)
        {
            return Err(Error::Layout);
        }
        let header = Self {
            sector_size,
            entries_lba,
            count,
            entry_size,
            entries_crc: u32_at(sector, 88).ok_or(Error::Header)?,
            usable: (first, last),
        };
        // Le disque tient en octets sur 64 bits (les décalages en octets
        // des partitions aussi) ; les entrées tiennent entre le secteur 2
        // et la zone utilisable, qui tient sur le disque.
        let entries_end = entries_lba.checked_add(header.table_sectors());
        if own != 1
            || disk_sectors.checked_mul(sector_size as u64).is_none()
            || entries_lba < 2
            || entries_end.is_none_or(|end| end > first)
            || first > last
            || last >= disk_sectors
        {
            return Err(Error::Bounds);
        }
        Ok(header)
    }

    /// Octets d'un secteur.
    #[must_use]
    pub const fn sector_size(&self) -> usize {
        self.sector_size
    }

    /// Premier secteur des entrées.
    #[must_use]
    pub const fn entries_lba(&self) -> u64 {
        self.entries_lba
    }

    /// Octets des entrées à lire à partir de [`Self::entries_lba`] :
    /// [`TABLE_BYTES_MAX`] au plus.
    #[must_use]
    pub const fn table_bytes(&self) -> usize {
        // `count` ≤ 128 et `entry_size` ≤ 512 : au plus 64 Kio.
        (self.count as usize).saturating_mul(self.entry_size)
    }

    /// Premier et dernier secteurs où une partition peut être.
    #[must_use]
    pub const fn usable(&self) -> (u64, u64) {
        self.usable
    }

    /// Secteurs qui portent les entrées.
    const fn table_sectors(&self) -> u64 {
        (self.table_bytes() as u64).div_ceil(self.sector_size as u64)
    }

    /// Vérifie `entries`, les octets lus à [`Self::entries_lba`] (au moins
    /// [`Self::table_bytes`] ; le surplus est ignoré).
    ///
    /// # Errors
    ///
    /// [`Error::Short`], [`Error::Table`], [`Error::Entry`],
    /// [`Error::Overlap`] : rien n'est à croire de cette table.
    pub fn table<'a>(&self, entries: &'a [u8]) -> Result<Table<'a>, Error> {
        let bytes = entries.get(..self.table_bytes()).ok_or(Error::Short)?;
        if gres_crc32::crc32(bytes) != self.entries_crc {
            return Err(Error::Table);
        }
        // D'abord chaque entrée seule : une table mal formée est dite
        // [`Error::Entry`], quoi qu'elle porte d'autre.
        for entry in bytes.chunks_exact(self.entry_size) {
            self.extent(entry)?;
        }
        // Puis les paires : aucune entrée ne touche une de celles qui la
        // suivent, toute paire est ainsi comparée une fois.
        let spans = bytes
            .chunks_exact(self.entry_size)
            .map(|entry| Raw::parse(entry).and_then(|raw| raw.span().ok()));
        for (rank, span) in spans.clone().enumerate() {
            let Some(span) = span else {
                continue;
            };
            for other in spans.clone().skip(rank.saturating_add(1)).flatten() {
                if span.overlaps(&other) {
                    return Err(Error::Overlap);
                }
            }
        }
        Ok(Table {
            header: *self,
            entries: bytes,
        })
    }

    /// Les secteurs de `entry`, à l'endroit et dans la zone utilisable ;
    /// `None` si elle est vide (type nul).
    fn extent(&self, entry: &[u8]) -> Result<Option<Span>, Error> {
        let Some(raw) = Raw::parse(entry) else {
            return Ok(None);
        };
        // L'en-tête vérifié garantit `usable.0` ≤ `usable.1` < disque.
        let usable = Span::inclusive(self.usable.0, self.usable.1).map_err(|_| Error::Entry)?;
        let span = raw
            .span()
            .and_then(|span| span.within(&usable))
            .map_err(|_| Error::Entry)?;
        Ok(Some(span))
    }
}

/// Les champs lus d'une entrée non vide.
struct Raw {
    kind: Guid,
    first: u64,
    last: u64,
}

impl Raw {
    /// `None` si l'entrée est vide (type nul) ou trop courte.
    fn parse(entry: &[u8]) -> Option<Self> {
        let kind = Guid(array_at(entry, 0).ok()?);
        if kind.0 == [0; 16] {
            return None;
        }
        Some(Self {
            kind,
            first: u64_at(entry, 32)?,
            last: u64_at(entry, 40)?,
        })
    }

    /// Ses secteurs : à l'endroit, la fin calculée sans débordement.
    fn span(&self) -> Result<Span, gres_secu::Error> {
        Span::inclusive(self.first, self.last)
    }
}

/// Une table vérifiée en entier, dans les octets de l'appelant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Table<'a> {
    header: Header,
    entries: &'a [u8],
}

impl<'a> Table<'a> {
    /// L'en-tête de la table.
    #[must_use]
    pub const fn header(&self) -> &Header {
        &self.header
    }

    /// Les partitions, dans l'ordre de la table ; les entrées vides sont
    /// sautées.
    #[must_use]
    pub fn partitions(&self) -> Partitions<'a> {
        Partitions {
            entries: self.entries.chunks_exact(self.header.entry_size),
            index: 0,
        }
    }

    /// La partition du type `kind` et d'identifiant `unique`.
    ///
    /// # Errors
    ///
    /// [`Error::Absent`] ou [`Error::Ambiguous`] : elle n'y est pas une
    /// fois exactement.
    pub fn find(&self, kind: Guid, unique: Guid) -> Result<Partition, Error> {
        let mut found = None;
        for partition in self.partitions() {
            if partition.kind == kind && partition.unique == unique {
                if found.is_some() {
                    return Err(Error::Ambiguous);
                }
                found = Some(partition);
            }
        }
        found.ok_or(Error::Absent)
    }
}

/// Les partitions d'une [`Table`], dans l'ordre de la table.
#[derive(Debug, Clone)]
pub struct Partitions<'a> {
    entries: ChunksExact<'a, u8>,
    index: u32,
}

impl Iterator for Partitions<'_> {
    type Item = Partition;

    fn next(&mut self) -> Option<Partition> {
        loop {
            let entry = self.entries.next()?;
            let index = self.index;
            // Au plus 128 entrées.
            self.index = index.saturating_add(1);
            if let Some(partition) = Partition::parse(index, entry) {
                return Some(partition);
            }
        }
    }
}

impl FusedIterator for Partitions<'_> {}

/// Une partition. Sortie d'une [`Table`], elle est dans la zone
/// utilisable, n'en chevauche aucune autre, et ses décalages en octets
/// (`first × taille de secteur`, `sectors × taille de secteur`) tiennent
/// sur 64 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Partition {
    /// Rang dans la table, depuis 0.
    pub index: u32,
    /// Type.
    pub kind: Guid,
    /// Identifiant unique.
    pub unique: Guid,
    /// Premier secteur.
    pub first: u64,
    /// Nombre de secteurs, au moins un.
    pub sectors: u64,
    /// Nom (UTF-16, complété de zéros) : voir [`Self::name`].
    pub name: [u16; NAME_UNITS],
}

impl Partition {
    /// La partition d'une entrée vérifiée ; `None` si elle est vide.
    fn parse(index: u32, entry: &[u8]) -> Option<Self> {
        let raw = Raw::parse(entry)?;
        let mut name = [0u16; NAME_UNITS];
        let units = entry.get(56..ENTRY_BYTES)?.chunks_exact(2);
        for (unit, pair) in name.iter_mut().zip(units) {
            *unit = u16::from_le_bytes(pair.try_into().ok()?);
        }
        Some(Self {
            index,
            kind: raw.kind,
            unique: Guid(array_at(entry, 16).ok()?),
            first: raw.first,
            // Vérifiée : `first` ≤ `last` < taille du disque.
            sectors: raw.span().ok()?.len(),
            name,
        })
    }

    /// Le nom, jusqu'au premier zéro, en unités UTF-16 telles que le
    /// disque les porte (peut-être pas de l'UTF-16 valide :
    /// `char::decode_utf16` le dira).
    #[must_use]
    pub fn name(&self) -> &[u16] {
        gres_secu::utf16_until_nul(&self.name)
    }

    /// Le secteur du disque où commencent `count` secteurs pris à `lba`
    /// **dans la partition** ; `None` s'ils n'y tiennent pas tous,
    /// débordement du calcul compris, ou si `count` est nul. C'est la
    /// seule traduction d'une adresse relative en adresse de disque.
    #[must_use]
    pub fn absolute(&self, lba: u64, count: u64) -> Option<u64> {
        let end = lba.checked_add(count)?;
        if count == 0 || end > self.sectors {
            return None;
        }
        self.first.checked_add(lba)
    }
}
