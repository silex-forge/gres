//! Lecture textuelle de `Cargo.toml` et `Cargo.lock` : seulement les
//! dépendances git. Les deux fichiers sont des données hostiles : aucune
//! panique, bornes sur les tailles et les nombres.
//!
//! Une dépendance git doit s'écrire en table en ligne sur une seule ligne
//! (`nom = { git = "…", rev = "…" }`), forme de tous les dépôts de Silex ;
//! une autre forme est refusée avec sa ligne plutôt que lue de travers.

use crate::manifest::valid_sha;

/// Nombre maximal de sources lues dans un Cargo.lock.
const MAX_SOURCES: usize = 10_000;
/// Nombre maximal de paquets retenus par source.
const MAX_PACKAGES: usize = 32;

/// Épinglage d'une dépendance git d'un Cargo.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pin {
    /// `rev = "…"`.
    Rev(String),
    /// `tag = "…"`.
    Tag(String),
    /// `branch = "…"`.
    Branch(String),
    /// Rien : la tête de la branche par défaut.
    None,
}

/// Une dépendance git d'un Cargo.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitDep {
    /// Clé de la dépendance.
    pub key: String,
    /// URL telle qu'écrite.
    pub url: String,
    /// Épinglage.
    pub pin: Pin,
    /// Ligne (à partir de 1).
    pub line: usize,
}

/// Une source git de Cargo.lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockSource {
    /// URL telle qu'écrite.
    pub url: String,
    /// SHA résolu.
    pub sha: String,
    /// Sélecteur écrit après `?` (`rev=…`, `tag=…`, `branch=…`), vide sinon.
    pub query: String,
    /// Paquets du verrou qui tirent cette source.
    pub packages: Vec<String>,
}

/// URL comparable : sans `.git` final, sans `/` final, schéma et hôte en
/// minuscules (le chemin garde sa casse).
#[must_use]
pub fn normalize_url(url: &str) -> String {
    let (head, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_once('/').map_or((rest, ""), |(h, p)| (h, p));
            (
                format!(
                    "{}://{}",
                    scheme.to_ascii_lowercase(),
                    host.to_ascii_lowercase()
                ),
                path,
            )
        }
        None => (String::new(), url),
    };
    let mut path = path.trim_end_matches('/');
    path = path.strip_suffix(".git").unwrap_or(path);
    path = path.trim_end_matches('/');
    if head.is_empty() {
        path.to_string()
    } else {
        format!("{head}/{path}")
    }
}

/// Lit une chaîne entre guillemets (sans échappements : ceux d'un
/// Cargo.toml de Silex n'en ont pas) ; rend la chaîne et la suite.
fn quoted(text: &str) -> Option<(&str, &str)> {
    let inner = text.strip_prefix('"')?;
    let end = inner.find('"')?;
    Some((inner.get(..end)?, inner.get(end.saturating_add(1)..)?))
}

/// Le corps d'une table en ligne : ce qui est entre `{` et le `}` qui la
/// ferme, hors chaînes et listes.
fn inline_body(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('{')?;
    let mut in_string = false;
    let mut depth = 0usize;
    for (at, c) in inner.char_indices() {
        match c {
            '"' => in_string = !in_string,
            '[' if !in_string => depth = depth.saturating_add(1),
            ']' if !in_string => depth = depth.saturating_sub(1),
            '}' if !in_string && depth == 0 => return inner.get(..at),
            _ => {}
        }
    }
    None
}

/// Les éléments `clé = valeur` d'un corps de table en ligne.
fn fields(body: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut in_string = false;
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut cut = |end: usize, start: usize| {
        if let Some((key, value)) = body.get(start..end).and_then(|item| item.split_once('=')) {
            out.push((key.trim(), value.trim()));
        }
    };
    for (at, c) in body.char_indices() {
        match c {
            '"' => in_string = !in_string,
            '[' if !in_string => depth = depth.saturating_add(1),
            ']' if !in_string => depth = depth.saturating_sub(1),
            ',' if !in_string && depth == 0 => {
                cut(at, start);
                start = at.saturating_add(1);
            }
            _ => {}
        }
    }
    cut(body.len(), start);
    out
}

/// Les dépendances git d'un Cargo.toml.
///
/// # Errors
///
/// Un message (avec la ligne) si une dépendance git est écrite d'une forme
/// que cet outil ne lit pas.
pub fn scan_manifest(text: &str) -> Result<Vec<GitDep>, String> {
    let mut deps = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let number = index.saturating_add(1);
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
            continue;
        }
        let Some((key, rest)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let rest = rest.trim();
        if (key == "git" || key.ends_with(".git")) && rest.starts_with('"') {
            return Err(format!(
                "ligne {number} : dépendance git en table séparée ou en clé pointée ; l'écrire en table en ligne (`nom = {{ git = \"…\", rev = \"…\" }}`)"
            ));
        }
        if !rest.starts_with('{') {
            continue;
        }
        let Some(body) = inline_body(rest) else {
            if rest.contains("git") {
                return Err(format!(
                    "ligne {number} : table en ligne sur plusieurs lignes ou non terminée ; l'écrire sur une seule ligne"
                ));
            }
            continue;
        };
        let items = fields(body);
        let Some((_, git_value)) = items.iter().find(|(k, _)| *k == "git") else {
            continue;
        };
        let Some((url, _)) = quoted(git_value) else {
            return Err(format!(
                "ligne {number} : `git` doit être une chaîne entre guillemets"
            ));
        };
        let pick = |name: &str| {
            items
                .iter()
                .find(|(k, _)| *k == name)
                .and_then(|(_, v)| quoted(v))
                .map(|(s, _)| s.to_string())
        };
        let pin = if let Some(rev) = pick("rev") {
            Pin::Rev(rev)
        } else if let Some(tag) = pick("tag") {
            Pin::Tag(tag)
        } else if let Some(branch) = pick("branch") {
            Pin::Branch(branch)
        } else {
            Pin::None
        };
        deps.push(GitDep {
            key: key.trim_matches('"').to_string(),
            url: url.to_string(),
            pin,
            line: number,
        });
    }
    Ok(deps)
}

/// Les sources git (distinctes) d'un Cargo.lock, chacune avec le sélecteur
/// écrit après `?` et les paquets qui la tirent : pour cargo, `?tag=v1` et
/// `?rev=<sha>` sont deux sources, même au même SHA.
#[must_use]
pub fn lock_sources(text: &str) -> Vec<LockSource> {
    let mut sources: Vec<LockSource> = Vec::new();
    let mut package = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line
            .strip_prefix("name")
            .and_then(|r| r.trim_start().strip_prefix('='))
        {
            package = quoted(rest.trim())
                .map(|(name, _)| name)
                .filter(|name| {
                    !name.is_empty()
                        && name.len() <= 64
                        && name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                })
                .unwrap_or("")
                .to_string();
            continue;
        }
        let Some(rest) = line.strip_prefix("source") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let Some((value, _)) = quoted(rest.trim()) else {
            continue;
        };
        let Some(git) = value.strip_prefix("git+") else {
            continue;
        };
        let Some((left, sha)) = git.split_once('#') else {
            continue;
        };
        if !valid_sha(sha) {
            continue;
        }
        let (url, query) = left.split_once('?').unwrap_or((left, ""));
        let known = sources
            .iter()
            .position(|s| s.url == url && s.sha == sha && s.query == query);
        match known.and_then(|at| sources.get_mut(at)) {
            Some(source) => {
                if !package.is_empty()
                    && !source.packages.contains(&package)
                    && source.packages.len() < MAX_PACKAGES
                {
                    source.packages.push(package.clone());
                }
            }
            None => {
                if sources.len() >= MAX_SOURCES {
                    break;
                }
                sources.push(LockSource {
                    url: url.to_string(),
                    sha: sha.to_string(),
                    query: query.to_string(),
                    packages: if package.is_empty() {
                        Vec::new()
                    } else {
                        vec![package.clone()]
                    },
                });
            }
        }
    }
    sources
}

/// Réécrit l'épinglage des dépendances git d'URL `url` vers `new_sha` ;
/// rend le texte et le nombre de lignes changées.
///
/// # Errors
///
/// Un message si une de ces dépendances n'est pas épinglée par `rev`, ou si
/// le fichier contient une forme non lue.
pub fn rewrite_pin(text: &str, url: &str, new_sha: &str) -> Result<(String, usize), String> {
    if !valid_sha(new_sha) {
        return Err(format!("sha « {new_sha} » invalide"));
    }
    let wanted = normalize_url(url);
    let mut changes: Vec<(usize, String)> = Vec::new();
    for dep in scan_manifest(text)? {
        if normalize_url(&dep.url) != wanted {
            continue;
        }
        match dep.pin {
            Pin::Rev(old) => changes.push((dep.line, old)),
            Pin::Tag(_) | Pin::Branch(_) | Pin::None => {
                return Err(format!(
                    "ligne {} : « {} » n'est pas épinglé par `rev` ; écrire d'abord `rev = \"<sha>\"` à la place de l'étiquette ou de la branche",
                    dep.line, dep.key
                ));
            }
        }
    }
    let mut changed = 0usize;
    let out: Vec<String> = text
        .split('\n')
        .enumerate()
        .map(|(index, line)| {
            let number = index.saturating_add(1);
            match changes.iter().find(|(at, _)| *at == number) {
                Some((_, old)) if old != new_sha => {
                    changed = changed.saturating_add(1);
                    line.replacen(&format!("\"{old}\""), &format!("\"{new_sha}\""), 1)
                }
                _ => line.to_string(),
            }
        })
        .collect();
    Ok((out.join("\n"), changed))
}
