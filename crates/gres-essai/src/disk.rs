//! Faux périphérique de blocs en mémoire, pour les essais.
//!
//! Il **fait échouer l'essai** (panique) à toute demande hors bornes : un
//! bloc au-delà du disque, une longueur qui n'est pas un nombre entier de
//! blocs, une demande vide. Le code essayé ne doit jamais faire de telles
//! demandes ; s'il en fait, c'est le défaut que l'essai cherche.
//!
//! Il garde la trace de chaque lecture et écriture (bloc, octets) et compte
//! les vidages ; il tombe en panne au N-ième appel (lecture, écriture ou
//! vidage, comptés ensemble depuis 0), ou à toute demande qui touche un
//! bloc donné.

use std::collections::BTreeMap;

/// Une panne injectée : l'appel numéro `call` (depuis 0) a échoué, sur le
/// bloc `block` (le premier demandé ; 0 pour un vidage).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    /// Numéro de l'appel.
    pub call: u64,
    /// Premier bloc demandé.
    pub block: u64,
}

/// Disque en mémoire : les blocs écrits, des zéros ailleurs.
#[derive(Debug, Clone)]
pub struct MemDisk {
    /// Octets d'un bloc.
    pub block_size: usize,
    /// Blocs du disque.
    pub blocks: u64,
    /// Blocs non nuls.
    content: BTreeMap<u64, Vec<u8>>,
    /// Lectures faites : (premier bloc, octets).
    pub reads: Vec<(u64, usize)>,
    /// Écritures faites : (premier bloc, octets).
    pub writes: Vec<(u64, usize)>,
    /// Vidages faits.
    pub flushes: u64,
    /// Appels faits (lectures, écritures, vidages, pannes comprises).
    pub calls: u64,
    /// Panne au N-ième appel (depuis 0).
    pub fail_call: Option<u64>,
    /// Panne à toute lecture ou écriture qui touche ce bloc.
    pub fail_block: Option<u64>,
}

impl MemDisk {
    /// Disque vide de `blocks` blocs de `block_size` octets.
    ///
    /// # Panics
    ///
    /// Si `block_size` est nul.
    #[must_use]
    pub fn new(block_size: usize, blocks: u64) -> Self {
        assert!(block_size > 0, "blocs de 0 octet");
        Self {
            block_size,
            blocks,
            content: BTreeMap::new(),
            reads: Vec::new(),
            writes: Vec::new(),
            flushes: 0,
            calls: 0,
            fail_call: None,
            fail_block: None,
        }
    }

    /// Une image brute, découpée en blocs (le reste d'un bloc incomplet est
    /// complété de zéros).
    #[must_use]
    pub fn from_image(image: &[u8], block_size: usize) -> Self {
        let blocks = u64::try_from(image.len().div_ceil(block_size)).unwrap_or(u64::MAX);
        let mut disk = Self::new(block_size, blocks);
        disk.put(0, image);
        disk
    }

    /// Pose `bytes` à partir du bloc `block`, complété de zéros, **sans**
    /// compter d'écriture ni pouvoir tomber en panne : c'est l'essai qui
    /// prépare le disque.
    ///
    /// # Panics
    ///
    /// Si les blocs sortent du disque.
    pub fn put(&mut self, block: u64, bytes: &[u8]) {
        for (i, chunk) in bytes.chunks(self.block_size).enumerate() {
            let at = block
                .checked_add(u64::try_from(i).unwrap_or(u64::MAX))
                .filter(|&at| at < self.blocks)
                .unwrap_or_else(|| panic!("pose hors du disque : bloc {block} + {i}"));
            let mut data = vec![0u8; self.block_size];
            data[..chunk.len()].copy_from_slice(chunk);
            if data.iter().any(|&b| b != 0) {
                self.content.insert(at, data);
            } else {
                self.content.remove(&at);
            }
        }
    }

    /// Le disque entier, en une image (attention à la taille).
    #[must_use]
    pub fn image(&self) -> Vec<u8> {
        let len = usize::try_from(self.blocks)
            .ok()
            .and_then(|blocks| blocks.checked_mul(self.block_size))
            .expect("image trop grande pour la mémoire");
        let mut image = vec![0u8; len];
        for (&block, data) in &self.content {
            let at = usize::try_from(block).unwrap_or(usize::MAX) * self.block_size;
            image[at..at + self.block_size].copy_from_slice(data);
        }
        image
    }

    /// Vérifie une demande et compte l'appel ; rend la panne si elle tombe
    /// sur cet appel.
    fn call(&mut self, block: u64, len: usize, what: &str) -> Result<u64, Fault> {
        assert!(
            len > 0 && len.is_multiple_of(self.block_size),
            "{what} de {len} octets : pas des blocs entiers de {}",
            self.block_size
        );
        let count = u64::try_from(len / self.block_size).unwrap_or(u64::MAX);
        assert!(
            block
                .checked_add(count)
                .is_some_and(|end| end <= self.blocks),
            "{what} hors du disque : {count} blocs au bloc {block}, disque de {} blocs",
            self.blocks
        );
        let call = self.next_call();
        let touched = self
            .fail_block
            .is_some_and(|bad| (block..block + count).contains(&bad));
        if self.fail_call == Some(call) || touched {
            return Err(Fault { call, block });
        }
        Ok(count)
    }

    fn next_call(&mut self) -> u64 {
        let call = self.calls;
        self.calls += 1;
        call
    }

    /// Lit les blocs qui commencent à `block` dans `buf`.
    ///
    /// # Errors
    ///
    /// La panne injectée.
    ///
    /// # Panics
    ///
    /// À toute demande hors bornes.
    pub fn read(&mut self, block: u64, buf: &mut [u8]) -> Result<(), Fault> {
        self.call(block, buf.len(), "lecture")?;
        self.reads.push((block, buf.len()));
        for (i, chunk) in buf.chunks_mut(self.block_size).enumerate() {
            match self.content.get(&(block + i as u64)) {
                Some(data) => chunk.copy_from_slice(data),
                None => chunk.fill(0),
            }
        }
        Ok(())
    }

    /// Écrit `buf` dans les blocs qui commencent à `block`.
    ///
    /// # Errors
    ///
    /// La panne injectée (rien n'est écrit).
    ///
    /// # Panics
    ///
    /// À toute demande hors bornes.
    pub fn write(&mut self, block: u64, buf: &[u8]) -> Result<(), Fault> {
        self.call(block, buf.len(), "écriture")?;
        self.writes.push((block, buf.len()));
        self.put(block, buf);
        Ok(())
    }

    /// Vide les écritures (rien à faire en mémoire : compté).
    ///
    /// # Errors
    ///
    /// La panne injectée.
    pub fn flush(&mut self) -> Result<(), Fault> {
        let call = self.next_call();
        if self.fail_call == Some(call) {
            return Err(Fault { call, block: 0 });
        }
        self.flushes += 1;
        Ok(())
    }
}
