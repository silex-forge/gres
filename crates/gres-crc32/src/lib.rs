//! CRC-32 de la norme IEEE 802.3 : la somme de la GPT, de zlib, d'Ethernet.
//!
//! Polynôme réfléchi `0xEDB8_8320`, valeur initiale et finale inversées.
//! Le calcul est fait **bit à bit** : quelques dizaines d'octets de code,
//! pas de table de 1 Kio dans le binaire. Les données sommées par les
//! briques de Grès sont petites (un en-tête, une table de partitions de
//! 16 Kio) ; qui somme des mégaoctets prendra une autre brique.
#![no_std]
#![forbid(unsafe_code)]

/// Polynôme de la norme, réfléchi.
const POLYNOMIAL: u32 = 0xEDB8_8320;

/// Somme en cours, pour des données reçues par morceaux.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crc32(u32);

impl Crc32 {
    /// Somme de rien encore.
    #[must_use]
    pub const fn new() -> Self {
        Self(u32::MAX)
    }

    /// Ajoute `bytes` à la somme.
    pub fn update(&mut self, bytes: &[u8]) {
        let mut crc = self.0;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                // Tous les bits à un si le bit sortant vaut un.
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (POLYNOMIAL & mask);
            }
        }
        self.0 = crc;
    }

    /// La somme des morceaux reçus, mis bout à bout.
    #[must_use]
    pub const fn finish(self) -> u32 {
        !self.0
    }
}

impl Default for Crc32 {
    fn default() -> Self {
        Self::new()
    }
}

/// Somme CRC-32 de `bytes`, d'un coup.
#[must_use]
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut sum = Crc32::new();
    sum.update(bytes);
    sum.finish()
}
