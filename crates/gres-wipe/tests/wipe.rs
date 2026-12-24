//! L'effacement sur place : chaque octet demandé est mis à zéro et aucun
//! autre, pour toute position et toute longueur ; gardes ; capacité d'un
//! `Vec` et d'une `String`, relue octet par octet par un pointeur brut tant
//! que le bloc est vivant (sous Miri : chaque octet relu a donc été écrit).

// Code d'essai : paniquer est sa façon d'échouer ; relire une capacité
// demande un pointeur brut.
#![allow(
    unsafe_code,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic
)]

use gres_wipe::{Wipe, Wiped, wipe, wipe_plain};

const SECRET: u8 = 0xA5;

#[test]
fn every_offset_and_length_is_wiped_exactly() {
    for start in 0..=24 {
        for len in 0..=40 {
            let mut buffer = [SECRET; 72];
            wipe(&mut buffer[start..start + len]);
            for (at, &byte) in buffer.iter().enumerate() {
                let inside = (start..start + len).contains(&at);
                assert_eq!(
                    byte,
                    if inside { 0 } else { SECRET },
                    "{start}+{len} : {at}"
                );
            }
        }
    }
}

#[test]
fn every_offset_and_length_of_words_is_wiped_exactly() {
    for start in 0..=5 {
        for len in 0..=9 {
            let mut words = [0xA5A5_u16; 16];
            wipe_plain(&mut words[start..start + len]);
            let mut wide = [0xA5A5_A5A5_u32; 16];
            wipe_plain(&mut wide[start..start + len]);
            for at in 0..16 {
                let inside = (start..start + len).contains(&at);
                assert_eq!(words[at], if inside { 0 } else { 0xA5A5 });
                assert_eq!(wide[at], if inside { 0 } else { 0xA5A5_A5A5 });
            }
        }
    }
}

#[test]
fn every_integer_width_is_wiped() {
    let mut a = [u64::MAX; 5];
    let mut b = [u128::MAX; 3];
    let mut c = [-1_i64; 5];
    let mut d = [usize::MAX; 5];
    let mut e = [-1_i8; 5];
    wipe_plain(&mut a);
    wipe_plain(&mut b);
    wipe_plain(&mut c);
    wipe_plain(&mut d);
    wipe_plain(&mut e);
    assert_eq!((a, b, c, d, e), ([0; 5], [0; 3], [0; 5], [0; 5], [0; 5]));
}

/// Un tableau d'entiers est lui-même une valeur simple : graines, clés
/// rangées par deux.
#[test]
fn arrays_of_integers_are_plain_values() {
    let mut seeds = [[SECRET; 48]; 2];
    wipe_plain(&mut seeds);
    assert_eq!(seeds, [[0; 48]; 2]);
    let mut pairs = [[u64::MAX; 3]; 4];
    pairs.wipe();
    assert_eq!(pairs, [[0; 3]; 4]);
}

#[test]
fn an_empty_slice_is_accepted() {
    wipe(&mut []);
    wipe_plain::<u64>(&mut []);
}

#[test]
fn slices_arrays_and_borrows_know_how_to_wipe_themselves() {
    let mut array = [SECRET; 9];
    array.wipe();
    assert_eq!(array, [0; 9]);
    let mut words = [7_u32; 4];
    words[1..3].wipe();
    assert_eq!(words, [7, 0, 0, 7]);
    let mut buffer = [SECRET; 4];
    let mut borrow = &mut buffer;
    Wipe::wipe(&mut borrow);
    assert_eq!(buffer, [0; 4]);
}

#[test]
fn a_guard_wipes_a_borrowed_buffer_when_dropped() {
    let mut buffer = [SECRET; 16];
    {
        let mut guard = Wiped::new(&mut buffer[4..12]);
        guard.expose_mut()[0] = 1;
        assert_eq!(guard.expose()[..2], [1, SECRET]);
    }
    assert_eq!(buffer[..4], [SECRET; 4]);
    assert_eq!(buffer[4..12], [0; 8]);
    assert_eq!(buffer[12..], [SECRET; 4]);
}

/// Sortie par une panique déroulée : la garde efface quand même.
#[test]
fn a_guard_wipes_when_a_panic_unwinds() {
    let mut buffer = [SECRET; 8];
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = Wiped::new(&mut buffer);
        panic!("sortie anticipée de l'essai");
    }));
    assert!(outcome.is_err());
    assert_eq!(buffer, [0; 8]);
}

/// Limite écrite dans la documentation : une valeur `Copy` donnée à la
/// garde reste, intacte, chez l'appelant.
#[test]
fn the_original_of_a_copied_value_stays_with_the_caller() {
    let key = [SECRET; 8];
    drop(Wiped::new(key));
    assert_eq!(key, [SECRET; 8]);
}

#[test]
fn a_guard_shows_nothing_of_what_it_holds() {
    let key = Wiped::new(*b"cle-secrete");
    let shown = format!("{key:?}");
    assert_eq!(shown, "Wiped(…)");
}

#[cfg(feature = "alloc")]
mod owned {
    use gres_wipe::{Wipe, Wiped, reserve, wipe_spare, wipe_string, wipe_vec};

    use super::SECRET;

    /// Les `size_of::<T>() × capacité` octets du bloc de `values`, relus un
    /// à un. À n'appeler que si toute la capacité a été écrite.
    fn block<T>(values: &Vec<T>) -> Vec<u8> {
        let len = values.capacity() * size_of::<T>();
        // SAFETY: le bloc est vivant, de `len` octets, et l'appelant
        // affirme que chacun a été écrit (sous Miri, sinon, c'est une
        // erreur : c'est ce que l'essai veut savoir).
        (0..len)
            .map(|i| unsafe { values.as_ptr().cast::<u8>().add(i).read() })
            .collect()
    }

    #[test]
    fn wipe_vec_zeroes_the_whole_capacity_in_place_and_empties() {
        let mut line = vec![SECRET; 100];
        line.truncate(7);
        let (at, capacity) = (line.as_ptr(), line.capacity());
        wipe_vec(&mut line);
        assert!(line.is_empty());
        assert_eq!(
            (line.as_ptr(), line.capacity()),
            (at, capacity),
            "même bloc"
        );
        assert_eq!(block(&line), vec![0; 100]);
    }

    /// Une capacité jamais remplie : écrite sans être lue.
    #[test]
    fn wipe_vec_writes_a_capacity_that_was_never_filled() {
        let mut line: Vec<u8> = Vec::with_capacity(64);
        line.extend_from_slice(b"abc");
        wipe_vec(&mut line);
        assert_eq!(block(&line), vec![0; line.capacity()]);
    }

    /// Valeurs avec bourrage (4 + 2 octets dans 8) : le bourrage aussi.
    #[test]
    fn wipe_vec_zeroes_plain_values_padding_included() {
        let mut glyphs: Vec<(u32, u16)> = (0..9).map(|i| (u32::MAX - i, 0xA5A5)).collect();
        glyphs.truncate(4);
        wipe_vec(&mut glyphs);
        assert!(glyphs.is_empty());
        let bytes = block(&glyphs);
        assert_eq!(bytes.len(), glyphs.capacity() * 8);
        assert!(bytes.iter().all(|&byte| byte == 0));
    }

    #[test]
    fn wipe_vec_accepts_an_empty_vector_and_sizeless_values() {
        let mut none: Vec<u64> = Vec::new();
        wipe_vec(&mut none);
        let mut units = vec![(); 5];
        wipe_vec(&mut units);
        assert!(none.is_empty() && units.is_empty());
    }

    #[test]
    fn wipe_spare_zeroes_only_what_lies_beyond_the_length() {
        let mut line = vec![SECRET; 50];
        line.truncate(5);
        wipe_spare(&mut line);
        assert_eq!(line, [SECRET; 5]);
        let bytes = block(&line);
        assert_eq!(bytes[..5], [SECRET; 5]);
        assert!(bytes[5..].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn wipe_string_zeroes_the_whole_capacity_in_place_and_empties() {
        let mut phrase = String::from("phrase de passe, é compris");
        let (at, capacity) = (phrase.as_ptr(), phrase.capacity());
        phrase.truncate(6);
        wipe_string(&mut phrase);
        assert!(phrase.is_empty());
        assert_eq!(
            (phrase.as_ptr(), phrase.capacity()),
            (at, capacity),
            "même bloc"
        );
        // Relue comme un vecteur : le pointeur d'une `String` vide ne donne
        // droit à aucun octet, celui d'un `Vec` à tout le bloc.
        assert_eq!(block(&phrase.into_bytes()), vec![0; capacity]);
    }

    #[test]
    fn vectors_strings_and_boxes_know_how_to_wipe_themselves() {
        let mut line = vec![SECRET; 10];
        line.wipe();
        assert!(line.is_empty());
        assert_eq!(block(&line), vec![0; 10]);
        let mut phrase = String::from("phrase");
        phrase.wipe();
        assert!(phrase.is_empty());
        let mut key = Box::new([SECRET; 32]);
        key.wipe();
        assert_eq!(*key, [0; 32]);
        let mut words: Box<[u32]> = vec![9; 6].into_boxed_slice();
        words.wipe();
        assert_eq!(*words, [0; 6]);
    }

    #[test]
    fn a_guard_holds_a_boxed_key() {
        let mut key = Wiped::new(Box::new([SECRET; 32]));
        key.expose_mut()[0] = 1;
        assert_eq!(key.expose()[..2], [1, SECRET]);
    }

    #[test]
    fn reserve_keeps_the_content_and_moves_only_when_it_must() {
        let mut line: Vec<u8> = Vec::with_capacity(16);
        line.extend_from_slice(b"DEBUT-SECRET");
        let at = line.as_ptr();
        reserve(&mut line, 4);
        assert_eq!((line.as_ptr(), line.capacity()), (at, 16), "assez de place");
        reserve(&mut line, 5);
        assert_eq!(line, b"DEBUT-SECRET");
        assert!(line.capacity() >= 32, "au moins le double");
    }
}
