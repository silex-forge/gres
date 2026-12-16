//! La lecture sûre : chaque lecture bornée, chaque calcul vérifié, chaque
//! refus typé ; et des propriétés jouées contre un modèle naïf.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use gres_essai::campaign;
use gres_secu::{
    Budget, Depth, Error, Reader, Span, add, align_up, aligned, array_at, first_overlap, mul,
    slice, sub, to_usize, u16_be_at, u16_le_at, u32_be_at, u32_le_at, u64_be_at, u64_le_at, utf8,
    utf16_le, utf16_to_utf8, utf16_until_nul,
};

// --- curseur

#[test]
fn a_reader_reads_in_both_byte_orders() {
    let bytes = [
        1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
    ];
    let mut r = Reader::new(&bytes);
    assert_eq!(r.u8(), Ok(1));
    assert_eq!(r.u16_le(), Ok(0x0302));
    assert_eq!(r.u16_be(), Ok(0x0405));
    assert_eq!(r.u32_le(), Ok(0x0908_0706));
    assert_eq!(r.u32_be(), Ok(0x0A0B_0C0D));
    assert_eq!(r.position(), 13);
    assert_eq!(r.remaining(), 9);
    assert_eq!(r.u64_le(), Ok(0x1514_1312_1110_0F0E));
    assert_eq!(r.remaining(), 1);
    let mut r = Reader::new(&bytes[..8]);
    assert_eq!(r.u64_be(), Ok(0x0102_0304_0506_0708));
    assert!(r.is_empty());
}

#[test]
fn a_reader_never_reads_past_its_end_and_does_not_move_on_refusal() {
    let bytes = [0xAAu8; 7];
    let mut r = Reader::new(&bytes);
    assert_eq!(r.u64_le(), Err(Error::Short));
    assert_eq!(r.position(), 0);
    assert_eq!(r.bytes(8), Err(Error::Short));
    assert_eq!(r.skip(8), Err(Error::Short));
    assert_eq!(r.position(), 0);
    assert_eq!(r.bytes(7), Ok(&bytes[..]));
    assert_eq!(r.u8(), Err(Error::Short));
    assert_eq!(r.bytes(0), Ok(&[][..]));
    assert_eq!(r.skip(usize::MAX), Err(Error::Short));
    let mut r = Reader::new(&bytes);
    r.skip(3).unwrap();
    assert_eq!(r.bytes(usize::MAX), Err(Error::Short));
    assert_eq!(r.array::<4>(), Ok([0xAA; 4]));
    assert_eq!(r.array::<1>(), Err(Error::Short));
    assert_eq!(r.rest(), &[][..]);
}

#[test]
fn a_sub_reader_is_confined_to_its_window() {
    let bytes: Vec<u8> = (0..32).collect();
    let mut r = Reader::new(&bytes);
    r.skip(4).unwrap();
    let mut inner = r.sub(6).unwrap();
    assert_eq!(r.position(), 10);
    assert_eq!(inner.position(), 0);
    assert_eq!(inner.remaining(), 6);
    assert_eq!(inner.bytes(6), Ok(&bytes[4..10]));
    assert_eq!(inner.u8(), Err(Error::Short));
    assert_eq!(r.sub(23).map(|r| r.remaining()), Err(Error::Short));
    assert_eq!(r.rest(), &bytes[10..]);
    // Un en-tête de longueur absurde ne sort pas de son enveloppe.
    let mut r = Reader::new(&bytes);
    assert_eq!(r.sub(usize::MAX).map(|r| r.len()), Err(Error::Short));
}

#[test]
fn a_reader_checks_a_tag() {
    let mut r = Reader::new(b"EFI PART....");
    assert_eq!(r.tag(b"EFI PARU"), Err(Error::Mismatch));
    assert_eq!(r.position(), 0);
    assert_eq!(r.tag(b"EFI PART"), Ok(()));
    assert_eq!(r.position(), 8);
    assert_eq!(r.tag(b"....."), Err(Error::Short));
}

#[test]
fn fields_are_read_at_an_offset_or_refused() {
    let bytes: Vec<u8> = (1..=16).collect();
    assert_eq!(u16_le_at(&bytes, 0), Ok(0x0201));
    assert_eq!(u16_be_at(&bytes, 14), Ok(0x0F10));
    assert_eq!(u32_le_at(&bytes, 12), Ok(0x100F_0E0D));
    assert_eq!(u32_be_at(&bytes, 0), Ok(0x0102_0304));
    assert_eq!(u64_le_at(&bytes, 8), Ok(0x100F_0E0D_0C0B_0A09));
    assert_eq!(u64_be_at(&bytes, 8), Ok(0x090A_0B0C_0D0E_0F10));
    assert_eq!(array_at::<3>(&bytes, 13), Ok([14, 15, 16]));
    assert_eq!(u16_le_at(&bytes, 15), Err(Error::Short));
    assert_eq!(u32_le_at(&bytes, 13), Err(Error::Short));
    assert_eq!(u64_be_at(&bytes, 9), Err(Error::Short));
    assert_eq!(u64_le_at(&bytes, usize::MAX), Err(Error::Short));
    assert_eq!(array_at::<0>(&bytes, 16), Ok([]));
    assert_eq!(array_at::<0>(&bytes, 17), Err(Error::Short));
}

#[test]
fn a_slice_is_taken_with_64_bit_offsets() {
    let bytes = [5u8; 10];
    assert_eq!(slice(&bytes, 2, 8), Ok(&bytes[2..]));
    assert_eq!(slice(&bytes, 10, 0), Ok(&[][..]));
    assert_eq!(slice(&bytes, 2, 9), Err(Error::Short));
    assert_eq!(slice(&bytes, 11, 0), Err(Error::Short));
    assert_eq!(slice(&bytes, u64::MAX, 2), Err(Error::Overflow));
    assert_eq!(slice(&bytes, 1, u64::MAX), Err(Error::Overflow));
}

// --- arithmétique

#[test]
fn arithmetic_that_overflows_is_an_error() {
    assert_eq!(add(u64::MAX - 1, 1), Ok(u64::MAX));
    assert_eq!(add(u64::MAX, 1), Err(Error::Overflow));
    assert_eq!(mul(1 << 32, (1 << 32) - 1), Ok(u64::MAX - ((1 << 32) - 1)));
    assert_eq!(mul(1 << 32, 1 << 32), Err(Error::Overflow));
    assert_eq!(sub(5, 5), Ok(0));
    assert_eq!(sub(5, 6), Err(Error::Overflow));
    assert_eq!(to_usize(12), Ok(12));
    assert_eq!(to_usize(u64::MAX).is_ok(), usize::BITS == 64);
}

#[test]
fn alignment_is_checked_against_a_power_of_two() {
    assert_eq!(aligned(4096, 512), Ok(4096));
    assert_eq!(aligned(0, 8), Ok(0));
    assert_eq!(aligned(4100, 512), Err(Error::Misaligned));
    // Un alignement qui n'est pas une puissance de deux est refusé.
    assert_eq!(aligned(12, 3), Err(Error::Misaligned));
    assert_eq!(aligned(0, 0), Err(Error::Misaligned));
    assert_eq!(align_up(1, 512), Ok(512));
    assert_eq!(align_up(512, 512), Ok(512));
    assert_eq!(align_up(0, 512), Ok(0));
    assert_eq!(align_up(u64::MAX, 512), Err(Error::Overflow));
    assert_eq!(align_up(u64::MAX - 511, 512), Ok(u64::MAX - 511));
    assert_eq!(align_up(5, 6), Err(Error::Misaligned));
}

// --- intervalles

#[test]
fn spans_are_built_checked() {
    let s = Span::new(10, 5).unwrap();
    assert_eq!((s.start(), s.end(), s.len()), (10, 15, 5));
    assert!(!s.is_empty());
    assert!(Span::new(10, 0).unwrap().is_empty());
    assert_eq!(Span::new(u64::MAX, 1), Err(Error::Overflow));
    assert_eq!(Span::new(u64::MAX, 0).map(|s| s.len()), Ok(0));
    let i = Span::inclusive(10, 14).unwrap();
    assert_eq!(i, s);
    assert_eq!(Span::inclusive(3, 3).map(|s| s.len()), Ok(1));
    assert_eq!(Span::inclusive(4, 3), Err(Error::OutOfRange));
    assert_eq!(Span::inclusive(0, u64::MAX), Err(Error::Overflow));
    assert_eq!(s.last(), Some(14));
    assert_eq!(Span::new(3, 0).unwrap().last(), None);
}

#[test]
fn containment_and_overlap_are_exact_at_the_edges() {
    let s = Span::new(10, 5).unwrap();
    assert!(s.contains(10) && s.contains(14));
    assert!(!s.contains(9) && !s.contains(15));
    let inside = Span::new(11, 4).unwrap();
    assert!(s.contains_span(&inside) && !inside.contains_span(&s));
    assert!(s.contains_span(&Span::new(12, 0).unwrap()));
    assert!(s.contains_span(&s));
    for (start, len, overlaps) in [
        (5, 5, false),
        (5, 6, true),
        (14, 1, true),
        (15, 10, false),
        (0, 100, true),
        (12, 0, false),
    ] {
        let o = Span::new(start, len).unwrap();
        assert_eq!(s.overlaps(&o), overlaps, "{start} {len}");
        assert_eq!(o.overlaps(&s), overlaps, "{start} {len}");
    }
    let limit = Span::new(0, 15).unwrap();
    assert_eq!(s.within(&limit), Ok(s));
    assert_eq!(s.within(&Span::new(0, 14).unwrap()), Err(Error::OutOfRange));
    assert_eq!(
        s.within(&Span::new(11, 10).unwrap()),
        Err(Error::OutOfRange)
    );
}

#[test]
fn the_first_overlapping_pair_is_found() {
    let spans = |list: &[(u64, u64)]| -> Vec<Span> {
        list.iter()
            .map(|&(s, l)| Span::new(s, l).unwrap())
            .collect()
    };
    assert_eq!(first_overlap(&spans(&[])), None);
    assert_eq!(first_overlap(&spans(&[(0, 10), (10, 5), (20, 1)])), None);
    assert_eq!(
        first_overlap(&spans(&[(0, 10), (10, 5), (14, 1)])),
        Some((1, 2))
    );
    assert_eq!(
        first_overlap(&spans(&[(50, 10), (0, 5), (55, 1)])),
        Some((0, 2))
    );
    // Les intervalles vides ne chevauchent rien.
    assert_eq!(first_overlap(&spans(&[(0, 10), (5, 0), (5, 0)])), None);
}

// --- texte

#[test]
fn utf16_is_read_and_converted_within_bounds() {
    let mut raw = Vec::new();
    for unit in "é🪨a".encode_utf16() {
        raw.extend_from_slice(&unit.to_le_bytes());
    }
    raw.extend_from_slice(&[0, 0, b'x', 0]);
    let mut units = [0u16; 8];
    let n = utf16_le(&raw, &mut units).unwrap();
    assert_eq!(n, 6);
    let name = utf16_until_nul(&units[..n]);
    assert_eq!(name.len(), 4);
    let mut out = [0u8; 16];
    assert_eq!(utf16_to_utf8(name, &mut out), Ok("é🪨a"));
    // Trop peu de place : refusé, rien de coupé au milieu.
    let mut small = [0u8; 6];
    assert_eq!(utf16_to_utf8(name, &mut small), Err(Error::Limit));
    // Une moitié de paire seule.
    assert_eq!(utf16_to_utf8(&[0xD800, 0x61], &mut out), Err(Error::Utf16));
    assert_eq!(utf16_to_utf8(&[0xDC00], &mut out), Err(Error::Utf16));
    // Un nombre impair d'octets, ou plus d'unités que de place.
    assert_eq!(utf16_le(&raw[..3], &mut units), Err(Error::Short));
    assert_eq!(utf16_le(&raw, &mut units[..5]), Err(Error::Limit));
    assert_eq!(utf16_until_nul(&[0, 1]), &[][..]);
    assert_eq!(utf16_until_nul(&[1, 2]), &[1, 2][..]);
}

#[test]
fn utf8_is_read_up_to_a_nul_and_a_ceiling() {
    assert_eq!(utf8(b"silex\0\0junk", 16), Ok("silex"));
    assert_eq!(utf8(b"silex", 5), Ok("silex"));
    assert_eq!(utf8(b"silex", 4), Err(Error::Limit));
    assert_eq!(utf8(b"sil\xFFex", 16), Err(Error::Utf8));
    assert_eq!(utf8("é".as_bytes(), 2), Ok("é"));
    assert_eq!(utf8(b"", 0), Ok(""));
}

// --- plafonds

#[test]
fn a_budget_refuses_past_its_ceiling() {
    let mut budget = Budget::new(10);
    assert_eq!(budget.take(4), Ok(()));
    assert_eq!(budget.take(6), Ok(()));
    assert_eq!(budget.left(), 0);
    assert_eq!(budget.take(1), Err(Error::Limit));
    let mut budget = Budget::new(3);
    assert_eq!(budget.take(4), Err(Error::Limit));
    // Un refus ne consomme rien.
    assert_eq!(budget.left(), 3);
    assert_eq!(budget.take(u64::MAX), Err(Error::Limit));
    assert_eq!(budget.take(0), Ok(()));
}

#[test]
fn depth_is_bounded() {
    let root = Depth::new(2);
    assert_eq!(root.level(), 0);
    let one = root.enter().unwrap();
    let two = one.enter().unwrap();
    assert_eq!(two.level(), 2);
    assert_eq!(two.enter(), Err(Error::Limit));
    assert_eq!(Depth::new(0).enter(), Err(Error::Limit));
    // Une profondeur maximale à la limite du type ne déborde pas.
    let deep = Depth::new(u32::MAX);
    assert_eq!(deep.enter().map(|d| d.level()), Ok(1));
}

// --- propriétés contre un modèle naïf

#[test]
fn fuzz_the_reader_agrees_with_a_naive_model() {
    campaign("secu-curseur", 3000, |rng| {
        let mut bytes = vec![0u8; rng.index(64)];
        rng.fill(&mut bytes);
        let mut r = Reader::new(&bytes);
        let mut at = 0usize;
        for _ in 0..rng.index(20) {
            let n = if rng.chance(1, 8) {
                gres_essai::hostile::absurd(rng, 64) as usize
            } else {
                rng.index(12)
            };
            let fits = at.checked_add(n).is_some_and(|end| end <= bytes.len());
            match rng.index(6) {
                0 => {
                    assert_eq!(r.bytes(n).ok(), fits.then(|| &bytes[at..at + n]));
                }
                1 => {
                    assert_eq!(r.skip(n).is_ok(), fits);
                }
                2 => {
                    let fits = at + 4 <= bytes.len();
                    let want =
                        fits.then(|| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()));
                    assert_eq!(r.u32_le().ok(), want);
                    if fits {
                        at += 4;
                    }
                    continue;
                }
                3 => {
                    let fits = at + 8 <= bytes.len();
                    let want =
                        fits.then(|| u64::from_be_bytes(bytes[at..at + 8].try_into().unwrap()));
                    assert_eq!(r.u64_be().ok(), want);
                    if fits {
                        at += 8;
                    }
                    continue;
                }
                4 => {
                    let inner = r.sub(n);
                    assert_eq!(inner.is_ok(), fits);
                    if let Ok(inner) = inner {
                        assert_eq!(inner.rest(), &bytes[at..at + n]);
                    }
                }
                _ => {
                    assert_eq!(r.rest(), &bytes[at..]);
                    continue;
                }
            }
            if fits {
                at += n;
            }
            assert_eq!(r.position(), at);
            assert_eq!(r.remaining(), bytes.len() - at);
        }
    });
}

#[test]
fn fuzz_spans_agree_with_sets_of_points() {
    campaign("secu-intervalles", 3000, |rng| {
        let mut span = || {
            let start = rng.below(40);
            Span::new(start, rng.below(12)).unwrap()
        };
        let (a, b) = (span(), span());
        let points = |s: &Span| (s.start()..s.end()).collect::<Vec<_>>();
        let shared = points(&a).iter().any(|p| b.contains(*p));
        assert_eq!(a.overlaps(&b), shared, "{a:?} {b:?}");
        let inside = points(&b).iter().all(|p| a.contains(*p))
            && (!b.is_empty() || (a.start() <= b.start() && b.start() <= a.end()));
        assert_eq!(a.contains_span(&b), inside, "{a:?} {b:?}");
    });
}

#[test]
fn fuzz_arithmetic_agrees_with_128_bits() {
    campaign("secu-calcul", 5000, |rng| {
        let x = gres_essai::hostile::absurd(rng, 64) ^ rng.below(4);
        let y = if rng.chance(1, 2) {
            rng.next_u64()
        } else {
            rng.below(1 << 33)
        };
        let fit = |v: u128| u64::try_from(v).map_err(|_| Error::Overflow);
        assert_eq!(add(x, y), fit(u128::from(x) + u128::from(y)));
        assert_eq!(mul(x, y), fit(u128::from(x) * u128::from(y)));
        assert_eq!(sub(x, y), x.checked_sub(y).ok_or(Error::Overflow));
        let align = 1u64 << rng.below(13);
        let up = (u128::from(x)).div_ceil(u128::from(align)) * u128::from(align);
        assert_eq!(align_up(x, align), fit(up));
    });
}
