//! Captures d'écran : le PPM binaire (`P6`, 255 niveaux) qu'écrit
//! `screendump` de QEMU, lu comme une donnée hostile (dimensions
//! plafonnées, longueur exacte).

use crate::{Error, Result};

/// Plus grande dimension acceptée d'une capture.
pub const MAX_DIMENSION: u32 = 16_384;

/// Image de 24 bits par pixel, rangée par rangée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Largeur, en pixels.
    pub width: u32,
    /// Hauteur, en pixels.
    pub height: u32,
    /// Trois octets par pixel : rouge, vert, bleu.
    pub rgb: Vec<u8>,
}

impl Picture {
    /// Lit un PPM binaire.
    ///
    /// # Errors
    ///
    /// [`Error::Picture`] : pas un PPM `P6` à 255 niveaux, dimension nulle
    /// ou au-delà de [`MAX_DIMENSION`], pixels en nombre inexact.
    pub fn from_ppm(bytes: &[u8]) -> Result<Self> {
        let mut at = 0usize;
        let mut field = || -> Option<&str> {
            while bytes.get(at)?.is_ascii_whitespace() {
                at += 1;
            }
            let start = at;
            while !bytes.get(at)?.is_ascii_whitespace() {
                at += 1;
            }
            std::str::from_utf8(bytes.get(start..at)?).ok()
        };
        if field() != Some("P6") {
            return Err(Error::Picture("pas un PPM binaire (P6)"));
        }
        let width: u32 = field()
            .and_then(|f| f.parse().ok())
            .ok_or(Error::Picture("largeur illisible"))?;
        let height: u32 = field()
            .and_then(|f| f.parse().ok())
            .ok_or(Error::Picture("hauteur illisible"))?;
        if field() != Some("255") {
            return Err(Error::Picture("pas 255 niveaux"));
        }
        if !(1..=MAX_DIMENSION).contains(&width) || !(1..=MAX_DIMENSION).contains(&height) {
            return Err(Error::Picture("dimension nulle ou trop grande"));
        }
        // Un seul blanc sépare l'en-tête des pixels.
        let data = bytes
            .get(at + 1..)
            .ok_or(Error::Picture("pixels absents"))?;
        let len = width as usize * height as usize * 3;
        if data.len() != len {
            return Err(Error::Picture("nombre de pixels inexact"));
        }
        Ok(Self {
            width,
            height,
            rgb: data.to_vec(),
        })
    }

    /// Pixel `(x, y)` en `0xRRGGBB` ; `None` hors de l'image.
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> Option<u32> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = (y as usize * self.width as usize + x as usize) * 3;
        let p = self.rgb.get(at..at + 3)?;
        Some(u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2]))
    }

    /// Pixels qui diffèrent de `other` ; `None` si les tailles diffèrent.
    #[must_use]
    pub fn changed(&self, other: &Self) -> Option<u64> {
        if (self.width, self.height) != (other.width, other.height) {
            return None;
        }
        Some(
            self.rgb
                .chunks_exact(3)
                .zip(other.rgb.chunks_exact(3))
                .filter(|(a, b)| a != b)
                .count() as u64,
        )
    }
}
