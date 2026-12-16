//! Données hostiles : ce qu'un disque abîmé, un fil malveillant ou un
//! micrologiciel bogué peuvent donner à lire.

use crate::Rng;

/// Longueurs et valeurs absurdes : bornes de chaque largeur, puissances de
/// deux et leurs voisines, celles qui débordent quand on les additionne ou
/// les multiplie.
pub const ABSURD: [u64; 20] = [
    0,
    1,
    2,
    0x7F,
    0x80,
    0xFF,
    0x100,
    0x7FFF,
    0xFFFF,
    0x1_0000,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFF,
    0x1_0000_0000,
    0x7FFF_FFFF_FFFF_FFFF,
    0x8000_0000_0000_0000,
    u64::MAX - 1,
    u64::MAX,
    u64::MAX / 2 + 1,
    u64::MAX / 4096 + 1,
];

/// Une valeur absurde, tronquée à `bits` bits (8, 16, 32 ou 64).
pub fn absurd(rng: &mut Rng, bits: u32) -> u64 {
    let value = rng.pick(&ABSURD);
    match bits {
        0 => 0,
        64.. => value,
        _ => value & (u64::MAX >> (64 - bits)),
    }
}

/// Une valeur près de `around` : elle-même ou à quelques unités, de part
/// et d'autre (les erreurs d'une unité aux bornes).
pub fn near(rng: &mut Rng, around: u64) -> u64 {
    let delta = rng.below(4);
    if rng.chance(1, 2) {
        around.saturating_add(delta)
    } else {
        around.saturating_sub(delta)
    }
}

/// Les octets coupés à une longueur prise au hasard, plus courte (rien si
/// `bytes` est vide).
#[must_use]
pub fn truncated(rng: &mut Rng, bytes: &[u8]) -> Vec<u8> {
    bytes[..rng.index(bytes.len())].to_vec()
}

/// Retourne un bit pris au hasard dans `bytes[range]` ; rend sa position
/// (octet, bit), ou `None` si la plage est vide.
pub fn flip_bit(
    rng: &mut Rng,
    bytes: &mut [u8],
    range: std::ops::Range<usize>,
) -> Option<(usize, u32)> {
    let range = range.start.min(bytes.len())..range.end.min(bytes.len());
    if range.is_empty() {
        return None;
    }
    let at = range.start + rng.index(range.len());
    let bit = u32::try_from(rng.below(8)).unwrap_or(0);
    bytes[at] ^= 1 << bit;
    Some((at, bit))
}

/// Remplace un champ de `len` octets (1, 2, 4 ou 8, petit-boutiste) à
/// `at` par une valeur absurde ; rien si le champ sort de `bytes`.
pub fn absurd_field(rng: &mut Rng, bytes: &mut [u8], at: usize, len: usize) {
    let bits = u32::try_from(len.saturating_mul(8)).unwrap_or(64);
    let value = absurd(rng, bits).to_le_bytes();
    if let Some(field) = at.checked_add(len).and_then(|end| bytes.get_mut(at..end)) {
        field.copy_from_slice(&value[..len.min(8)]);
    }
}

/// Une somme fausse : toujours différente de `sum`, parfois d'un seul bit.
pub fn false_sum(rng: &mut Rng, sum: u32) -> u32 {
    let mask = if rng.chance(1, 2) {
        1 << rng.below(32)
    } else {
        u32::try_from(rng.next_u64() >> 32).unwrap_or(1) | 1
    };
    sum ^ mask
}
