//! Le jeu joué sous Miri : de petites tables (quatre entrées), pour que
//! l'interprète parcoure tous les chemins du code — lecture par le disque
//! et par les octets, chaque refus, énumération, recherche, noms,
//! traduction d'adresse — en quelques secondes. Hors Miri, il tourne
//! aussi.

// Code d'essai : paniquer est sa façon d'échouer.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::cast_possible_truncation
)]

mod common;

use common::{DISK, Disk, Fault, Image, KIND, LINUX, SECTOR_SIZES, UNIQUE, campaign, other};
use gres_gpt::{Error, Guid, Header, ReadError, read};

/// Table de quatre entrées : la partition d'essai entre deux voisines.
fn small(size: usize) -> Image {
    let mut image = Image::with_layout(size, DISK, 4, 128);
    image.place(0, LINUX, other(1), 2048, 4095);
    image.place(1, KIND, UNIQUE, 4096, 8191);
    image.place(2, LINUX, other(2), 8192, 12287);
    image.seal();
    image
}

fn small_with(size: usize, rank: usize, kind: Guid, unique: Guid, first: u64, last: u64) -> Image {
    let mut image = small(size);
    image.place(rank, kind, unique, first, last);
    image.seal();
    image
}

#[test]
fn a_small_table_is_read_and_searched() {
    for size in SECTOR_SIZES {
        let mut disk = small(size).disk();
        let mut buffer = vec![0u8; size];
        let table = read(&mut disk, &mut buffer).unwrap();
        let spans: Vec<_> = table
            .partitions()
            .map(|p| (p.index, p.first, p.sectors))
            .collect();
        assert_eq!(spans, [(0, 2048, 2048), (1, 4096, 4096), (2, 8192, 4096)]);
        let found = table.find(KIND, UNIQUE).unwrap();
        assert_eq!((found.index, found.first, found.sectors), (1, 4096, 4096));
        assert_eq!(found.absolute(4095, 1), Some(8191));
        assert_eq!(found.absolute(4095, 2), None);
        assert_eq!(table.find(KIND, other(1)), Err(Error::Absent));
        assert_eq!(disk.reads, [(1, size), (2, size)]);
    }
}

#[test]
fn every_refusal_is_reached() {
    for size in SECTOR_SIZES {
        let good = small(size);
        let mut forged = good.clone();
        forged.set(0, b"EFI PARU");
        assert_eq!(forged.read(), Err(Error::Signature));
        let mut forged = good.clone();
        forged.header[40] ^= 1;
        assert_eq!(forged.read(), Err(Error::Header));
        let mut forged = good.clone();
        forged.set(24, &2u64.to_le_bytes());
        assert_eq!(forged.read(), Err(Error::Bounds));
        let mut forged = good.clone();
        forged.set(84, &136u32.to_le_bytes());
        assert_eq!(forged.read(), Err(Error::Layout));
        let mut forged = good.clone();
        forged.entries[0] ^= 1;
        assert_eq!(forged.read(), Err(Error::Table));
        let forged = small_with(size, 3, LINUX, other(3), 13000, 12999);
        assert_eq!(forged.read(), Err(Error::Entry));
        let forged = small_with(size, 3, LINUX, other(3), 12287, 12300);
        assert_eq!(forged.read(), Err(Error::Overlap));
        let forged = small_with(size, 3, KIND, UNIQUE, 12288, 12300);
        assert_eq!(forged.find(), Err(Error::Ambiguous));
        // Un tampon trop petit, un secteur d'une autre taille.
        let mut buffer = vec![0u8; size - 1];
        assert_eq!(
            read(&mut good.disk(), &mut buffer).err(),
            Some(ReadError::Gpt(Error::Short))
        );
        assert_eq!(
            Header::parse(&good.header[..256], DISK),
            Err(Error::SectorSize)
        );
        // Le disque qui échoue.
        let mut disk = good.disk();
        disk.fail_block = Some(2);
        let mut buffer = vec![0u8; size];
        assert_eq!(
            read(&mut disk, &mut buffer).err(),
            Some(ReadError::Device(Fault { call: 1, block: 2 }))
        );
        // Un disque d'un secteur n'est pas lu.
        let mut disk = Disk::new(size, 1);
        assert_eq!(
            read(&mut disk, &mut buffer).err(),
            Some(ReadError::Gpt(Error::Bounds))
        );
    }
}

#[test]
fn names_are_read() {
    let mut image = small(512);
    let name: Vec<u16> = "galet 🪨".encode_utf16().collect();
    image.name(1, &name);
    let found = image.find().unwrap();
    assert_eq!(found.name(), name.as_slice());
}

#[test]
fn fuzz_small_tables_never_panic_nor_lie() {
    campaign("gpt-petites", 1600, |rng| {
        let size = if rng.chance(1, 2) { 512 } else { 4096 };
        let mut image = small(size);
        for _ in 0..rng.index(3) {
            let first = rng.below(DISK + 40);
            let last = first.saturating_add(rng.below(5000));
            let kind = if rng.chance(1, 2) { KIND } else { LINUX };
            image.place(rng.index(4), kind, UNIQUE, first, last);
        }
        if rng.chance(1, 3) {
            let at = rng.index(92);
            image.header[at] ^= 1 << rng.below(8);
        }
        image.seal();
        let mut disk = image.disk();
        let mut buffer = vec![0u8; size];
        // Le disque d'essai panique à toute lecture hors de lui.
        if let Ok(table) = read(&mut disk, &mut buffer) {
            let (low, high) = table.header().usable();
            let parts: Vec<_> = table.partitions().collect();
            for (i, a) in parts.iter().enumerate() {
                assert!(a.first >= low && a.first + a.sectors - 1 <= high);
                for b in &parts[i + 1..] {
                    assert!(a.first + a.sectors <= b.first || b.first + b.sectors <= a.first);
                }
            }
        }
    });
}
