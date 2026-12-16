//! Tables fabriquées par `sfdisk` sur l'hôte (dans un fichier, sans
//! droits), secteurs de 512 et de 4 096 octets, relues ; puis chaque champ
//! abîmé (essais repris d'Ardoise).

// Tables de 16 Kio : leurs sommes, bit à bit, prennent des minutes sous
// Miri. Sous Miri jouent `tests/miri.rs` (petites tables) ; ici, tout le
// reste, hors Miri.
#![cfg(not(miri))]
// Code d'essai : paniquer est sa façon d'échouer.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

mod common;

use std::io::Write;
use std::process::{Command, Stdio};

use common::Disk;
use gres_crc32::crc32;
use gres_gpt::{Error, LINUX_FILESYSTEM, Partition, ReadError, TABLE_BYTES_MAX, read};

/// Taille de l'image : 8 Mio.
const IMAGE: usize = 8 << 20;

/// Image de 8 Mio à deux partitions, faite par `sfdisk` avec des secteurs
/// de `sector` octets.
fn image(sector: usize) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "gpt-{}-{sector}-{:?}.img",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(&path, vec![0u8; IMAGE]).unwrap();
    // Mêmes octets dans les deux cas : 2 Mio puis 1 Mio.
    let unit = |bytes: usize| bytes / sector;
    let script = format!(
        "label: gpt\n\
         start={}, size={}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name=silex\n\
         start={}, size={}, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name=esp\n",
        unit(1 << 20),
        unit(2 << 20),
        unit(4 << 20),
        unit(1 << 20),
    );
    let mut tool = Command::new("sfdisk")
        .arg("--quiet")
        .arg("--sector-size")
        .arg(sector.to_string())
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("sfdisk (util-linux) est nécessaire à cet essai");
    tool.stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    assert!(tool.wait().unwrap().success());
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(bytes.len(), IMAGE);
    bytes
}

fn parse(bytes: &[u8], sector: usize) -> Result<Vec<Partition>, Error> {
    let mut buffer = vec![0u8; TABLE_BYTES_MAX];
    match read(&mut Disk::from_image(bytes, sector), &mut buffer) {
        Ok(table) => Ok(table.partitions().collect()),
        Err(ReadError::Gpt(error)) => Err(error),
        Err(ReadError::Device(failed)) => panic!("{failed:?}"),
    }
}

/// Recalcule la somme de l'en-tête après une modification voulue.
fn reseal(disk: &mut [u8], sector: usize) {
    let at = sector;
    // Bornée : les essais abîment aussi ce champ.
    let size =
        (u32::from_le_bytes(disk[at + 12..at + 16].try_into().unwrap()) as usize).min(sector);
    disk[at + 16..at + 20].fill(0);
    let sum = crc32(&disk[at..at + size]);
    disk[at + 16..at + 20].copy_from_slice(&sum.to_le_bytes());
}

/// Recalcule la somme du tableau des entrées (au secteur 2), puis celle de
/// l'en-tête.
fn reseal_all(disk: &mut [u8], sector: usize) {
    let table = 2 * sector;
    let sum = crc32(&disk[table..table + 128 * 128]);
    disk[sector + 88..sector + 92].copy_from_slice(&sum.to_le_bytes());
    reseal(disk, sector);
}

fn name(partition: &Partition) -> String {
    String::from_utf16(partition.name()).unwrap()
}

#[test]
fn a_table_made_by_sfdisk_is_read() {
    for sector in [512usize, 4096] {
        let parts = parse(&image(sector), sector).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].index, 0);
        assert_eq!(parts[0].kind, LINUX_FILESYSTEM);
        let bytes = |p: &Partition| (p.first * sector as u64, p.sectors * sector as u64);
        assert_eq!(bytes(&parts[0]), (1 << 20, 2 << 20));
        assert_eq!(name(&parts[0]), "silex");
        assert_eq!(parts[1].index, 1);
        assert_eq!(bytes(&parts[1]), (4 << 20, 1 << 20));
        assert_eq!(name(&parts[1]), "esp");
        assert_ne!(parts[0].unique, parts[1].unique);
        assert_ne!(parts[1].kind, LINUX_FILESYSTEM);
    }
}

#[test]
fn a_disk_read_with_the_wrong_sector_size_has_no_table() {
    // La table d'un disque à secteurs de 4 096 octets lue en 512 : le
    // secteur 1 est vide.
    assert_eq!(parse(&image(4096), 512), Err(Error::Signature));
    // Et l'inverse : le secteur 1 de 4 096 octets est au milieu des
    // entrées.
    assert_eq!(parse(&image(512), 4096), Err(Error::Signature));
}

#[test]
fn a_disk_without_table_says_so() {
    assert_eq!(parse(&vec![0u8; IMAGE], 512), Err(Error::Signature));
    let mut d = image(512);
    d[512] ^= 1;
    assert_eq!(parse(&d, 512), Err(Error::Signature));
}

#[test]
fn every_field_of_the_header_is_checked() {
    for sector in [512usize, 4096] {
        let good = image(sector);
        let h = sector;
        // Un octet de l'en-tête change : la somme le voit.
        for at in [12usize, 20, 40, 56, 72, 80, 84, 88, 91] {
            let mut d = good.clone();
            d[h + at] ^= 0x10;
            assert_eq!(parse(&d, sector), Err(Error::Header), "octet {at}");
        }
        // Les mêmes champs, somme refaite : chaque borne refuse.
        let sealed = |at: usize, value: &[u8]| {
            let mut d = good.clone();
            d[h + at..h + at + value.len()].copy_from_slice(value);
            reseal(&mut d, sector);
            parse(&d, sector)
        };
        assert_eq!(sealed(12, &91u32.to_le_bytes()), Err(Error::Header));
        assert_eq!(
            sealed(12, &(sector as u32 + 1).to_le_bytes()),
            Err(Error::Header)
        );
        assert_eq!(sealed(24, &2u64.to_le_bytes()), Err(Error::Bounds));
        assert_eq!(sealed(80, &129u32.to_le_bytes()), Err(Error::Layout));
        assert_eq!(sealed(84, &127u32.to_le_bytes()), Err(Error::Layout));
        assert_eq!(sealed(84, &132u32.to_le_bytes()), Err(Error::Layout));
        assert_eq!(sealed(84, &520u32.to_le_bytes()), Err(Error::Layout));
        assert_eq!(sealed(72, &1u64.to_le_bytes()), Err(Error::Bounds));
        assert_eq!(sealed(72, &u64::MAX.to_le_bytes()), Err(Error::Bounds));
        let sectors = (IMAGE / sector) as u64;
        assert_eq!(sealed(72, &(sectors - 1).to_le_bytes()), Err(Error::Bounds));
        // Moins d'entrées annoncées : la somme du tableau ne tient plus.
        assert_eq!(sealed(80, &64u32.to_le_bytes()), Err(Error::Table));
        // Un en-tête plus long que 92 octets reste lisible si sa somme suit.
        let mut d = good.clone();
        d[h + 12..h + 16].copy_from_slice(&96u32.to_le_bytes());
        reseal(&mut d, sector);
        assert_eq!(parse(&d, sector).unwrap().len(), 2);
    }
}

#[test]
fn every_entry_is_checked() {
    for sector in [512usize, 4096] {
        let good = image(sector);
        let table = 2 * sector;
        let mut d = good.clone();
        d[table + 56] ^= 1;
        assert_eq!(parse(&d, sector), Err(Error::Table));
        // Entrée modifiée, sommes refaites.
        let sealed = |at: usize, value: u64| {
            let mut d = good.clone();
            d[table + at..table + at + 8].copy_from_slice(&value.to_le_bytes());
            reseal_all(&mut d, sector);
            parse(&d, sector)
        };
        let s = sector as u64;
        // Hors de la zone utilisable (le disque entier, ou au-delà),
        // finie avant d'avoir commencé, ou sur les entrées.
        let sectors = IMAGE as u64 / s;
        assert_eq!(sealed(40, sectors - 1), Err(Error::Entry));
        assert_eq!(sealed(40, sectors), Err(Error::Entry));
        assert_eq!(sealed(40, (1 << 20) / s - 1), Err(Error::Entry));
        assert_eq!(sealed(40, u64::MAX), Err(Error::Entry));
        assert_eq!(sealed(32, 1), Err(Error::Entry));
        assert_eq!(sealed(32, 2), Err(Error::Entry));
        assert_eq!(sealed(32, u64::MAX), Err(Error::Entry));
        // Sur la seconde partition.
        assert_eq!(sealed(40, (4 << 20) / s), Err(Error::Overlap));
        // À la borne : une partition d'un secteur.
        assert_eq!(sealed(40, (1 << 20) / s).unwrap()[0].sectors, 1);
        // Type nul : l'entrée est vide, quoi qu'elle porte.
        let mut d = good.clone();
        d[table..table + 16].fill(0);
        reseal_all(&mut d, sector);
        let parts = parse(&d, sector).unwrap();
        assert_eq!((parts.len(), parts[0].index), (1, 1));
    }
}

#[test]
fn a_mangled_table_never_panics_nor_leaves_the_disk() {
    for sector in [512usize, 4096] {
        let good = image(sector);
        let mut rng = common::Rng::new(sector as u64);
        let mut read_ok = 0;
        for _ in 0..1500 {
            let mut d = good.clone();
            for _ in 0..1 + rng.below(3) {
                // En-tête et début du tableau.
                let at = sector + rng.index(sector + 1024);
                d[at] = rng.byte();
            }
            if rng.chance(1, 2) {
                reseal_all(&mut d, sector);
            }
            // Le disque d'essai refuse toute lecture hors de lui.
            if let Ok(parts) = parse(&d, sector) {
                read_ok += 1;
                for p in parts {
                    assert!(p.sectors > 0 && (p.first + p.sectors) * sector as u64 <= IMAGE as u64);
                }
            }
        }
        assert!(read_ok > 50, "{read_ok} tables relues seulement");
    }
}
