//! Outils communs des essais : disque en mémoire qui surveille ses
//! lectures, table GPT fabriquée champ par champ, campagnes déterministes.

// Chaque fichier d'essai ne prend pas tout.
#![allow(dead_code)]

use std::collections::BTreeMap;

use gres_crc32::crc32;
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

/// Le périphérique a échoué (au secteur dit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failed(pub u64);

/// Disque en mémoire : les secteurs écrits, des zéros ailleurs. Il
/// **refuse** toute lecture hors du disque annoncé (l'essai panique) et
/// garde la liste des lectures.
pub struct Disk {
    pub sector_size: usize,
    pub sectors: u64,
    pub content: BTreeMap<u64, Vec<u8>>,
    pub fail_at: Option<u64>,
    pub reads: Vec<(u64, usize)>,
}

impl Disk {
    pub fn new(sector_size: usize, sectors: u64) -> Self {
        Self {
            sector_size,
            sectors,
            content: BTreeMap::new(),
            fail_at: None,
            reads: Vec::new(),
        }
    }

    /// Une image brute (fichier fait par un outil), découpée en secteurs.
    pub fn from_image(image: &[u8], sector_size: usize) -> Self {
        let mut disk = Self::new(sector_size, (image.len() / sector_size) as u64);
        disk.write(0, image);
        disk
    }

    /// Écrit `bytes` à partir du secteur `lba`, complété de zéros.
    pub fn write(&mut self, lba: u64, bytes: &[u8]) {
        for (i, chunk) in bytes.chunks(self.sector_size).enumerate() {
            let mut sector = vec![0u8; self.sector_size];
            sector[..chunk.len()].copy_from_slice(chunk);
            if sector.iter().any(|&b| b != 0) {
                self.content.insert(lba + i as u64, sector);
            } else {
                self.content.remove(&(lba + i as u64));
            }
        }
    }
}

impl SectorRead for Disk {
    type Error = Failed;

    fn sector_size(&self) -> usize {
        self.sector_size
    }

    fn sector_count(&self) -> u64 {
        self.sectors
    }

    fn read_sectors(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Failed> {
        assert!(
            !buf.is_empty() && buf.len().is_multiple_of(self.sector_size),
            "lecture de {} octets, pas des secteurs entiers",
            buf.len()
        );
        let count = (buf.len() / self.sector_size) as u64;
        assert!(
            lba.checked_add(count)
                .is_some_and(|end| end <= self.sectors),
            "lecture hors du disque : {count} secteurs au secteur {lba}, disque de {}",
            self.sectors
        );
        self.reads.push((lba, buf.len()));
        if let Some(bad) = self.fail_at
            && (lba..lba + count).contains(&bad)
        {
            return Err(Failed(bad));
        }
        for (i, sector) in buf.chunks_mut(self.sector_size).enumerate() {
            match self.content.get(&(lba + i as u64)) {
                Some(data) => sector.copy_from_slice(data),
                None => sector.fill(0),
            }
        }
        Ok(())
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
        disk.write(1, &self.header);
        disk.write(2, &self.entries);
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

/// Générateur déterministe (xorshift64*).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Un nombre dans `0..bound` (`bound` > 0).
    pub fn below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }

    pub fn index(&mut self, bound: usize) -> usize {
        self.below(bound as u64) as usize
    }

    /// Vrai `n` fois sur `d`.
    pub fn chance(&mut self, n: u64, d: u64) -> bool {
        self.below(d) < n
    }

    pub fn byte(&mut self) -> u8 {
        self.next_u64() as u8
    }

    pub fn fill(&mut self, bytes: &mut [u8]) {
        for byte in bytes {
            *byte = self.byte();
        }
    }
}

/// Joue `cases` cas (bien moins sous Miri ; `GRES_CASES` pour en jouer
/// plus) ; un cas qui échoue dit sa graine.
pub fn campaign(name: &str, cases: u64, mut case: impl FnMut(&mut Rng)) {
    let cases = if cfg!(miri) {
        cases.div_ceil(200).min(8)
    } else {
        std::env::var("GRES_CASES")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(cases)
    };
    for seed in 0..cases {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            case(&mut Rng::new(seed));
        }));
        if let Err(cause) = result {
            eprintln!("campagne {name} : échec au cas de graine {seed}");
            std::panic::resume_unwind(cause);
        }
    }
}
