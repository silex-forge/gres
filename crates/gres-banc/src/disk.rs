//! Disque d'essai à table GPT, pour le contrôleur NVMe de QEMU : amorce
//! protectrice, en-tête et entrées au début, leur copie à la fin,
//! partitions remplies à la demande. Deux fabrications des mêmes
//! partitions donnent les mêmes octets (identifiants fixes, choisis par
//! l'appelant).
//!
//! La table écrite est relue par `gres-gpt` dans les essais : le banc
//! fabrique ce que le lecteur de Silex accepte.

use std::fs;
use std::path::Path;

use gres_crc32::crc32;
use gres_gpt::Guid;

use crate::{Error, Result};

/// Octets d'un secteur.
pub const SECTOR: u64 = 512;
/// Entrées de la table : 128 de 128 octets, 32 secteurs.
const ENTRIES: u64 = 128;
const ENTRY_BYTES: u64 = 128;
const ENTRY_SECTORS: u64 = ENTRIES * ENTRY_BYTES / SECTOR;
/// Premier secteur utilisable.
pub const FIRST_USABLE: u64 = 2 + ENTRY_SECTORS;

fn disk(why: impl Into<String>) -> Error {
    Error::Disk(why.into())
}

/// Une partition à poser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Type.
    pub kind: Guid,
    /// Identifiant unique.
    pub unique: Guid,
    /// Premier secteur.
    pub first: u64,
    /// Secteurs.
    pub sectors: u64,
    /// Nom (36 unités UTF-16 au plus).
    pub name: String,
    /// Contenu posé au début de la partition (complété de zéros).
    pub content: Vec<u8>,
}

/// Un disque à table GPT, décrit avant d'être écrit.
#[derive(Debug, Clone)]
pub struct GptDisk {
    sectors: u64,
    disk_guid: Guid,
    parts: Vec<Part>,
}

impl GptDisk {
    /// Disque de `sectors` secteurs de 512 octets, sans partition.
    #[must_use]
    pub fn new(sectors: u64, disk_guid: Guid) -> Self {
        Self {
            sectors,
            disk_guid,
            parts: Vec::new(),
        }
    }

    /// Dernier secteur utilisable : avant la copie des entrées et de
    /// l'en-tête.
    #[must_use]
    pub fn last_usable(&self) -> u64 {
        self.sectors.saturating_sub(2 + ENTRY_SECTORS)
    }

    /// Ajoute une partition.
    ///
    /// # Errors
    ///
    /// [`Error::Disk`] : 128 partitions déjà, hors de la zone utilisable,
    /// vide, sur une autre, nom trop long, contenu plus grand qu'elle.
    pub fn part(&mut self, part: Part) -> Result<&mut Self> {
        if self.parts.len() >= ENTRIES as usize {
            return Err(disk("128 partitions au plus"));
        }
        let last = part
            .first
            .checked_add(part.sectors)
            .and_then(|end| end.checked_sub(1))
            .filter(|_| part.sectors > 0)
            .ok_or_else(|| disk(format!("« {} » : vide ou hors bornes", part.name)))?;
        if part.first < FIRST_USABLE || last > self.last_usable() {
            return Err(disk(format!(
                "« {} » hors de la zone utilisable ({FIRST_USABLE}..={})",
                part.name,
                self.last_usable()
            )));
        }
        if self
            .parts
            .iter()
            .any(|p| part.first < p.first + p.sectors && p.first < part.first + part.sectors)
        {
            return Err(disk(format!(
                "« {} » chevauche une autre partition",
                part.name
            )));
        }
        if part.name.encode_utf16().count() > 36 {
            return Err(disk(format!(
                "« {} » : nom de plus de 36 unités",
                part.name
            )));
        }
        if part.content.len() as u64 > part.sectors * SECTOR {
            return Err(disk(format!(
                "« {} » : contenu plus grand qu'elle",
                part.name
            )));
        }
        self.parts.push(part);
        Ok(self)
    }

    /// Les octets du disque.
    ///
    /// # Errors
    ///
    /// [`Error::Disk`] : disque trop petit pour sa table, ou trop grand
    /// pour la mémoire.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        if self.sectors < 2 * FIRST_USABLE + 1 {
            return Err(disk("disque trop petit pour sa table"));
        }
        let len = self
            .sectors
            .checked_mul(SECTOR)
            .and_then(|len| usize::try_from(len).ok())
            .ok_or_else(|| disk("disque trop grand"))?;
        let mut bytes = vec![0u8; len];
        let put = |bytes: &mut [u8], sector: u64, data: &[u8]| {
            let at = (sector * SECTOR) as usize;
            bytes[at..at + data.len()].copy_from_slice(data);
        };
        // Amorce protectrice : une partition 0xEE couvre tout le disque.
        let mut mbr = [0u8; 16];
        mbr[1..4].copy_from_slice(&[0x00, 0x02, 0x00]);
        mbr[4] = 0xEE;
        mbr[5..8].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
        mbr[8..12].copy_from_slice(&1u32.to_le_bytes());
        let span = u32::try_from(self.sectors - 1).unwrap_or(u32::MAX);
        mbr[12..16].copy_from_slice(&span.to_le_bytes());
        bytes[446..462].copy_from_slice(&mbr);
        bytes[510..512].copy_from_slice(&[0x55, 0xAA]);
        let mut entries = vec![0u8; (ENTRIES * ENTRY_BYTES) as usize];
        for (i, part) in self.parts.iter().enumerate() {
            let e = &mut entries[i * 128..(i + 1) * 128];
            e[0..16].copy_from_slice(&part.kind.0);
            e[16..32].copy_from_slice(&part.unique.0);
            e[32..40].copy_from_slice(&part.first.to_le_bytes());
            e[40..48].copy_from_slice(&(part.first + part.sectors - 1).to_le_bytes());
            for (j, unit) in part.name.encode_utf16().enumerate() {
                e[56 + 2 * j..58 + 2 * j].copy_from_slice(&unit.to_le_bytes());
            }
            put(&mut bytes, part.first, &part.content);
        }
        let entries_crc = crc32(&entries);
        let last = self.sectors - 1;
        let backup_entries = last - ENTRY_SECTORS;
        put(&mut bytes, 2, &entries);
        put(&mut bytes, backup_entries, &entries);
        put(&mut bytes, 1, &self.header(1, last, 2, entries_crc));
        put(
            &mut bytes,
            last,
            &self.header(last, 1, backup_entries, entries_crc),
        );
        Ok(bytes)
    }

    /// En-tête de 92 octets, sa somme calculée.
    fn header(&self, this: u64, other: u64, entries_at: u64, entries_crc: u32) -> Vec<u8> {
        let mut h = Vec::with_capacity(92);
        h.extend_from_slice(b"EFI PART");
        h.extend_from_slice(&0x0001_0000u32.to_le_bytes());
        h.extend_from_slice(&92u32.to_le_bytes());
        h.extend_from_slice(&[0; 8]);
        h.extend_from_slice(&this.to_le_bytes());
        h.extend_from_slice(&other.to_le_bytes());
        h.extend_from_slice(&FIRST_USABLE.to_le_bytes());
        h.extend_from_slice(&self.last_usable().to_le_bytes());
        h.extend_from_slice(&self.disk_guid.0);
        h.extend_from_slice(&entries_at.to_le_bytes());
        h.extend_from_slice(&(ENTRIES as u32).to_le_bytes());
        h.extend_from_slice(&(ENTRY_BYTES as u32).to_le_bytes());
        h.extend_from_slice(&entries_crc.to_le_bytes());
        let sum = crc32(&h);
        h[16..20].copy_from_slice(&sum.to_le_bytes());
        h
    }

    /// Écrit le disque dans le fichier `path` (remplacé s'il existe).
    ///
    /// # Errors
    ///
    /// Voir [`Self::to_bytes`] ; [`Error::Io`].
    pub fn write(&self, path: &Path) -> Result<()> {
        let bytes = self.to_bytes()?;
        fs::write(path, bytes).map_err(|e| Error::io(format!("disque {}", path.display()), e))
    }
}
