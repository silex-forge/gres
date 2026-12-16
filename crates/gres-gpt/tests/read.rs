//! La lecture par le disque : ce qui est lu, une fois, jamais hors du
//! disque, dans le tampon de l'appelant ; un disque qui échoue ou qui ment
//! sur lui-même.

// Tables de 16 Kio : leurs sommes, bit à bit, prennent des minutes sous
// Miri. Sous Miri jouent `tests/miri.rs` (petites tables) ; ici, tout le
// reste, hors Miri.
#![cfg(not(miri))]
// Code d'essai : paniquer est sa façon d'échouer.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::cast_possible_truncation
)]

mod common;

use common::{DISK, Disk, Fault, Image, KIND, SECTOR_SIZES, UNIQUE, sound};
use gres_gpt::{Error, ReadError, TABLE_BYTES_MAX, read};

#[test]
fn the_header_then_the_entries_are_read_once_each() {
    for size in SECTOR_SIZES {
        let mut disk = sound(size).disk();
        let mut buffer = vec![0u8; TABLE_BYTES_MAX];
        let table = read(&mut disk, &mut buffer).unwrap();
        assert_eq!(table.find(KIND, UNIQUE).unwrap().first, 4096);
        // Le secteur 1, puis les 16 Kio d'entrées, pas un octet de plus.
        assert_eq!(disk.reads, [(1, size), (2, 16384)]);
    }
}

#[test]
fn a_short_table_is_read_to_the_end_of_its_last_sector() {
    for size in SECTOR_SIZES {
        // Trois entrées : 384 octets, un secteur.
        let mut image = Image::with_layout(size, DISK, 3, 128);
        let first = image.first_usable();
        image.put(2, KIND, UNIQUE, first, first);
        let mut disk = image.disk();
        // Le tampon le plus petit qui convienne : un secteur.
        let mut buffer = vec![0u8; size];
        let table = read(&mut disk, &mut buffer).unwrap();
        assert_eq!(table.find(KIND, UNIQUE).unwrap().index, 2);
        assert_eq!(disk.reads, [(1, size), (2, size)]);
    }
}

#[test]
fn a_buffer_too_small_is_said_before_any_wrong_read() {
    for size in SECTOR_SIZES {
        let mut disk = sound(size).disk();
        // Moins d'un secteur : rien n'est lu.
        let mut buffer = vec![0u8; size - 1];
        assert_eq!(
            read(&mut disk, &mut buffer).err(),
            Some(ReadError::Gpt(Error::Short))
        );
        assert!(disk.reads.is_empty());
        // Un secteur, mais moins que la table : l'en-tête seul est lu.
        let mut buffer = vec![0u8; 16384 - 1];
        assert_eq!(
            read(&mut disk, &mut buffer).err(),
            Some(ReadError::Gpt(Error::Short))
        );
        assert_eq!(disk.reads, [(1, size)]);
        // Exactement la table : lue.
        let mut buffer = vec![0u8; 16384];
        assert!(read(&mut disk, &mut buffer).is_ok());
    }
}

#[test]
fn a_failing_disk_is_reported_with_its_own_error() {
    for size in SECTOR_SIZES {
        let mut buffer = vec![0u8; TABLE_BYTES_MAX];
        let mut disk = sound(size).disk();
        disk.fail_block = Some(1);
        assert_eq!(
            read(&mut disk, &mut buffer).err(),
            Some(ReadError::Device(Fault { call: 0, block: 1 }))
        );
        // Le dernier secteur des entrées.
        let mut disk = sound(size).disk();
        let last = 2 + 16384 / size as u64 - 1;
        disk.fail_block = Some(last);
        assert_eq!(
            read(&mut disk, &mut buffer).err(),
            Some(ReadError::Device(Fault { call: 1, block: 2 }))
        );
        // La deuxième demande, quelle qu'elle soit, échoue : c'est celle
        // des entrées.
        let mut disk = sound(size).disk();
        disk.fail_call = Some(1);
        assert_eq!(
            read(&mut disk, &mut buffer).err(),
            Some(ReadError::Device(Fault { call: 1, block: 2 }))
        );
        assert_eq!(disk.calls, 2);
    }
}

#[test]
fn a_disk_too_small_for_a_table_is_not_read() {
    for size in SECTOR_SIZES {
        for sectors in [0u64, 1] {
            let mut disk = Disk::new(size, sectors);
            let mut buffer = vec![0u8; TABLE_BYTES_MAX];
            assert_eq!(
                read(&mut disk, &mut buffer).err(),
                Some(ReadError::Gpt(Error::Bounds))
            );
            assert!(disk.reads.is_empty());
        }
        // Deux secteurs : l'en-tête se lit, la table ne tient pas.
        let image = sound(size);
        let mut disk = Disk::new(size, 2);
        disk.put(1, &image.header);
        let mut buffer = vec![0u8; TABLE_BYTES_MAX];
        assert_eq!(
            read(&mut disk, &mut buffer).err(),
            Some(ReadError::Gpt(Error::Bounds))
        );
        assert_eq!(disk.reads, [(1, size)]);
    }
}

#[test]
fn a_disk_that_lies_about_its_sector_size_is_refused() {
    for size in [0usize, 1, 256, 520, 1024, 2048, 8192, usize::MAX] {
        let mut disk = Disk::new(size.max(1), DISK);
        disk.block_size = size;
        let mut buffer = vec![0u8; TABLE_BYTES_MAX];
        assert_eq!(
            read(&mut disk, &mut buffer).err(),
            Some(ReadError::Gpt(Error::SectorSize)),
            "{size}"
        );
        assert!(disk.reads.is_empty());
    }
}

#[test]
fn a_disk_that_says_it_is_shorter_than_its_table_is_refused() {
    for size in SECTOR_SIZES {
        let image = sound(size);
        let mut disk = image.disk();
        disk.blocks = image.last_usable();
        let mut buffer = vec![0u8; TABLE_BYTES_MAX];
        assert_eq!(
            read(&mut disk, &mut buffer).err(),
            Some(ReadError::Gpt(Error::Bounds))
        );
    }
}

#[test]
fn a_table_error_converts_into_a_read_error() {
    let error: ReadError<Fault> = Error::Overlap.into();
    assert_eq!(error, ReadError::Gpt(Error::Overlap));
}

#[test]
fn the_entries_are_read_where_the_header_says() {
    for size in SECTOR_SIZES {
        // Entrées au secteur 40, zone utilisable juste après.
        let mut image = sound(size);
        let after = 40 + 16384 / size as u64;
        image.header[72..80].copy_from_slice(&40u64.to_le_bytes());
        image.header[40..48].copy_from_slice(&after.to_le_bytes());
        image.seal();
        let mut disk = Disk::new(size, DISK);
        disk.put(1, &image.header);
        disk.put(40, &image.entries);
        let mut buffer = vec![0u8; TABLE_BYTES_MAX];
        let table = read(&mut disk, &mut buffer).unwrap();
        assert_eq!(table.header().entries_lba(), 40);
        assert_eq!(table.partitions().count(), 3);
        assert_eq!(disk.reads, [(1, size), (40, 16384)]);
    }
}
