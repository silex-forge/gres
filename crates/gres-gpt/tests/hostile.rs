//! Campagnes de cas hostiles, déterministes : quoi que porte le disque,
//! rien ne panique, rien n'est lu hors du disque, et ce qui est rendu
//! tient ses promesses.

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

use common::{DISK, Image, KIND, LINUX, Rng, UNIQUE, campaign, other, sound};
use gres_gpt::{Error, Header, Partition, ReadError, TABLE_BYTES_MAX, read};

fn sector_size(rng: &mut Rng) -> usize {
    if rng.chance(1, 2) { 512 } else { 4096 }
}

/// Rang, type, identifiant, premier et dernier secteurs d'une entrée.
type RawEntry = (usize, [u8; 16], [u8; 16], u64, u64);

/// Les entrées non vides de la table d'essai, lues à la main.
fn raw_entries(image: &Image, header: &Header) -> Vec<RawEntry> {
    let size = image.entry_size();
    image.entries[..header.table_bytes()]
        .chunks_exact(size)
        .enumerate()
        .filter(|(_, e)| e[..16] != [0; 16])
        .map(|(rank, e)| {
            (
                rank,
                e[..16].try_into().unwrap(),
                e[16..32].try_into().unwrap(),
                u64::from_le_bytes(e[32..40].try_into().unwrap()),
                u64::from_le_bytes(e[40..48].try_into().unwrap()),
            )
        })
        .collect()
}

#[test]
fn fuzz_whatever_the_entries_what_is_read_is_sound() {
    campaign("gpt-entrees", 3000, |rng| {
        let size = sector_size(rng);
        let mut image = sound(size);
        // Des entrées au hasard, sommes refaites : ce qu'un attaquant peut
        // écrire.
        for _ in 0..rng.index(6) {
            let rank = rng.index(8);
            let first = rng.below(DISK + 40);
            let last = if rng.chance(1, 8) {
                rng.next_u64()
            } else {
                first.saturating_add(rng.below(3000))
            };
            let kind = if rng.chance(1, 3) { KIND } else { LINUX };
            let unique = if rng.chance(1, 3) {
                UNIQUE
            } else {
                other(rng.byte() | 1)
            };
            image.put(rank, kind, unique, first, last);
        }
        if rng.chance(1, 4) {
            let at = rng.index(92);
            image.header[at] ^= 1 << rng.below(8);
            if rng.chance(1, 2) {
                image.seal();
            }
        }
        if rng.chance(1, 8) {
            let at = rng.index(image.entries.len());
            image.entries[at] ^= 1 << rng.below(8);
        }
        let Ok(parts) = image.read() else {
            assert!(image.find().is_err());
            return;
        };
        // Lue : chaque entrée non vide est rendue, à son rang, dans la
        // zone utilisable, et aucune ne touche une autre.
        let header = Header::parse(&image.header, DISK).unwrap();
        let (low, high) = header.usable();
        let raw = raw_entries(&image, &header);
        assert_eq!(parts.len(), raw.len());
        for (p, (rank, kind, unique, first, last)) in parts.iter().zip(&raw) {
            assert_eq!(p.index as usize, *rank);
            assert_eq!((p.kind.0, p.unique.0), (*kind, *unique));
            assert_eq!((p.first, p.first + p.sectors - 1), (*first, *last));
            assert!(p.sectors >= 1 && p.first >= low && p.first + p.sectors - 1 <= high);
        }
        for (i, a) in parts.iter().enumerate() {
            for b in &parts[i + 1..] {
                assert!(
                    a.first + a.sectors <= b.first || b.first + b.sectors <= a.first,
                    "{a:?} {b:?}"
                );
            }
        }
        // Cherchée : trouvée si et seulement si elle y est une fois.
        let same: Vec<&Partition> = parts
            .iter()
            .filter(|p| p.kind == KIND && p.unique == UNIQUE)
            .collect();
        match same.len() {
            0 => assert_eq!(image.find(), Err(Error::Absent)),
            1 => assert_eq!(image.find(), Ok(*same[0])),
            _ => assert_eq!(image.find(), Err(Error::Ambiguous)),
        }
    });
}

#[test]
fn fuzz_whatever_the_header_nothing_is_read_off_the_disk() {
    campaign("gpt-en-tete", 3000, |rng| {
        let size = sector_size(rng);
        let mut image = sound(size);
        // Champs de l'en-tête remplacés, somme refaite : seules les bornes
        // peuvent refuser.
        for _ in 0..1 + rng.index(3) {
            let (at, len) = [
                (12, 4),
                (24, 8),
                (40, 8),
                (48, 8),
                (72, 8),
                (80, 4),
                (84, 4),
            ][rng.index(7)];
            let value = match rng.index(4) {
                0 => rng.next_u64(),
                1 => rng.below(64),
                2 => DISK - rng.below(64),
                _ => [128, 256, 512, 1024][rng.index(4)],
            };
            image.header[at..at + len].copy_from_slice(&value.to_le_bytes()[..len]);
        }
        image.seal();
        let disk_sectors = if rng.chance(1, 4) {
            rng.below(DISK + 64)
        } else {
            DISK
        };
        let mut disk = image.disk();
        disk.blocks = disk_sectors;
        let mut buffer = vec![0u8; TABLE_BYTES_MAX];
        // Le disque d'essai panique à toute lecture hors de lui.
        let verdict = read(&mut disk, &mut buffer);
        if let Ok(table) = verdict {
            let header = table.header();
            let (low, high) = header.usable();
            let table_end =
                header.entries_lba() + (header.table_bytes() as u64).div_ceil(size as u64);
            assert!(header.entries_lba() >= 2 && table_end <= low);
            assert!(low <= high && high < disk_sectors);
            for p in table.partitions() {
                assert!(p.first >= low && p.first + p.sectors - 1 <= high);
            }
        }
        // Jamais plus de deux lectures.
        assert!(disk.reads.len() <= 2);
    });
}

#[test]
fn fuzz_random_bytes_never_panic() {
    campaign("gpt-octets", 3000, |rng| {
        let size = match rng.index(3) {
            0 => 512,
            1 => 4096,
            _ => rng.index(5000),
        };
        let mut block = vec![0u8; size];
        rng.fill(&mut block);
        if rng.chance(1, 2) && block.len() >= 12 {
            block[..8].copy_from_slice(b"EFI PART");
            block[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        }
        if rng.chance(1, 2) && block.len() >= 92 {
            let header = (92 + rng.index(block.len() - 91)) as u32;
            block[12..16].copy_from_slice(&header.to_le_bytes());
            block[16..20].fill(0);
            let sum = gres_crc32::crc32(&block[..header as usize]);
            block[16..20].copy_from_slice(&sum.to_le_bytes());
        }
        let mut entries = vec![0u8; rng.index(TABLE_BYTES_MAX + 1)];
        rng.fill(&mut entries);
        if let Ok(header) = Header::parse(&block, rng.next_u64())
            && let Ok(table) = header.table(&entries)
        {
            let _ = table.find(KIND, UNIQUE);
            let _ = table.partitions().count();
        }
    });
}

#[test]
fn fuzz_a_translated_address_never_leaves_the_partition() {
    campaign("gpt-adresse", 20000, |rng| {
        let partition = Partition {
            index: 0,
            kind: KIND,
            unique: UNIQUE,
            first: if rng.chance(1, 4) {
                rng.next_u64()
            } else {
                rng.below(1 << 40)
            },
            sectors: 1 + rng.below(1 << 30),
            name: [0; 36],
        };
        let lba = match rng.index(3) {
            0 => rng.below(partition.sectors + 3),
            1 => partition.sectors - 1 - rng.below(partition.sectors.min(3)),
            _ => rng.next_u64(),
        };
        let count = if rng.chance(1, 6) {
            rng.next_u64()
        } else {
            rng.below(70000)
        };
        let inside = count > 0
            && lba
                .checked_add(count)
                .is_some_and(|end| end <= partition.sectors)
            && partition.first.checked_add(lba).is_some();
        match partition.absolute(lba, count) {
            None => assert!(!inside, "{partition:?} {lba} {count}"),
            Some(start) => {
                assert!(inside);
                // Du premier au dernier secteur, dans la partition, sans
                // qu'aucun calcul ne déborde.
                assert_eq!(start - partition.first, lba);
                let last = start.checked_add(count - 1);
                if partition.first.checked_add(partition.sectors - 1).is_some() {
                    assert!(last.unwrap() - partition.first < partition.sectors);
                }
            }
        }
    });
}

#[test]
fn a_device_error_is_never_mistaken_for_a_table() {
    campaign("gpt-panne", 300, |rng| {
        let size = sector_size(rng);
        let mut disk = sound(size).disk();
        let bad = rng.below(2 + 16384 / size as u64);
        disk.fail_block = Some(bad);
        let mut buffer = vec![0u8; TABLE_BYTES_MAX];
        let verdict = read(&mut disk, &mut buffer);
        if bad == 0 {
            assert!(verdict.is_ok());
        } else {
            // L'en-tête au premier appel, les entrées (dès le secteur 2)
            // au second.
            let fault = if bad == 1 {
                common::Fault { call: 0, block: 1 }
            } else {
                common::Fault { call: 1, block: 2 }
            };
            assert_eq!(verdict.err(), Some(ReadError::Device(fault)));
        }
    });
}
