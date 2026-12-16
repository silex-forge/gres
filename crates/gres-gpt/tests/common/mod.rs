//! Outils communs des essais : disque en mémoire qui surveille ses
//! lectures (celui de `gres-essai`), table GPT fabriquée champ par champ,
//! campagnes déterministes (celles de `gres-essai`).

// Chaque fichier d'essai ne prend pas tout.
#![allow(dead_code)]

use std::ops::{Deref, DerefMut};

use gres_crc32::crc32;
pub use gres_essai::disk::{Fault, MemDisk};
#[allow(unused_imports)]
pub use gres_essai::{Rng, campaign};
use gres_gpt::{Error, Guid, Partition, ReadError, SectorRead, TABLE_BYTES_MAX, read};

/// Le type « Silex — essai » et l'identifiant de la partition d'essai
/// (repris des essais de Quartz).
pub const KIND: Guid = Guid::from_fields(
    0x8E0F_B31F,
    0x03CD,
    0x42C8,
    [0xB7, 0xE6, 0x42, 0x0B, 0x8F, 0x9D, 0xD8, 0x80],
);
pub const UNIQUE: Guid = Guid::from_fields(
    0x270F_876C,
    0x8DDC,
    0x4754,
    [0xB6, 0x53, 0x97, 0x28, 0xC3, 0x0E, 0xC9, 0xF6],
);
/// Type des systèmes de fichiers de Linux, pour les voisines.
pub const LINUX: Guid = gres_gpt::LINUX_FILESYSTEM;

/// Secteurs du disque d'essai.
pub const DISK: u64 = 16384;
/// Les deux tailles de secteur lues.
pub const SECTOR_SIZES: [usize; 2] = [512, 4096];

pub fn other(rank: u8) -> Guid {
    Guid([rank; 16])
}

/// Le disque d'essai de `gres-essai` (refuse toute lecture hors du disque,
/// compte les lectures, tombe en panne à la demande), vu comme un
/// [`SectorRead`]. Un nouveau type : la règle des implémentations
/// orphelines interdit d'implémenter le trait de `gres-gpt` sur le type de
/// `gres-essai` hors de l'une des deux.
pub struct Disk(pub MemDisk);

impl Disk {
    pub fn new(sector_size: usize, sectors: u64) -> Self {
        Self(MemDisk::new(sector_size, sectors))
    }

    /// Une image brute (fichier fait par un outil), découpée en secteurs.
    pub fn from_image(image: &[u8], sector_size: usize) -> Self {
        Self(MemDisk::from_image(image, sector_size))
    }
}

impl Deref for Disk {
    type Target = MemDisk;
    fn deref(&self) -> &MemDisk {
        &self.0
    }
}

impl DerefMut for Disk {
    fn deref_mut(&mut self) -> &mut MemDisk {
        &mut self.0
    }
}

impl SectorRead for Disk {
    type Error = Fault;

    fn sector_size(&self) -> usize {
        self.block_size
    }

    fn sector_count(&self) -> u64 {
        self.blocks
    }

    fn read_sectors(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Fault> {
        self.0.read(lba, buf)
    }
}

/// Une table GPT en mémoire : le secteur 1 et les entrées, posées au
/// secteur 2.
#[derive(Clone)]
pub struct Image {
    pub sector_size: usize,
    pub sectors: u64,
    pub header: Vec<u8>,
    pub entries: Vec<u8>,
}

impl Image {
    /// 128 entrées vides de 128 octets sur un disque de [`DISK`] secteurs.
    pub fn new(sector_size: usize) -> Self {
        Self::with_layout(sector_size, DISK, 128, 128)
    }

    /// Table de `count` entrées de `entry` octets, zone utilisable la plus
    /// large que la norme permet (entrées de secours comprises).
    pub fn with_layout(sector_size: usize, sectors: u64, count: u32, entry: u32) -> Self {
        let table_sectors = (count as u64 * entry as u64).div_ceil(sector_size as u64);
        let mut header = vec![0u8; sector_size];
        header[..8].copy_from_slice(b"EFI PART");
        header[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        header[12..16].copy_from_slice(&92u32.to_le_bytes());
        header[24..32].copy_from_slice(&1u64.to_le_bytes());
        header[32..40].copy_from_slice(&(sectors - 1).to_le_bytes());
        header[40..48].copy_from_slice(&(2 + table_sectors).to_le_bytes());
        header[48..56].copy_from_slice(&(sectors - 2 - table_sectors).to_le_bytes());
        header[56..72].copy_from_slice(&[0x42; 16]);
        header[72..80].copy_from_slice(&2u64.to_le_bytes());
        header[80..84].copy_from_slice(&count.to_le_bytes());
        header[84..88].copy_from_slice(&entry.to_le_bytes());
        let mut image = Self {
            sector_size,
            sectors,
            header,
            entries: vec![0u8; count as usize * entry as usize],
        };
        image.seal();
        image
    }

    pub fn entry_size(&self) -> usize {
        u32::from_le_bytes(self.header[84..88].try_into().unwrap()) as usize
    }

    pub fn first_usable(&self) -> u64 {
        u64::from_le_bytes(self.header[40..48].try_into().unwrap())
    }

    pub fn last_usable(&self) -> u64 {
        u64::from_le_bytes(self.header[48..56].try_into().unwrap())
    }

    /// Pose une entrée, sommes refaites.
    pub fn put(&mut self, rank: usize, kind: Guid, unique: Guid, first: u64, last: u64) {
        self.place(rank, kind, unique, first, last);
        self.seal();
    }

    /// Pose une entrée sans refaire les sommes ([`Self::seal`] ensuite).
    pub fn place(&mut self, rank: usize, kind: Guid, unique: Guid, first: u64, last: u64) {
        let size = self.entry_size();
        let entry = &mut self.entries[rank * size..][..128];
        entry[..16].copy_from_slice(&kind.0);
        entry[16..32].copy_from_slice(&unique.0);
        entry[32..40].copy_from_slice(&first.to_le_bytes());
        entry[40..48].copy_from_slice(&last.to_le_bytes());
    }

    /// Nomme une entrée (UTF-16, 36 unités au plus), sommes refaites.
    pub fn name(&mut self, rank: usize, units: &[u16]) {
        let size = self.entry_size();
        let name = &mut self.entries[rank * size + 56..][..72];
        name.fill(0);
        for (pair, unit) in name.chunks_exact_mut(2).zip(units) {
            pair.copy_from_slice(&unit.to_le_bytes());
        }
        self.seal();
    }

    /// Recalcule les deux sommes : la table falsifiée d'un attaquant les
    /// porte justes. Bornée : les essais abîment aussi les tailles.
    pub fn seal(&mut self) {
        let count = u32::from_le_bytes(self.header[80..84].try_into().unwrap()) as usize;
        let bytes = count
            .saturating_mul(self.entry_size())
            .min(self.entries.len());
        let sum = crc32(&self.entries[..bytes]);
        self.header[88..92].copy_from_slice(&sum.to_le_bytes());
        self.header[16..20].fill(0);
        let size = u32::from_le_bytes(self.header[12..16].try_into().unwrap()) as usize;
        let sum = crc32(&self.header[..size.min(self.sector_size)]);
        self.header[16..20].copy_from_slice(&sum.to_le_bytes());
    }

    /// Change des octets de l'en-tête, sommes refaites.
    pub fn set(&mut self, at: usize, bytes: &[u8]) {
        self.header[at..at + bytes.len()].copy_from_slice(bytes);
        self.seal();
    }

    pub fn disk(&self) -> Disk {
        let mut disk = Disk::new(self.sector_size, self.sectors);
        disk.put(1, &self.header);
        disk.put(2, &self.entries);
        disk
    }

    /// Les partitions lues par le disque, ou le refus.
    pub fn read(&self) -> Result<Vec<Partition>, Error> {
        let mut buffer = vec![0u8; TABLE_BYTES_MAX];
        match read(&mut self.disk(), &mut buffer) {
            Ok(table) => Ok(table.partitions().collect()),
            Err(ReadError::Gpt(error)) => Err(error),
            Err(ReadError::Device(failed)) => panic!("le disque d'essai a échoué : {failed:?}"),
        }
    }

    /// La partition d'essai cherchée par le disque.
    pub fn find(&self) -> Result<Partition, Error> {
        let mut buffer = vec![0u8; TABLE_BYTES_MAX];
        match read(&mut self.disk(), &mut buffer) {
            Ok(table) => table.find(KIND, UNIQUE),
            Err(ReadError::Gpt(error)) => Err(error),
            Err(ReadError::Device(failed)) => panic!("le disque d'essai a échoué : {failed:?}"),
        }
    }
}

/// Deux voisines de Linux et, entre elles, la partition d'essai.
pub fn sound(sector_size: usize) -> Image {
    let mut image = Image::new(sector_size);
    image.put(0, LINUX, other(1), 2048, 4095);
    image.put(1, KIND, UNIQUE, 4096, 8191);
    image.put(2, LINUX, other(2), 8192, 12287);
    image
}
