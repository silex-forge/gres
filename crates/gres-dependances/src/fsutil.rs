//! Lecture prudente du système de fichiers : fichiers ordinaires seuls, ni
//! lien symbolique, taille bornée, UTF-8.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

/// Dossiers jamais parcourus : constructions, historique, copies.
const SKIPPED_DIRS: [&str; 5] = ["target", ".git", "freres", "node_modules", ".superpowers"];
/// Profondeur maximale du parcours.
const MAX_DEPTH: usize = 12;
/// Nombre maximal d'entrées examinées.
const MAX_ENTRIES: usize = 50_000;

/// Lit un fichier ordinaire de `max` octets au plus, en UTF-8.
pub(crate) fn read_text(path: &Path, max: usize) -> Result<String, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("illisible ({e})"))?;
    if meta.file_type().is_symlink() {
        return Err("lien symbolique refusé (jamais suivi)".into());
    }
    if !meta.is_file() {
        return Err("n'est pas un fichier ordinaire".into());
    }
    if meta.len() > u64::try_from(max).unwrap_or(u64::MAX) {
        return Err(format!("fichier trop gros (plus de {max} octets)"));
    }
    let mut bytes = Vec::new();
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    File::open(path)
        .and_then(|file| file.take(limit).read_to_end(&mut bytes))
        .map_err(|e| format!("illisible ({e})"))?;
    if bytes.len() > max {
        return Err(format!("fichier trop gros (plus de {max} octets)"));
    }
    String::from_utf8(bytes).map_err(|_| "n'est pas de l'UTF-8".to_string())
}

/// Les `Cargo.toml` et les `*.rev` du dépôt, chemins relatifs avec `/`.
pub(crate) fn walk(root: &Path) -> Result<(Vec<String>, Vec<String>), String> {
    let mut manifests = Vec::new();
    let mut revs = Vec::new();
    let mut stack: Vec<(std::path::PathBuf, String, usize)> =
        vec![(root.to_path_buf(), String::new(), 0)];
    let mut seen = 0usize;
    while let Some((dir, prefix, depth)) = stack.pop() {
        let entries =
            fs::read_dir(&dir).map_err(|e| format!("{} illisible ({e})", dir.display()))?;
        let mut names: Vec<(String, bool)> = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| format!("{} illisible ({e})", dir.display()))?;
            seen = seen.saturating_add(1);
            if seen > MAX_ENTRIES {
                return Err(format!(
                    "arbre de plus de {MAX_ENTRIES} entrées : parcours refusé"
                ));
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            names.push((name, kind.is_dir()));
        }
        names.sort();
        for (name, is_dir) in names {
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if is_dir {
                if !SKIPPED_DIRS.contains(&name.as_str()) && depth < MAX_DEPTH {
                    stack.push((dir.join(&name), relative, depth.saturating_add(1)));
                }
            } else if name == "Cargo.toml" {
                manifests.push(relative);
            } else if name.ends_with(".rev") {
                revs.push(relative);
            }
        }
    }
    manifests.sort();
    revs.sort();
    Ok((manifests, revs))
}
