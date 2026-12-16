//! Image FAT16 sans table de partitions (une ESP que QEMU et OVMF
//! démarrent), écrite sur l'hôte sans outil ni dépendance, et relue après
//! l'exécution.
//!
//! Le dossier que QEMU présente en volume (`fat:rw:`) ne reporte pas
//! fidèlement sur l'hôte ce que l'invité écrit : une image est un vrai
//! disque, ce que l'invité y écrit est ce que l'hôte y relit.
//!
//! Limites dites : noms courts 8.3 seulement (ceux d'une ESP :
//! `EFI/BOOT/BOOTX64.EFI`, `STARTUP.NSH`), mis en capitales ; volumes de
//! 4 à 2 048 Mio. La relecture ([`read_file`]) traite l'image comme une
//! donnée hostile (l'invité a pu y écrire n'importe quoi) : champs bornés,
//! chaînes de grappes sans boucle, taille plafonnée.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use gres_secu::{u16_le_at, u32_le_at};

use crate::{Error, Result};

/// Octets d'un secteur.
const SECTOR: usize = 512;
/// Entrées du dossier racine (32 secteurs).
const ROOT_ENTRIES: usize = 512;
/// Octets d'une entrée de dossier.
const ENTRY: usize = 32;
/// Grappes d'un volume FAT16, au moins et au plus.
const MIN_CLUSTERS: usize = 4085;
const MAX_CLUSTERS: usize = 65_524;
/// Plus long fichier relu.
pub const READ_MAX: usize = 64 << 20;
/// Date de chaque entrée (2026-12-16) : deux images des mêmes fichiers
/// sont les mêmes octets.
const DATE: u16 = ((2026 - 1980) << 9) | (12 << 5) | 16;

fn fat(why: impl Into<String>) -> Error {
    Error::Fat(why.into())
}

/// Un nom 8.3 tel que rangé dans une entrée : base sur 8, extension sur 3,
/// complétées d'espaces, en capitales.
///
/// # Errors
///
/// [`Error::Fat`] si le nom n'est pas un nom court valide.
pub fn short_name(name: &str) -> Result<[u8; 11]> {
    let upper = name.to_ascii_uppercase();
    let (base, ext) = match upper.rsplit_once('.') {
        Some((base, ext)) => (base, ext),
        None => (upper.as_str(), ""),
    };
    let valid = |part: &str| {
        part.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'()-@^_`{}~".contains(&b))
    };
    if base.is_empty() || base.len() > 8 || ext.len() > 3 || !valid(base) || !valid(ext) {
        return Err(fat(format!("« {name} » n'est pas un nom court 8.3")));
    }
    let mut out = [b' '; 11];
    out[..base.len()].copy_from_slice(base.as_bytes());
    out[8..8 + ext.len()].copy_from_slice(ext.as_bytes());
    Ok(out)
}

/// Les composants d'un chemin (`EFI/BOOT/BOOTX64.EFI`), en noms courts.
fn components(path: &str) -> Result<Vec<[u8; 11]>> {
    let parts: Vec<_> = path
        .split('/')
        .filter(|p| !p.is_empty())
        .map(short_name)
        .collect::<Result<_>>()?;
    if parts.is_empty() {
        return Err(fat(format!("chemin vide : « {path} »")));
    }
    Ok(parts)
}

#[derive(Debug, Clone)]
enum Node {
    Dir(BTreeMap<[u8; 11], Node>),
    File(Vec<u8>),
}

/// Une image FAT16 à écrire, décrite par ses fichiers.
#[derive(Debug, Clone)]
pub struct FatImage {
    bytes: u64,
    root: BTreeMap<[u8; 11], Node>,
}

/// La géométrie d'un volume.
struct Layout {
    total: usize,
    per_cluster: usize,
    fat_sectors: usize,
    clusters: usize,
}

impl Layout {
    fn of(bytes: u64) -> Result<Self> {
        let total = usize::try_from(bytes / SECTOR as u64).map_err(|_| fat("volume trop grand"))?;
        if !bytes.is_multiple_of(SECTOR as u64) {
            return Err(fat("taille qui n'est pas un nombre entier de secteurs"));
        }
        let root = ROOT_ENTRIES * ENTRY / SECTOR;
        for per_cluster in [1usize, 2, 4, 8, 16, 32, 64] {
            let mut fat_sectors = 1;
            let clusters = loop {
                let data = total
                    .checked_sub(1 + 2 * fat_sectors + root)
                    .ok_or_else(|| fat("volume trop petit"))?;
                let clusters = data / per_cluster;
                let need = ((clusters + 2) * 2).div_ceil(SECTOR);
                if need <= fat_sectors {
                    break clusters;
                }
                fat_sectors = need;
            };
            if clusters <= MAX_CLUSTERS {
                if clusters < MIN_CLUSTERS {
                    return Err(fat("volume trop petit pour FAT16 (4 Mio au moins)"));
                }
                return Ok(Self {
                    total,
                    per_cluster,
                    fat_sectors,
                    clusters,
                });
            }
        }
        Err(fat("volume trop grand pour FAT16 (2 048 Mio au plus)"))
    }

    fn cluster_bytes(&self) -> usize {
        self.per_cluster * SECTOR
    }

    fn root_at(&self) -> usize {
        (1 + 2 * self.fat_sectors) * SECTOR
    }

    fn data_at(&self) -> usize {
        self.root_at() + ROOT_ENTRIES * ENTRY
    }

    fn cluster_at(&self, cluster: usize) -> usize {
        self.data_at() + (cluster - 2) * self.cluster_bytes()
    }
}

impl FatImage {
    /// Un volume vide de `bytes` octets.
    #[must_use]
    pub fn new(bytes: u64) -> Self {
        Self {
            bytes,
            root: BTreeMap::new(),
        }
    }

    /// Ajoute le fichier `path` (dossiers créés au passage).
    ///
    /// # Errors
    ///
    /// [`Error::Fat`] : nom qui n'est pas 8.3, ou chemin qui passe par un
    /// fichier.
    pub fn file(&mut self, path: &str, data: impl Into<Vec<u8>>) -> Result<&mut Self> {
        let parts = components(path)?;
        let (name, dirs) = parts.split_last().ok_or_else(|| fat("chemin vide"))?;
        let mut dir = &mut self.root;
        for part in dirs {
            let node = dir
                .entry(*part)
                .or_insert_with(|| Node::Dir(BTreeMap::new()));
            dir = match node {
                Node::Dir(children) => children,
                Node::File(_) => return Err(fat(format!("« {path} » passe par un fichier"))),
            };
        }
        if matches!(dir.get(name), Some(Node::Dir(_))) {
            return Err(fat(format!("« {path} » est un dossier")));
        }
        dir.insert(*name, Node::File(data.into()));
        Ok(self)
    }

    /// Recopie l'arborescence du dossier `host` (dossiers et fichiers
    /// ordinaires seulement, liens refusés).
    ///
    /// # Errors
    ///
    /// [`Error::Io`], ou [`Error::Fat`] pour un nom, un lien, un fichier
    /// plus grand que le volume.
    pub fn tree(&mut self, host: &Path) -> Result<&mut Self> {
        self.copy(host, "")?;
        Ok(self)
    }

    fn copy(&mut self, host: &Path, prefix: &str) -> Result<()> {
        let entries =
            fs::read_dir(host).map_err(|e| Error::io(format!("dossier {}", host.display()), e))?;
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(format!("dossier {}", host.display()), e))?;
            let name = entry.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| fat(format!("nom non Unicode sous {}", host.display())))?;
            let path = format!("{prefix}{name}");
            let kind = entry
                .file_type()
                .map_err(|e| Error::io(format!("{}", entry.path().display()), e))?;
            if kind.is_dir() {
                self.copy(&entry.path(), &format!("{path}/"))?;
            } else if kind.is_file() {
                let len = entry.metadata().map(|m| m.len()).unwrap_or(u64::MAX);
                if len > self.bytes {
                    return Err(fat(format!("{path} : plus grand que le volume")));
                }
                let data = fs::read(entry.path())
                    .map_err(|e| Error::io(format!("{}", entry.path().display()), e))?;
                self.file(&path, data)?;
            } else {
                return Err(fat(format!("{path} : ni dossier ni fichier ordinaire")));
            }
        }
        Ok(())
    }

    /// Les octets de l'image.
    ///
    /// # Errors
    ///
    /// [`Error::Fat`] : taille de volume hors des bornes, fichiers qui n'y
    /// tiennent pas.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let layout = Layout::of(self.bytes)?;
        let mut image = vec![0u8; layout.total * SECTOR];
        boot_sector(&layout, &mut image[..SECTOR]);
        let mut fat_table = vec![0u16; layout.clusters + 2];
        fat_table[0] = 0xFFF8;
        fat_table[1] = 0xFFFF;
        let mut next = 2usize;
        let root = write_dir(
            &layout,
            &mut image,
            &mut fat_table,
            &mut next,
            &self.root,
            None,
        )?;
        let root_at = layout.root_at();
        image[root_at..root_at + root.len()].copy_from_slice(&root);
        for copy in 0..2 {
            let at = (1 + copy * layout.fat_sectors) * SECTOR;
            for (i, entry) in fat_table.iter().enumerate() {
                image[at + 2 * i..at + 2 * i + 2].copy_from_slice(&entry.to_le_bytes());
            }
        }
        Ok(image)
    }

    /// Écrit l'image dans le fichier `path` (remplacé s'il existe).
    ///
    /// # Errors
    ///
    /// Voir [`Self::to_bytes`] ; [`Error::Io`].
    pub fn write(&self, path: &Path) -> Result<()> {
        let bytes = self.to_bytes()?;
        fs::write(path, bytes).map_err(|e| Error::io(format!("image {}", path.display()), e))
    }
}

fn boot_sector(layout: &Layout, sector: &mut [u8]) {
    sector[..3].copy_from_slice(&[0xEB, 0x3C, 0x90]);
    sector[3..11].copy_from_slice(b"SILEX   ");
    sector[11..13].copy_from_slice(&(SECTOR as u16).to_le_bytes());
    sector[13] = layout.per_cluster as u8;
    sector[14..16].copy_from_slice(&1u16.to_le_bytes());
    sector[16] = 2;
    sector[17..19].copy_from_slice(&(ROOT_ENTRIES as u16).to_le_bytes());
    match u16::try_from(layout.total) {
        Ok(total) => sector[19..21].copy_from_slice(&total.to_le_bytes()),
        Err(_) => sector[32..36].copy_from_slice(&(layout.total as u32).to_le_bytes()),
    }
    sector[21] = 0xF8;
    sector[22..24].copy_from_slice(&(layout.fat_sectors as u16).to_le_bytes());
    sector[24..26].copy_from_slice(&63u16.to_le_bytes());
    sector[26..28].copy_from_slice(&255u16.to_le_bytes());
    sector[36] = 0x80;
    sector[38] = 0x29;
    sector[39..43].copy_from_slice(&0x51_1E_C5_00u32.to_le_bytes());
    // Pas d'étiquette : sans entrée d'étiquette dans la racine, `fsck.fat`
    // refuserait celle du secteur d'amorçage.
    sector[43..54].copy_from_slice(b"NO NAME    ");
    sector[54..62].copy_from_slice(b"FAT16   ");
    sector[510..512].copy_from_slice(&[0x55, 0xAA]);
}

fn entry(name: &[u8; 11], attr: u8, cluster: usize, size: usize) -> [u8; ENTRY] {
    let mut e = [0u8; ENTRY];
    e[..11].copy_from_slice(name);
    e[11] = attr;
    e[16..18].copy_from_slice(&DATE.to_le_bytes());
    e[18..20].copy_from_slice(&DATE.to_le_bytes());
    e[24..26].copy_from_slice(&DATE.to_le_bytes());
    e[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
    e[28..32].copy_from_slice(&(size as u32).to_le_bytes());
    e
}

/// Réserve `count` grappes à la suite et les chaîne ; rend la première (0
/// si `count` est nul).
fn allocate(layout: &Layout, table: &mut [u16], next: &mut usize, count: usize) -> Result<usize> {
    if count == 0 {
        return Ok(0);
    }
    let first = *next;
    let end = first
        .checked_add(count)
        .filter(|&end| end <= layout.clusters + 2)
        .ok_or_else(|| fat("les fichiers ne tiennent pas dans le volume"))?;
    // Chaque grappe montre la suivante ; la dernière clôt la chaîne.
    for (cluster, link) in (first..end).zip(&mut table[first..end]) {
        *link = if cluster + 1 == end {
            0xFFFF
        } else {
            (cluster + 1) as u16
        };
    }
    *next = end;
    Ok(first)
}

/// Écrit le contenu du dossier `children` (fichiers et sous-dossiers) ;
/// rend les octets de ses entrées. `own` : ses grappes et celles de son
/// parent (`None` pour la racine).
fn write_dir(
    layout: &Layout,
    image: &mut [u8],
    table: &mut [u16],
    next: &mut usize,
    children: &BTreeMap<[u8; 11], Node>,
    own: Option<(usize, usize)>,
) -> Result<Vec<u8>> {
    let mut entries = Vec::new();
    if let Some((me, parent)) = own {
        entries.extend_from_slice(&entry(b".          ", 0x10, me, 0));
        entries.extend_from_slice(&entry(b"..         ", 0x10, parent, 0));
    } else if children.len() > ROOT_ENTRIES {
        return Err(fat("plus de 512 entrées à la racine"));
    }
    let cb = layout.cluster_bytes();
    for (name, node) in children {
        match node {
            Node::File(data) => {
                let first = allocate(layout, table, next, data.len().div_ceil(cb))?;
                if first != 0 {
                    let at = layout.cluster_at(first);
                    image[at..at + data.len()].copy_from_slice(data);
                }
                entries.extend_from_slice(&entry(name, 0x20, first, data.len()));
            }
            Node::Dir(grand) => {
                let count = ((grand.len() + 2) * ENTRY).div_ceil(cb);
                let first = allocate(layout, table, next, count)?;
                let parent = own.map_or(0, |(me, _)| me);
                let bytes = write_dir(layout, image, table, next, grand, Some((first, parent)))?;
                let at = layout.cluster_at(first);
                image[at..at + bytes.len()].copy_from_slice(&bytes);
                entries.extend_from_slice(&entry(name, 0x10, first, 0));
            }
        }
    }
    Ok(entries)
}

/// Le volume relu : géométrie vérifiée.
struct Volume<'a> {
    image: &'a [u8],
    cluster_bytes: usize,
    fat_at: usize,
    root_at: usize,
    root_entries: usize,
    data_at: usize,
    clusters: usize,
}

impl<'a> Volume<'a> {
    fn open(image: &'a [u8]) -> Result<Self> {
        let bad = |why: &str| fat(format!("volume illisible : {why}"));
        let field16 = |at| {
            u16_le_at(image, at)
                .map(usize::from)
                .map_err(|_| bad("trop court"))
        };
        let sector = field16(11)?;
        let per_cluster = usize::from(*image.get(13).ok_or_else(|| bad("trop court"))?);
        let reserved = field16(14)?;
        let fats = usize::from(*image.get(16).ok_or_else(|| bad("trop court"))?);
        let root_entries = field16(17)?;
        let total16 = field16(19)?;
        let fat_sectors = field16(22)?;
        let total = if total16 == 0 {
            u32_le_at(image, 32)
                .ok()
                .and_then(|t| usize::try_from(t).ok())
                .ok_or_else(|| bad("trop court"))?
        } else {
            total16
        };
        if !matches!(sector, 512 | 1024 | 2048 | 4096)
            || !per_cluster.is_power_of_two()
            || reserved == 0
            || fats == 0
            || fat_sectors == 0
        {
            return Err(bad("géométrie impossible (ou pas FAT12/16)"));
        }
        let root_sectors = (root_entries * ENTRY).div_ceil(sector);
        let data_sector = reserved
            .checked_add(fats.checked_mul(fat_sectors).ok_or_else(|| bad("FAT"))?)
            .and_then(|s| s.checked_add(root_sectors))
            .ok_or_else(|| bad("FAT"))?;
        let clusters = total
            .checked_sub(data_sector)
            .ok_or_else(|| bad("zones plus grandes que le volume"))?
            / per_cluster;
        let need = total.checked_mul(sector).ok_or_else(|| bad("taille"))?;
        if !(MIN_CLUSTERS..=MAX_CLUSTERS).contains(&clusters) {
            return Err(bad("pas un volume FAT16"));
        }
        if image.len() < need || fat_sectors * sector < (clusters + 2) * 2 {
            return Err(bad("image plus courte que le volume, ou FAT trop courte"));
        }
        Ok(Self {
            image,
            cluster_bytes: per_cluster * sector,
            fat_at: reserved * sector,
            root_at: (reserved + fats * fat_sectors) * sector,
            root_entries,
            data_at: data_sector * sector,
            clusters,
        })
    }

    /// Les grappes de la chaîne qui commence à `first`, sans boucle.
    fn chain(&self, first: usize) -> Result<Vec<usize>> {
        let mut chain = Vec::new();
        let mut cluster = first;
        while (2..self.clusters + 2).contains(&cluster) {
            if chain.len() > self.clusters {
                return Err(fat("chaîne de grappes qui boucle"));
            }
            chain.push(cluster);
            cluster = usize::from(
                u16_le_at(self.image, self.fat_at + 2 * cluster)
                    .map_err(|_| fat("FAT hors de l'image"))?,
            );
        }
        if cluster < 0xFFF8 && !chain.is_empty() {
            return Err(fat("chaîne de grappes rompue"));
        }
        Ok(chain)
    }

    fn cluster(&self, cluster: usize) -> Result<&'a [u8]> {
        let at = self.data_at + (cluster - 2) * self.cluster_bytes;
        self.image
            .get(at..at + self.cluster_bytes)
            .ok_or_else(|| fat("grappe hors de l'image"))
    }

    /// Les entrées d'un dossier : la racine (`None`) ou une chaîne.
    fn dir(&self, first: Option<usize>) -> Result<Vec<u8>> {
        match first {
            None => {
                let end = self.root_at + self.root_entries * ENTRY;
                Ok(self
                    .image
                    .get(self.root_at..end)
                    .ok_or_else(|| fat("racine hors de l'image"))?
                    .to_vec())
            }
            Some(first) => {
                let mut bytes = Vec::new();
                for cluster in self.chain(first)? {
                    bytes.extend_from_slice(self.cluster(cluster)?);
                }
                Ok(bytes)
            }
        }
    }
}

/// Le fichier `path` de l'image FAT16 `image` ; `None` s'il n'y est pas.
///
/// # Errors
///
/// [`Error::Fat`] : volume illisible, chemin qui n'est pas 8.3, fichier
/// plus long que [`READ_MAX`] ou que sa chaîne de grappes.
pub fn read_file(image: &[u8], path: &str) -> Result<Option<Vec<u8>>> {
    let volume = Volume::open(image)?;
    let parts = components(path)?;
    let mut dir: Option<usize> = None;
    for (i, part) in parts.iter().enumerate() {
        let entries = volume.dir(dir)?;
        let found = entries
            .chunks_exact(ENTRY)
            .take_while(|e| e[0] != 0)
            // Ni nom long, ni étiquette ; une entrée effacée (0xE5) ne peut
            // pas porter un nom 8.3 valide : la comparaison l'écarte.
            .filter(|e| e[11] & 0x0F != 0x0F && e[11] & 0x08 == 0)
            .find(|e| &e[..11] == part);
        let Some(e) = found else {
            return Ok(None);
        };
        let cluster = usize::from(u16_le_at(e, 26).map_err(|_| fat("entrée"))?);
        let is_dir = e[11] & 0x10 != 0;
        let last = i + 1 == parts.len();
        if !last {
            if !is_dir {
                return Ok(None);
            }
            dir = Some(cluster);
            continue;
        }
        if is_dir {
            return Err(fat(format!("« {path} » est un dossier")));
        }
        let size = usize::try_from(u32_le_at(e, 28).map_err(|_| fat("entrée"))?)
            .map_err(|_| fat("taille"))?;
        if size > READ_MAX {
            return Err(fat(format!("« {path} » : plus de {READ_MAX} octets")));
        }
        let mut data = Vec::with_capacity(size);
        if size > 0 {
            for c in volume.chain(cluster)? {
                data.extend_from_slice(volume.cluster(c)?);
                if data.len() >= size {
                    break;
                }
            }
        }
        if data.len() < size {
            return Err(fat(format!("« {path} » : plus long que ses grappes")));
        }
        data.truncate(size);
        return Ok(Some(data));
    }
    Ok(None)
}
