//! `verifier` : le manifeste est-il cohérent avec ce que le dépôt contient
//! vraiment (Cargo.toml, Cargo.lock, fichiers `*.rev`) ? Tout écart est
//! refusé ; tous les écarts sont rapportés d'un coup.

use std::fs;
use std::path::Path;

use crate::cargo::{self, Pin};
use crate::fsutil;
use crate::manifest::{self, Dependency, MAX_BYTES, Manifest, Nature};
use crate::spdx;

/// Taille maximale d'un fichier `*.rev`.
const MAX_REV: usize = 1024;
/// Taille maximale d'un Cargo.toml ou d'un Cargo.lock.
const MAX_CARGO: usize = 8 * 1024 * 1024;

/// Nom du manifeste, à la racine du dépôt.
pub const MANIFEST_FILE: &str = "dependances.toml";

/// Lit et analyse le manifeste d'un dépôt.
///
/// # Errors
///
/// Un message qui nomme le fichier.
pub fn load(root: &Path) -> Result<(Manifest, String), String> {
    let text = fsutil::read_text(&root.join(MANIFEST_FILE), MAX_BYTES)
        .map_err(|e| format!("{MANIFEST_FILE} : {e}"))?;
    let manifest = manifest::parse(&text).map_err(|e| format!("{MANIFEST_FILE} : {e}"))?;
    Ok((manifest, text))
}

fn same_url(a: &str, b: &str) -> bool {
    cargo::normalize_url(a) == cargo::normalize_url(b)
}

/// Vérifie le dépôt `root`.
///
/// # Errors
///
/// Tous les écarts, un message par écart.
pub fn verify(root: &Path) -> Result<Manifest, Vec<String>> {
    let (manifest, _) = load(root).map_err(|e| vec![e])?;
    let mut findings: Vec<String> = Vec::new();
    let depot_copyleft =
        spdx::parse(&manifest.repo_licence).is_ok_and(|e| spdx::forces_copyleft(&e));
    for dep in &manifest.dependencies {
        check_dependency(root, dep, &mut findings);
        if !depot_copyleft
            && dep.nature != Nature::ProgrammeSepare
            && spdx::parse(&dep.licence).is_ok_and(|e| spdx::forces_copyleft(&e))
        {
            findings.push(format!(
                "{} : licence {} (copyleft) incompatible avec le dépôt ({}) ; seule la nature `programme-separe` le permet",
                dep.name, dep.licence, manifest.repo_licence
            ));
        }
    }
    check_undeclared(root, &manifest, &mut findings);
    findings.dedup();
    if findings.is_empty() {
        Ok(manifest)
    } else {
        Err(findings)
    }
}

fn check_dependency(root: &Path, dep: &Dependency, findings: &mut Vec<String>) {
    for path in &dep.paths {
        let full = root.join(path);
        match fs::symlink_metadata(&full) {
            Err(_) => {
                findings.push(format!("{} : chemin « {path} » absent du dépôt", dep.name));
                continue;
            }
            Ok(meta) if meta.file_type().is_symlink() => {
                findings.push(format!(
                    "{} : chemin « {path} » est un lien symbolique : refusé",
                    dep.name
                ));
                continue;
            }
            Ok(_) => {}
        }
        if path.ends_with(".rev") {
            match fsutil::read_text(&full, MAX_REV) {
                Ok(text) if text.trim() == dep.sha => {}
                Ok(text) => findings.push(format!(
                    "{path} : dit « {} », le manifeste épingle {} à {}",
                    text.trim().chars().take(60).collect::<String>(),
                    dep.name,
                    dep.sha
                )),
                Err(why) => findings.push(format!("{path} : {why}")),
            }
        } else if path.rsplit('/').next() == Some("Cargo.toml") {
            check_cargo(root, path, dep, findings);
        }
    }
    if let Some(patches) = &dep.patches {
        match fs::symlink_metadata(root.join(patches)) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            _ => findings.push(format!(
                "{} : dossier de correctifs « {patches} » absent ou invalide",
                dep.name
            )),
        }
    }
}

fn check_cargo(root: &Path, path: &str, dep: &Dependency, findings: &mut Vec<String>) {
    let text = match fsutil::read_text(&root.join(path), MAX_CARGO) {
        Ok(text) => text,
        Err(why) => {
            findings.push(format!("{path} : {why}"));
            return;
        }
    };
    let found: Vec<_> = match cargo::scan_manifest(&text) {
        Ok(all) => all
            .into_iter()
            .filter(|d| same_url(&d.url, &dep.url))
            .collect(),
        Err(why) => {
            findings.push(format!("{path} : {why}"));
            return;
        }
    };
    if found.is_empty() {
        findings.push(format!(
            "{path} : aucune dépendance git vers {} (manifeste : {})",
            dep.url, dep.name
        ));
        return;
    }
    for d in &found {
        match &d.pin {
            Pin::Rev(rev) if *rev == dep.sha => {}
            Pin::Rev(rev) => findings.push(format!(
                "{path} ligne {} : « {} » épinglé à {rev}, le manifeste épingle {} à {}",
                d.line, d.key, dep.name, dep.sha
            )),
            Pin::Tag(tag) => findings.push(format!(
                "{path} ligne {} : « {} » épinglé par l'étiquette {tag}, jamais par une étiquette seule ; écrire `rev = \"{}\"`",
                d.line, d.key, dep.sha
            )),
            Pin::Branch(branch) => findings.push(format!(
                "{path} ligne {} : « {} » suit la branche {branch}, jamais une branche ; écrire `rev = \"{}\"`",
                d.line, d.key, dep.sha
            )),
            Pin::None => findings.push(format!(
                "{path} ligne {} : « {} » n'est épinglé par aucun `rev` ; écrire `rev = \"{}\"`",
                d.line, d.key, dep.sha
            )),
        }
    }
    check_lock(root, path, dep, findings);
}

/// Le Cargo.lock le plus proche (dossier du Cargo.toml, puis parents
/// jusqu'à la racine) cite l'URL, et seulement au SHA du manifeste.
fn check_lock(root: &Path, path: &str, dep: &Dependency, findings: &mut Vec<String>) {
    let mut dir = path
        .rsplit_once('/')
        .map_or("", |(parent, _)| parent)
        .to_string();
    let lock = loop {
        let candidate = if dir.is_empty() {
            "Cargo.lock".to_string()
        } else {
            format!("{dir}/Cargo.lock")
        };
        if fs::symlink_metadata(root.join(&candidate)).is_ok() {
            break candidate;
        }
        if dir.is_empty() {
            findings.push(format!(
                "{path} : Cargo.lock introuvable (ni dans son dossier ni dans un parent)"
            ));
            return;
        }
        dir = dir
            .rsplit_once('/')
            .map_or(String::new(), |(parent, _)| parent.to_string());
    };
    let text = match fsutil::read_text(&root.join(&lock), MAX_CARGO) {
        Ok(text) => text,
        Err(why) => {
            findings.push(format!("{lock} : {why}"));
            return;
        }
    };
    let sources: Vec<_> = cargo::lock_sources(&text)
        .into_iter()
        .filter(|s| same_url(&s.url, &dep.url))
        .collect();
    if sources.is_empty() {
        findings.push(format!(
            "{lock} : ne cite pas {} (verrou périmé : le mettre à jour)",
            dep.url
        ));
    }
    // Deux révisions d'un même amont dans le verrou : deux copies de ses
    // crates (par exemple deux `gres-gpt`), l'une venue d'une dépendance
    // transitive épinglée ailleurs.
    let mut distinct: Vec<&str> = sources.iter().map(|s| s.sha.as_str()).collect();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.len() > 1 {
        let count = if distinct.len() == 2 {
            "deux".to_string()
        } else {
            distinct.len().to_string()
        };
        findings.push(format!(
            "{lock} : {} est résolu à {count} révisions ({}) : plusieurs copies de ses crates dans le graphe ; aligner les épinglages, y compris ceux des dépendances transitives (le manifeste épingle {} à {})",
            dep.url,
            distinct.join(", "),
            dep.name,
            dep.sha
        ));
    }
    // Une même révision prise par deux sélecteurs (`tag` et `rev`, `branch`
    // et `rev`) : cargo y voit deux sources, donc deux copies liées.
    let mut by_sha: Vec<&str> = sources.iter().map(|s| s.sha.as_str()).collect();
    by_sha.sort_unstable();
    by_sha.dedup();
    for sha in by_sha {
        let same: Vec<_> = sources.iter().filter(|s| s.sha == sha).collect();
        if same.len() > 1 {
            let count = if same.len() == 2 {
                "deux".to_string()
            } else {
                same.len().to_string()
            };
            let list: Vec<String> = same
                .iter()
                .map(|s| {
                    let selector = if s.query.is_empty() {
                        String::new()
                    } else {
                        format!("?{}", s.query)
                    };
                    format!("`{}{selector}` ({})", s.url, s.packages.join(", "))
                })
                .collect();
            findings.push(format!(
                "{lock} : {count} sources distinctes pour la même révision {sha} : {} ; cargo en fait {count} dépôts, donc {count} copies liées des crates de {}. À changer : n'épingler cet amont que par `rev = \"{sha}\"`, partout ; la forme `tag` ou `branch` se trouve dans le Cargo.toml de ce dépôt (signalé plus haut) ou dans celui du frère qui tire ces paquets (`cargo tree -i <paquet>`), à corriger chez lui puis à republier",
                list.join(" et "),
                dep.name
            ));
        }
    }
    for source in sources.iter().filter(|s| s.sha != dep.sha) {
        findings.push(format!(
            "{lock} : {} résolu à {}, le manifeste épingle {} à {}",
            dep.url, source.sha, dep.name, dep.sha
        ));
    }
}

/// Tout Cargo.toml qui a une dépendance git et tout `*.rev` du dépôt
/// doivent être déclarés.
fn check_undeclared(root: &Path, manifest: &Manifest, findings: &mut Vec<String>) {
    let (manifests, revs) = match fsutil::walk(root) {
        Ok(found) => found,
        Err(why) => {
            findings.push(why);
            return;
        }
    };
    for rel in manifests {
        let text = match fsutil::read_text(&root.join(&rel), MAX_CARGO) {
            Ok(text) => text,
            Err(why) => {
                findings.push(format!("{rel} : {why}"));
                continue;
            }
        };
        let deps = match cargo::scan_manifest(&text) {
            Ok(deps) => deps,
            Err(why) => {
                findings.push(format!("{rel} : {why}"));
                continue;
            }
        };
        for d in deps {
            let declared = manifest
                .dependencies
                .iter()
                .any(|m| same_url(&m.url, &d.url) && m.paths.contains(&rel));
            if !declared {
                findings.push(format!(
                    "{rel} ligne {} : dépendance git « {} » ({}) non déclarée dans {MANIFEST_FILE} (son chemin doit figurer dans `chemins`)",
                    d.line, d.key, d.url
                ));
            }
        }
    }
    for rel in revs {
        if !manifest.dependencies.iter().any(|m| m.paths.contains(&rel)) {
            findings.push(format!("{rel} : fichier .rev non déclaré dans {MANIFEST_FILE} (l'ajouter aux `chemins` de sa dépendance)"));
        }
    }
}
