//! Les outils d'essai tiennent ce qu'ils promettent.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::panic::catch_unwind;

use gres_essai::disk::{Fault, MemDisk};
use gres_essai::hostile::{ABSURD, absurd, absurd_field, false_sum, flip_bit, near, truncated};
use gres_essai::{Rng, assert_same_bytes, campaign, cases, compare_bytes, failure};

#[test]
fn the_same_seed_gives_the_same_numbers() {
    let a: Vec<u64> = (0..8)
        .map({
            let mut rng = Rng::new(7);
            move |_| rng.next_u64()
        })
        .collect();
    let mut rng = Rng::new(7);
    let b: Vec<u64> = (0..8).map(|_| rng.next_u64()).collect();
    assert_eq!(a, b);
    // La graine zéro donne des nombres non nuls et changeants.
    let mut zero = Rng::new(0);
    let (x, y) = (zero.next_u64(), zero.next_u64());
    assert!(x != 0 && y != 0 && x != y);
    let mut other = Rng::new(8);
    assert_ne!(other.next_u64(), Rng::new(7).next_u64());
}

#[test]
fn bounded_draws_stay_in_bounds() {
    let mut rng = Rng::new(1);
    for bound in [1u64, 2, 3, 10, 1000] {
        for _ in 0..200 {
            assert!(rng.below(bound) < bound);
            assert!(rng.index(bound as usize) < bound as usize);
        }
    }
    assert_eq!(rng.below(0), 0);
    assert_eq!(rng.index(0), 0);
    assert!(!rng.chance(1, 0));
    assert!(rng.chance(5, 5));
    assert!(!rng.chance(0, 5));
    let mut seen = [false; 3];
    for _ in 0..100 {
        seen[rng.pick(&[0usize, 1, 2])] = true;
    }
    assert_eq!(seen, [true; 3]);
    let mut bytes = [0u8; 64];
    rng.fill(&mut bytes);
    assert!(bytes.iter().any(|&b| b != 0));
}

#[test]
fn a_campaign_plays_every_seed_and_names_the_failing_one() {
    let mut seeds = Vec::new();
    campaign("toutes", 5, |rng| seeds.push(rng.next_u64()));
    let expected: Vec<u64> = (0..cases(5)).map(|s| Rng::new(s).next_u64()).collect();
    assert_eq!(seeds, expected);
    assert_eq!(
        failure("x", 3),
        "campagne x : échec au cas de graine 3 (rejouer : GRES_GRAINE=3)"
    );
    // Le cas qui échoue est rejoué tel quel par sa graine.
    let failed = catch_unwind(|| {
        campaign("échoue", 10, |rng| {
            let n = rng.next_u64();
            assert_ne!(n, Rng::new(2).next_u64(), "le cas de graine 2");
        });
    });
    assert!(failed.is_err() || cases(10) <= 2);
}

#[test]
fn campaigns_shrink_under_miri() {
    if cfg!(miri) {
        assert_eq!(cases(3000), 8);
        assert_eq!(cases(200), 1);
        assert_eq!(cases(201), 2);
    } else if std::env::var_os("GRES_CASES").is_none() {
        assert_eq!(cases(3000), 3000);
    }
}

#[test]
fn hostile_values_are_absurd_and_bounded() {
    let mut rng = Rng::new(3);
    for _ in 0..200 {
        assert!(absurd(&mut rng, 8) <= 0xFF);
        assert!(absurd(&mut rng, 16) <= 0xFFFF);
        assert!(absurd(&mut rng, 32) <= 0xFFFF_FFFF);
        assert!(ABSURD.contains(&absurd(&mut rng, 64)));
        assert_eq!(absurd(&mut rng, 0), 0);
        let n = near(&mut rng, 100);
        assert!((97..=103).contains(&n));
        assert!(near(&mut rng, u64::MAX) >= u64::MAX - 3);
        assert!(near(&mut rng, 0) <= 3);
        let sum = rng.next_u64() as u32;
        assert_ne!(false_sum(&mut rng, sum), sum);
    }
}

#[test]
fn truncated_bytes_are_a_strict_prefix() {
    let mut rng = Rng::new(4);
    let bytes: Vec<u8> = (0..50).collect();
    for _ in 0..100 {
        let cut = truncated(&mut rng, &bytes);
        assert!(cut.len() < bytes.len());
        assert_eq!(cut, bytes[..cut.len()]);
    }
    assert!(truncated(&mut rng, &[]).is_empty());
}

#[test]
fn one_bit_is_flipped_inside_the_range() {
    let mut rng = Rng::new(5);
    for _ in 0..200 {
        let mut bytes = [0u8; 32];
        let (at, bit) = flip_bit(&mut rng, &mut bytes, 8..16).unwrap();
        assert!((8..16).contains(&at) && bit < 8);
        assert_eq!(bytes[at], 1 << bit);
        assert_eq!(bytes.iter().map(|b| b.count_ones()).sum::<u32>(), 1);
    }
    let mut bytes = [0u8; 4];
    assert_eq!(flip_bit(&mut rng, &mut bytes, 4..9), None);
    assert_eq!(flip_bit(&mut rng, &mut bytes, 2..2), None);
    // Un champ absurde à sa place, rien hors des octets.
    let mut bytes = [0xAAu8; 8];
    absurd_field(&mut rng, &mut bytes, 2, 4);
    assert_eq!((&bytes[..2], &bytes[6..]), (&[0xAA; 2][..], &[0xAA; 2][..]));
    let mut bytes = [0xAAu8; 8];
    absurd_field(&mut rng, &mut bytes, 6, 4);
    assert_eq!(bytes, [0xAA; 8]);
    absurd_field(&mut rng, &mut bytes, usize::MAX, 4);
    assert_eq!(bytes, [0xAA; 8]);
}

#[test]
fn the_disk_reads_what_was_put_and_counts_everything() {
    let mut disk = MemDisk::new(512, 16);
    disk.put(3, &[7u8; 700]);
    let mut buf = [0u8; 1024];
    disk.read(3, &mut buf).unwrap();
    assert!(buf[..700].iter().all(|&b| b == 7) && buf[700..].iter().all(|&b| b == 0));
    disk.write(10, &[9u8; 512]).unwrap();
    disk.flush().unwrap();
    let mut one = [0u8; 512];
    disk.read(10, &mut one).unwrap();
    assert_eq!(one, [9u8; 512]);
    assert_eq!(disk.reads, [(3, 1024), (10, 512)]);
    assert_eq!(disk.writes, [(10, 512)]);
    assert_eq!((disk.flushes, disk.calls), (1, 4));
    let image = disk.image();
    assert_eq!(image.len(), 16 * 512);
    assert_eq!(image[10 * 512], 9);
    // Une écriture de zéros efface le bloc, et lui seul.
    disk.write(10, &[0u8; 512]).unwrap();
    let after = disk.image();
    assert!(after[10 * 512..].iter().all(|&b| b == 0));
    assert_eq!(after[3 * 512], 7);
    let copy = MemDisk::from_image(&image, 512);
    assert_eq!(copy.blocks, 16);
    assert_same_bytes(&copy.image(), &image);
}

#[test]
fn the_disk_fails_the_test_on_any_request_out_of_bounds() {
    let requests: [(u64, usize); 5] = [(16, 512), (15, 1024), (u64::MAX, 512), (0, 0), (0, 100)];
    for (block, len) in requests {
        let outcome = catch_unwind(move || {
            let mut disk = MemDisk::new(512, 16);
            let mut buf = vec![0u8; len];
            let _ = disk.read(block, &mut buf);
        });
        assert!(outcome.is_err(), "lecture {block} {len}");
        let outcome = catch_unwind(move || {
            let mut disk = MemDisk::new(512, 16);
            let _ = disk.write(block, &vec![1u8; len]);
        });
        assert!(outcome.is_err(), "écriture {block} {len}");
    }
    assert!(catch_unwind(|| MemDisk::new(512, 2).put(2, &[1])).is_err());
    assert!(catch_unwind(|| MemDisk::new(0, 2)).is_err());
}

#[test]
fn faults_are_injected_at_the_nth_call_or_on_a_block() {
    let mut disk = MemDisk::new(512, 16);
    disk.fail_call = Some(2);
    let mut buf = [0u8; 512];
    assert!(disk.read(0, &mut buf).is_ok());
    assert!(disk.write(1, &buf).is_ok());
    assert_eq!(disk.flush(), Err(Fault { call: 2, block: 0 }));
    assert!(disk.read(0, &mut buf).is_ok());
    assert_eq!(disk.flushes, 0);
    let mut disk = MemDisk::new(512, 16);
    disk.fail_call = Some(0);
    assert_eq!(disk.write(5, &[1u8; 512]), Err(Fault { call: 0, block: 5 }));
    // Rien n'est écrit par une écriture en panne.
    assert!(disk.image().iter().all(|&b| b == 0));
    assert!(disk.writes.is_empty());
    let mut disk = MemDisk::new(512, 16);
    disk.fail_block = Some(6);
    let mut two = [0u8; 1024];
    assert!(disk.read(4, &mut two).is_ok());
    assert_eq!(disk.read(5, &mut two), Err(Fault { call: 1, block: 5 }));
    assert_eq!(disk.write(6, &[0u8; 512]), Err(Fault { call: 2, block: 6 }));
    assert!(disk.read(7, &mut two).is_ok());
}

#[test]
fn image_comparison_says_where() {
    assert_eq!(compare_bytes(b"abc", b"abc"), None);
    let report = compare_bytes(&[0, 1, 2, 3], &[0, 1, 9, 3]).unwrap();
    assert!(report.contains("premier écart à l'octet 2"), "{report}");
    assert!(report.contains("1 octets diffèrent"), "{report}");
    let report = compare_bytes(&[0, 1], &[0, 1, 2]).unwrap();
    assert!(report.contains("2 octets obtenus, 3 attendus"), "{report}");
    assert!(report.contains("premier écart à l'octet 2"), "{report}");
    assert!(catch_unwind(|| assert_same_bytes(b"a", b"b")).is_err());
    assert_same_bytes(b"", b"");
}
