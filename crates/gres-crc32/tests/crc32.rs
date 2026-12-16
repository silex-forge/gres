//! La somme est celle de la norme, d'un coup comme par morceaux.

// Code d'essai : paniquer est sa façon d'échouer.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::indexing_slicing
)]

use gres_crc32::{Crc32, crc32};

#[test]
fn the_sum_is_the_ieee_crc32() {
    // Valeur de contrôle de la norme (« 123456789 »), et le vide.
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(b""), 0);
    // Un octet seul, tous bits à un : vérifie le polynôme réfléchi.
    assert_eq!(crc32(&[0xFF]), 0xFF00_0000);
    assert_eq!(crc32(&[0x00]), 0xD202_EF8D);
    // Un texte connu (zlib, Ethernet).
    assert_eq!(
        crc32(b"The quick brown fox jumps over the lazy dog"),
        0x414F_A339
    );
}

#[test]
fn a_sum_taken_in_pieces_is_the_sum_of_the_whole() {
    let data: Vec<u8> = (0u16..1000)
        .map(|i| (i.wrapping_mul(31) % 251) as u8)
        .collect();
    let whole = crc32(&data);
    let cuts: &[usize] = if cfg!(miri) {
        &[0, 7, 1000]
    } else {
        &[0, 1, 7, 500, 999, 1000]
    };
    for &cut in cuts {
        let (a, b) = data.split_at(cut);
        let mut sum = Crc32::new();
        sum.update(a);
        sum.update(b);
        assert_eq!(sum.finish(), whole, "coupure à {cut}");
    }
    assert_eq!(Crc32::default().finish(), crc32(b""));
}

#[test]
fn a_single_bit_changed_changes_the_sum() {
    // Sous Miri, l'interprétation bit à bit est lente : moins d'octets.
    let data = [0x5Au8; if cfg!(miri) { 8 } else { 64 }];
    let whole = crc32(&data);
    for byte in 0..data.len() {
        for bit in 0..8 {
            let mut changed = data;
            changed[byte] ^= 1 << bit;
            assert_ne!(crc32(&changed), whole, "octet {byte}, bit {bit}");
        }
    }
}
