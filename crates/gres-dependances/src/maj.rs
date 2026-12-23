//! `maj <nom> [<sha>]` : avance un épinglage partout où il figure dans le
//! dépôt (manifeste, `Cargo.toml`, fichiers `*.rev`). L'outil ne lance
//! aucune construction, ne touche pas à `Cargo.lock`, ne fusionne ni ne
//! commit jamais : il prépare un plan (`plan`), l'écrit (`apply`) et dit
//! les commandes à lancer ensuite.

use std::fs;
use std::path::{Path, PathBuf};

use crate::cargo;
use crate::fsutil;
use crate::git::{self, Git, RemoteRef, Source};
use crate::manifest::{self, Dependency, valid_name, valid_sha, valid_version};
use crate::verify;

/// Taille maximale d'un fichier réécrit.
const MAX_FILE: usize = 8 * 1024 * 1024;

/// Un fichier à réécrire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    /// Chemin complet.
    pub path: PathBuf,
    /// Nouveau contenu.
    pub content: String,
}

/// Ce que `maj` ferait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Fichiers réécrits, le manifeste d'abord.
    pub writes: Vec<Write>,
    /// Commandes à lancer ensuite (verrou, porte).
    pub commands: Vec<String>,
    /// Résumé lisible.
    pub summary: Vec<String>,
}

/// Les références de l'amont et le SHA visé.
fn resolve(
    git: &Git,
    dep: &Dependency,
    wanted: Option<&str>,
    source: &Source,
) -> Result<(String, Vec<RemoteRef>), String> {
    match source {
        Source::Clone(path) => {
            let target = match wanted {
                Some(sha) => {
                    if !git.has_commit(path, sha).map_err(|e| e.to_string())? {
                        return Err(format!(
                            "sha {sha} inexistant dans le clone « {} »",
                            path.display()
                        ));
                    }
                    sha.to_string()
                }
                None => git.clone_head(path).map_err(|e| e.to_string())?,
            };
            Ok((target, git.clone_tags(path).map_err(|e| e.to_string())?))
        }
        Source::Remote(location) => {
            let refs = git.ls_remote(location).map_err(|e| e.to_string())?;
            let target = match wanted {
                Some(sha) => {
                    if !refs.iter().any(|r| r.sha == sha) {
                        return Err(format!(
                            "sha {sha} absent des références annoncées par l'amont (HEAD, étiquettes) ; donner --clone {}=<chemin> pour un SHA intermédiaire",
                            dep.name
                        ));
                    }
                    sha.to_string()
                }
                None => refs
                    .iter()
                    .find(|r| r.name == "HEAD")
                    .map(|r| r.sha.clone())
                    .ok_or_else(|| "l'amont n'annonce pas de HEAD".to_string())?,
            };
            Ok((target, refs))
        }
    }
}

/// La plus haute étiquette de version qui désigne `sha`, sans `v` initial.
fn version_of(refs: &[RemoteRef], sha: &str) -> Option<String> {
    git::tags(refs)
        .into_iter()
        .filter(|(_, tagged)| tagged == sha)
        .max_by(|a, b| git::version_key(&a.0).cmp(&git::version_key(&b.0)))
        .map(|(name, _)| name.strip_prefix('v').unwrap_or(&name).to_string())
}

fn read(root: &Path, relative: &str) -> Result<String, String> {
    fsutil::read_text(&root.join(relative), MAX_FILE).map_err(|e| format!("{relative} : {e}"))
}

/// Prépare la mise à jour de `name` sans rien écrire. Le dépôt doit d'abord
/// passer `verifier`. Sans `sha`, la tête de l'amont est visée ; sans
/// `version`, celle de l'étiquette qui désigne le SHA (sinon refus).
///
/// # Errors
///
/// Tout refus, avec sa raison.
pub fn plan(
    git: &Git,
    root: &Path,
    name: &str,
    sha: Option<&str>,
    version: Option<&str>,
    source: Option<&Source>,
) -> Result<Plan, String> {
    if !valid_name(name) {
        return Err(format!("nom « {name} » invalide"));
    }
    if let Some(sha) = sha.filter(|sha| !valid_sha(sha)) {
        return Err(format!(
            "sha « {sha} » invalide : 40 chiffres hexadécimaux minuscules attendus"
        ));
    }
    if let Some(version) = version.filter(|version| !valid_version(version)) {
        return Err(format!("version « {version} » invalide"));
    }
    verify::verify(root).map_err(|findings| {
        format!(
            "le dépôt est incohérent : lancer `gres-dependances verifier` et corriger d'abord ({})",
            findings.join(" | ")
        )
    })?;
    let (manifest, manifest_text) = verify::load(root)?;
    let dep = manifest
        .dependencies
        .iter()
        .find(|d| d.name == name)
        .ok_or_else(|| format!("dépendance « {name} » absente du manifeste"))?;
    let default = Source::Remote(dep.url.clone());
    let (target, refs) = resolve(git, dep, sha, source.unwrap_or(&default))?;
    if target == dep.sha && version.is_none_or(|v| v == dep.version) {
        return Err(format!("« {name} » est déjà à {target}"));
    }
    let new_version = match version {
        Some(version) => version.to_string(),
        None => version_of(&refs, &target).ok_or_else(|| {
            format!("aucune étiquette de version ne désigne {target} : donner --version <x>")
        })?,
    };
    let mut writes = vec![Write {
        path: root.join(verify::MANIFEST_FILE),
        content: manifest::rewrite_pin(&manifest_text, name, &target, &new_version)?,
    }];
    let mut commands: Vec<String> = Vec::new();
    for path in &dep.paths {
        if path.ends_with(".rev") {
            writes.push(Write {
                path: root.join(path),
                content: format!("{target}\n"),
            });
        } else if path.rsplit('/').next() == Some("Cargo.toml") {
            let text = read(root, path)?;
            let (content, changed) = cargo::rewrite_pin(&text, &dep.url, &target)?;
            if changed == 0 {
                return Err(format!("{path} : aucune ligne à réécrire pour « {name} »"));
            }
            writes.push(Write {
                path: root.join(path),
                content,
            });
            for found in cargo::scan_manifest(&text)? {
                let command = format!(
                    "cargo update --manifest-path {path} -p {} --precise {target}",
                    found.key
                );
                let key_ok = found
                    .key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
                if key_ok
                    && !found.key.starts_with('-')
                    && cargo::normalize_url(&found.url) == cargo::normalize_url(&dep.url)
                    && !commands.contains(&command)
                {
                    commands.push(command);
                }
            }
        }
    }
    commands.push(if root.join("check.sh").is_file() {
        "./check.sh".to_string()
    } else {
        "la porte de qualité du dépôt (aucun check.sh à la racine)".to_string()
    });
    commands.push("gres-dependances verifier".to_string());
    let summary = vec![
        format!(
            "{name} : {} ({}) -> {new_version} ({})",
            dep.version,
            short(&dep.sha),
            short(&target)
        ),
        format!(
            "fichiers réécrits : {}",
            writes
                .iter()
                .filter_map(|w| w
                    .path
                    .strip_prefix(root)
                    .ok()
                    .map(|p| p.display().to_string()))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        "Cargo.lock n'est pas touché : `verifier` refusera tant que le verrou n'est pas à jour"
            .to_string(),
        format!(
            "dépôts frères à suivre ensuite : gres-dependances ordre <dossier-des-freres> --apres {name}"
        ),
    ];
    Ok(Plan {
        writes,
        commands,
        summary,
    })
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// Écrit les fichiers du plan, chacun par un fichier temporaire voisin
/// renommé ensuite ; un lien symbolique n'est jamais suivi.
///
/// # Errors
///
/// Un message si une écriture échoue ; les fichiers déjà écrits le restent
/// (`git diff` les montre, `git checkout` les rend).
pub fn apply(plan: &Plan) -> Result<(), String> {
    for write in &plan.writes {
        let meta = fs::symlink_metadata(&write.path)
            .map_err(|e| format!("{} : {e}", write.path.display()))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!(
                "{} : pas un fichier ordinaire, écriture refusée",
                write.path.display()
            ));
        }
        let mut temporary = write.path.clone().into_os_string();
        temporary.push(".gres-tmp");
        let temporary = PathBuf::from(temporary);
        let result = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .and_then(|mut file| std::io::Write::write_all(&mut file, write.content.as_bytes()))
            .and_then(|()| fs::set_permissions(&temporary, meta.permissions()))
            .and_then(|()| fs::rename(&temporary, &write.path));
        if let Err(e) = result {
            let _ = fs::remove_file(&temporary);
            return Err(format!("{} : {e}", write.path.display()));
        }
    }
    Ok(())
}
