//! La table lue comme une donnée hostile (essais repris de Quartz, joués
//! pour des secteurs de 512 et de 4 096 octets) : une table saine rend ses
//! partitions, toute table douteuse ne rend rien.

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

use common::{DISK, Image, KIND, LINUX, SECTOR_SIZES, UNIQUE, other, sound};
use gres_gpt::{
    ENTRY_BYTES_MAX, Error, Guid, Header, LINUX_FILESYSTEM, MAX_ENTRIES, Partition, TABLE_BYTES_MAX,
};

/// Premier et dernier secteurs utilisables de la table d'essai.
fn usable(sector_size: usize) -> (u64, u64) {
    let table = (16384 / sector_size) as u64;
    (2 + table, DISK - 2 - table)
}

#[test]
fn an_identifier_is_stored_with_its_first_three_groups_reversed() {
    assert_eq!(
        KIND.0,
        [
            0x1F, 0xB3, 0x0F, 0x8E, 0xCD, 0x03, 0xC8, 0x42, 0xB7, 0xE6, 0x42, 0x0B, 0x8F, 0x9D,
            0xD8, 0x80
        ]
    );
    assert_eq!(
        LINUX_FILESYSTEM.0,
        [
            0xAF, 0x3D, 0xC6, 0x0F, 0x83, 0x84, 0x72, 0x47, 0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47,
            0x7D, 0xE4
        ]
    );
}

#[test]
fn the_limits_are_those_of_the_standard_tools() {
    assert_eq!(MAX_ENTRIES, 128);
    assert_eq!(ENTRY_BYTES_MAX, 512);
    assert_eq!(TABLE_BYTES_MAX, 128 * 512);
}

#[test]
fn the_partitions_are_read_in_table_order() {
    for size in SECTOR_SIZES {
        let parts = sound(size).read().unwrap();
        assert_eq!(parts.len(), 3);
        let spans: Vec<_> = parts
            .iter()
            .map(|p| (p.index, p.first, p.sectors))
            .collect();
        assert_eq!(spans, [(0, 2048, 2048), (1, 4096, 4096), (2, 8192, 4096)]);
        assert_eq!((parts[0].kind, parts[0].unique), (LINUX, other(1)));
        assert_eq!((parts[1].kind, parts[1].unique), (KIND, UNIQUE));
        assert_eq!((parts[2].kind, parts[2].unique), (LINUX, other(2)));
    }
}

#[test]
fn the_header_says_where_the_entries_are() {
    for size in SECTOR_SIZES {
        let image = sound(size);
        let header = Header::parse(&image.header, DISK).unwrap();
        assert_eq!(header.sector_size(), size);
        assert_eq!(header.entries_lba(), 2);
        assert_eq!(header.table_bytes(), 128 * 128);
        assert_eq!(header.usable(), usable(size));
        let table = header.table(&image.entries).unwrap();
        assert_eq!(table.header(), &header);
        assert_eq!(table.partitions().count(), 3);
    }
}

#[test]
fn the_partition_is_found_between_its_neighbours() {
    for size in SECTOR_SIZES {
        let found = sound(size).find().unwrap();
        assert_eq!((found.index, found.first, found.sectors), (1, 4096, 4096));
        assert_eq!((found.kind, found.unique), (KIND, UNIQUE));
    }
}

#[test]
fn the_type_and_the_identifier_must_both_match() {
    for size in SECTOR_SIZES {
        let mut image = sound(size);
        image.put(1, LINUX, UNIQUE, 4096, 8191);
        assert_eq!(image.find(), Err(Error::Absent));
        let mut image = sound(size);
        image.put(1, KIND, other(9), 4096, 8191);
        assert_eq!(image.find(), Err(Error::Absent));
        assert_eq!(Image::new(size).find(), Err(Error::Absent));
        // La même deux fois, ailleurs sur le disque : laquelle croire ?
        let mut image = sound(size);
        image.put(3, KIND, UNIQUE, 12288, 12543);
        assert_eq!(image.find(), Err(Error::Ambiguous));
        // Trois fois aussi.
        image.put(4, KIND, UNIQUE, 12544, 12599);
        assert_eq!(image.find(), Err(Error::Ambiguous));
    }
}

#[test]
fn empty_entries_are_skipped_whatever_they_carry() {
    for size in SECTOR_SIZES {
        // Type nul : l'entrée est vide, même si ses bornes sont absurdes
        // ou chevauchent une partition.
        let mut image = sound(size);
        image.put(5, Guid([0; 16]), UNIQUE, 9000, 3);
        image.put(6, Guid([0; 16]), other(4), 4096, 4096);
        let parts = image.read().unwrap();
        assert_eq!(parts.len(), 3);
        // La première vidée : les rangs des autres restent les leurs.
        let mut image = sound(size);
        image.put(0, Guid([0; 16]), other(1), 2048, 4095);
        let ranks: Vec<_> = image.read().unwrap().iter().map(|p| p.index).collect();
        assert_eq!(ranks, [1, 2]);
        // Une table vide se lit : aucune partition.
        assert_eq!(Image::new(size).read().unwrap(), []);
    }
}

#[test]
fn a_partition_that_overlaps_another_spoils_the_whole_table() {
    for size in SECTOR_SIZES {
        let overlaps = [
            // La partition d'essai déborde d'un secteur sur la suivante.
            (4096, 8192),
            // Elle commence un secteur trop tôt, sur la précédente.
            (4095, 8191),
            // Son dernier secteur est le premier de la précédente.
            (1000, 2048),
            // Elle contient une voisine, ou y est contenue.
            (2048, 12287),
            (3000, 3000),
        ];
        for (first, last) in overlaps {
            let mut image = sound(size);
            image.put(1, KIND, UNIQUE, first, last);
            assert_eq!(image.find(), Err(Error::Overlap), "{first} {last}");
            assert_eq!(image.read(), Err(Error::Overlap), "{first} {last}");
        }
        // Deux voisines qui se chevauchent entre elles : la table ment, la
        // partition d'essai n'est pas crue non plus.
        let mut image = sound(size);
        image.put(3, LINUX, other(3), 12287, 12400);
        assert_eq!(image.find(), Err(Error::Overlap));
        // Les deux dernières entrées de la table, loin des autres.
        let mut image = sound(size);
        image.put(126, LINUX, other(5), 13000, 13100);
        image.put(127, LINUX, other(6), 13100, 13200);
        assert_eq!(image.find(), Err(Error::Overlap));
        // Bord à bord, rien ne se touche.
        let mut image = sound(size);
        image.put(126, LINUX, other(5), 13000, 13100);
        image.put(127, LINUX, other(6), 13101, 13200);
        assert!(image.find().is_ok());
    }
}

#[test]
fn an_entry_outside_the_usable_area_or_upside_down_is_refused() {
    for size in SECTOR_SIZES {
        let (first_usable, last_usable) = usable(size);
        for (first, last) in [
            (8191, 4096),
            (first_usable - 1, 100),
            (16000, last_usable + 1),
            (4096, u64::MAX),
            (u64::MAX, u64::MAX),
        ] {
            let mut image = sound(size);
            image.put(1, KIND, UNIQUE, first, last);
            assert_eq!(image.find(), Err(Error::Entry), "{first} {last}");
            assert_eq!(image.read(), Err(Error::Entry), "{first} {last}");
        }
        // Une voisine mal formée suffit, la première ou la dernière.
        let mut image = sound(size);
        image.put(127, LINUX, other(5), 13000, 12999);
        assert_eq!(image.find(), Err(Error::Entry));
        let mut image = sound(size);
        image.put(0, LINUX, other(1), 3000, 2999);
        assert_eq!(image.find(), Err(Error::Entry));
        // Les secteurs extrêmes de la zone utilisable sont permis, et une
        // partition d'un secteur.
        let mut image = Image::new(size);
        image.put(0, KIND, UNIQUE, first_usable, last_usable);
        let found = image.find().unwrap();
        assert_eq!(
            (found.first, found.sectors),
            (first_usable, last_usable - first_usable + 1)
        );
        let mut image = Image::new(size);
        image.put(0, KIND, UNIQUE, last_usable, last_usable);
        assert_eq!(image.find().unwrap().sectors, 1);
    }
}

#[test]
fn a_header_that_is_not_one_is_refused() {
    for size in SECTOR_SIZES {
        let image = sound(size);
        let mut forged = image.clone();
        forged.set(0, b"EFI PARU");
        assert_eq!(forged.find(), Err(Error::Signature));
        let mut forged = image.clone();
        forged.set(8, &0x0002_0000u32.to_le_bytes());
        assert_eq!(forged.find(), Err(Error::Signature));
        let mut forged = image.clone();
        forged.set(8, &0x0001_0001u32.to_le_bytes());
        assert_eq!(forged.find(), Err(Error::Signature));
        // Taille d'en-tête trop courte, ou plus longue que le secteur.
        for header in [0u32, 91, size as u32 + 1, u32::MAX] {
            let mut forged = image.clone();
            forged.set(12, &header.to_le_bytes());
            assert_eq!(forged.find(), Err(Error::Header), "{header}");
        }
        // Un octet changé sans refaire la somme, partout dans les 92.
        for at in [8usize, 16, 20, 24, 40, 56, 72, 80, 84, 88, 91] {
            let mut forged = image.clone();
            forged.header[at] ^= 0x10;
            let verdict = forged.find();
            // La signature est lue avant la somme.
            let expected = if at < 12 {
                Error::Signature
            } else {
                Error::Header
            };
            assert_eq!(verdict, Err(expected), "octet {at}");
        }
        // Une taille d'en-tête plus grande que 92 est couverte par la
        // somme, jusqu'au secteur entier.
        for header in [96u32, 200, size as u32] {
            let mut longer = image.clone();
            longer.set(12, &header.to_le_bytes());
            assert!(longer.find().is_ok(), "{header}");
            longer.header[header as usize - 1] ^= 1;
            assert_eq!(longer.find(), Err(Error::Header), "{header}");
        }
        // Les octets au-delà de la taille annoncée ne comptent pas.
        let mut beyond = image.clone();
        beyond.header[92] ^= 1;
        assert!(beyond.find().is_ok());
    }
}

#[test]
fn only_sectors_of_512_or_4096_bytes_are_read() {
    let image = sound(512);
    for size in [0usize, 91, 92, 256, 511, 513, 1024, 2048, 8192] {
        let mut block = image.header.clone();
        block.resize(size, 0);
        assert_eq!(
            Header::parse(&block, DISK),
            Err(Error::SectorSize),
            "{size}"
        );
    }
}

#[test]
fn bounds_that_do_not_fit_the_disk_are_refused() {
    for size in SECTOR_SIZES {
        let (first_usable, last_usable) = usable(size);
        let cases: [(usize, u64); 9] = [
            // L'en-tête se dit ailleurs qu'au secteur 1.
            (24, 2),
            (24, 0),
            // Zone utilisable à l'envers, ou au-delà du disque.
            (40, last_usable + 1),
            (48, DISK),
            (48, u64::MAX),
            // Entrées sur l'en-tête, dans la zone utilisable, ou au bout du
            // monde.
            (72, 1),
            (72, 3),
            (72, u64::MAX),
            // Zone utilisable qui commence sur les entrées.
            (40, first_usable - 1),
        ];
        for (at, value) in cases {
            let mut forged = sound(size);
            forged.set(at, &value.to_le_bytes());
            assert_eq!(forged.find(), Err(Error::Bounds), "{size} : {at} {value}");
        }
        // Le même disque annoncé plus court : la zone utilisable finit sur
        // son dernier secteur au plus.
        let header = &sound(size).header;
        assert_eq!(Header::parse(header, last_usable), Err(Error::Bounds));
        assert!(Header::parse(header, last_usable + 1).is_ok());
        // Un disque dont la taille en octets ne tient pas sur 64 bits.
        let huge = u64::MAX / size as u64 + 1;
        let mut far = sound(size);
        far.set(48, &(huge - 1).to_le_bytes());
        assert_eq!(Header::parse(&far.header, huge), Err(Error::Bounds));
        assert!(Header::parse(&far.header, huge - 1).is_err());
        let last = u64::MAX / size as u64;
        far.set(48, &(last - 1).to_le_bytes());
        assert!(Header::parse(&far.header, last).is_ok());
    }
}

#[test]
fn a_layout_the_crate_does_not_read_is_refused() {
    for size in SECTOR_SIZES {
        for count in [0u32, 129, u32::MAX] {
            let mut forged = sound(size);
            forged.set(80, &count.to_le_bytes());
            assert_eq!(forged.find(), Err(Error::Layout), "{count}");
        }
        for entry in [0u32, 64, 127, 136, 192, 384, 520, 1024, u32::MAX] {
            let mut forged = sound(size);
            forged.set(84, &entry.to_le_bytes());
            assert_eq!(forged.find(), Err(Error::Layout), "{entry}");
        }
        // Moins d'entrées : la somme ne couvre qu'elles, et celles qui
        // suivent ne comptent pas.
        let mut fewer = sound(size);
        fewer.put(3, KIND, UNIQUE, 12288, 12543);
        fewer.set(80, &3u32.to_le_bytes());
        assert_eq!(fewer.find().unwrap().first, 4096);
        // Une seule entrée.
        let mut one = Image::with_layout(size, DISK, 1, 128);
        one.put(0, KIND, UNIQUE, 100, 200);
        assert_eq!(one.read().unwrap().len(), 1);
    }
}

#[test]
fn entries_of_256_and_512_bytes_are_read() {
    for size in SECTOR_SIZES {
        for entry in [256u32, 512] {
            for count in [128u32, 3, 1] {
                let mut image = Image::with_layout(size, DISK, count, entry);
                let first = image.first_usable();
                image.put(0, KIND, UNIQUE, first, first + 9);
                if count > 1 {
                    image.put(1, LINUX, other(1), first + 10, first + 19);
                    // La fin d'une entrée longue est sommée, pas lue.
                    image.entries[entry as usize - 1] = 0xAA;
                    image.seal();
                }
                let parts = image.read().unwrap();
                assert_eq!(parts.len(), if count > 1 { 2 } else { 1 });
                assert_eq!((parts[0].first, parts[0].sectors), (first, 10));
                if count > 1 {
                    assert_eq!((parts[1].index, parts[1].first), (1, first + 10));
                    // La somme couvre la fin de chaque entrée.
                    let mut forged = image.clone();
                    forged.entries[entry as usize - 1] ^= 1;
                    assert_eq!(forged.read(), Err(Error::Table));
                }
            }
        }
    }
}

#[test]
fn entries_that_do_not_match_their_sum_are_refused() {
    for size in SECTOR_SIZES {
        let image = sound(size);
        let header = Header::parse(&image.header, DISK).unwrap();
        for at in [0usize, 128 + 40, 128 * 128 - 1] {
            let mut entries = image.entries.clone();
            entries[at] ^= 1;
            assert_eq!(header.table(&entries).err(), Some(Error::Table), "{at}");
            let mut forged = image.clone();
            forged.entries[at] ^= 1;
            assert_eq!(forged.read(), Err(Error::Table), "{at}");
        }
        // Trop peu d'octets donnés.
        assert_eq!(
            header.table(&image.entries[..128 * 127]).err(),
            Some(Error::Short)
        );
        // Plus d'octets que la table : le surplus ne compte pas.
        let mut longer = image.entries.clone();
        longer.extend_from_slice(&[0xEE; 300]);
        assert!(header.table(&longer).is_ok());
    }
}

#[test]
fn names_are_read_as_utf16_up_to_the_first_null() {
    for size in SECTOR_SIZES {
        let mut image = sound(size);
        let silex: Vec<u16> = "silex".encode_utf16().collect();
        image.name(0, &silex);
        // Hors du plan de base : une paire de substitution.
        let pebble: Vec<u16> = "galet 🪨 é".encode_utf16().collect();
        image.name(1, &pebble);
        // Trente-six unités, sans zéro final.
        let full: Vec<u16> = (0..36).map(|i| u16::from(b'a') + i % 26).collect();
        image.name(2, &full);
        let parts = image.read().unwrap();
        assert_eq!(parts[0].name(), silex.as_slice());
        assert_eq!(String::from_utf16(parts[0].name()).unwrap(), "silex");
        assert_eq!(String::from_utf16(parts[1].name()).unwrap(), "galet 🪨 é");
        assert_eq!(parts[2].name(), full.as_slice());
        assert_eq!(parts[2].name.len(), 36);
        // Rien après le premier zéro.
        let mut gap = silex.clone();
        gap.extend_from_slice(&[0, u16::from(b'x')]);
        image.name(0, &gap);
        assert_eq!(image.read().unwrap()[0].name(), silex.as_slice());
        // Sans nom.
        image.name(0, &[]);
        assert!(image.read().unwrap()[0].name().is_empty());
        // Un nom qui n'est pas de l'UTF-16 valide est rendu tel quel.
        image.name(0, &[0xD800, u16::from(b'a')]);
        assert_eq!(image.read().unwrap()[0].name(), [0xD800, u16::from(b'a')]);
    }
}

fn partition(first: u64, sectors: u64) -> Partition {
    Partition {
        index: 0,
        kind: KIND,
        unique: UNIQUE,
        first,
        sectors,
        name: [0; 36],
    }
}

#[test]
fn an_address_is_translated_only_inside_the_partition() {
    let p = partition(4096, 100);
    assert_eq!(p.absolute(0, 1), Some(4096));
    assert_eq!(p.absolute(0, 100), Some(4096));
    assert_eq!(p.absolute(99, 1), Some(4195));
    assert_eq!(p.absolute(60, 40), Some(4156));
    // Un secteur de trop, par le début ou par la longueur.
    assert_eq!(p.absolute(100, 1), None);
    assert_eq!(p.absolute(99, 2), None);
    assert_eq!(p.absolute(0, 101), None);
    // Rien à transférer n'est pas une adresse.
    assert_eq!(p.absolute(0, 0), None);
    assert_eq!(p.absolute(100, 0), None);
    // Le calcul qui déborde ne retombe pas dans la partition.
    assert_eq!(p.absolute(u64::MAX, 1), None);
    assert_eq!(p.absolute(u64::MAX, 2), None);
    assert_eq!(p.absolute(1, u64::MAX), None);
    assert_eq!(p.absolute(u64::MAX - 4095, 4097), None);
    // Une partition que rien ne borne (elle ne sort pas d'une table) : le
    // premier secteur qui déborde est refusé aussi.
    let huge = partition(u64::MAX - 1, 10);
    assert_eq!(huge.absolute(1, 1), Some(u64::MAX));
    assert_eq!(huge.absolute(2, 1), None);
}

#[test]
fn entries_in_any_disk_order_are_read() {
    for size in SECTOR_SIZES {
        // Rangs et secteurs en sens inverse : rien ne se chevauche.
        let mut image = Image::new(size);
        image.put(0, LINUX, other(1), 8192, 12287);
        image.put(1, KIND, UNIQUE, 4096, 8191);
        image.put(2, LINUX, other(2), 2048, 4095);
        let firsts: Vec<_> = image.read().unwrap().iter().map(|p| p.first).collect();
        assert_eq!(firsts, [8192, 4096, 2048]);
        // Et le chevauchement s'y voit aussi, dans un sens ou dans l'autre.
        image.put(2, LINUX, other(2), 2048, 4096);
        assert_eq!(image.read(), Err(Error::Overlap));
        image.put(2, LINUX, other(2), 12287, 12300);
        assert_eq!(image.read(), Err(Error::Overlap));
    }
}

#[test]
fn a_malformed_entry_is_said_before_any_overlap() {
    for size in SECTOR_SIZES {
        // Une partition chevauche la première, une autre plus loin est à
        // l'envers : la table est mal formée avant d'être contradictoire.
        let mut image = sound(size);
        image.put(3, LINUX, other(3), 3000, 3100);
        image.put(4, LINUX, other(4), 13000, 12999);
        assert_eq!(image.read(), Err(Error::Entry));
        let mut image = sound(size);
        image.put(3, LINUX, other(3), 13000, 12999);
        image.put(4, LINUX, other(4), 3000, 3100);
        assert_eq!(image.read(), Err(Error::Entry));
    }
}
