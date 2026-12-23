//! `etat` : le retard de chaque dépendance sur son amont, d'après un clone
//! local (retard en commits) ou `git ls-remote` (tête et étiquettes). Une
//! valeur impossible à établir est `None` avec la raison dans `note` :
//! jamais d'arrêt, jamais de panique.

use core::fmt::Write as _;

use crate::git::{self, Git, RemoteRef, Source};
use crate::json;
use crate::manifest::{Dependency, Nature};

/// État d'une dépendance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// Nom.
    pub name: String,
    /// URL déclarée.
    pub url: String,
    /// SHA épinglé.
    pub sha: String,
    /// Version déclarée.
    pub version: String,
    /// Nature.
    pub nature: Nature,
    /// SHA de la tête de l'amont.
    pub head: Option<String>,
    /// Commits de retard (clone local seulement).
    pub behind: Option<u64>,
    /// Dernière version taguée.
    pub latest_tag: Option<String>,
    /// L'épinglage est la tête de l'amont.
    pub up_to_date: Option<bool>,
    /// Une version taguée plus récente que celle déclarée existe.
    pub newer_tag: Option<bool>,
    /// Pourquoi une valeur manque.
    pub note: Option<String>,
}

fn newer(latest: &str, declared: &str) -> Option<bool> {
    Some(git::version_key(latest)? > git::version_key(declared)?)
}

/// L'état d'une dépendance. Sans `source`, l'URL du manifeste est
/// interrogée par `git ls-remote` (réseau).
#[must_use]
pub fn status(git: &Git, dep: &Dependency, source: Option<&Source>) -> Status {
    let mut status = Status {
        name: dep.name.clone(),
        url: dep.url.clone(),
        sha: dep.sha.clone(),
        version: dep.version.clone(),
        nature: dep.nature,
        head: None,
        behind: None,
        latest_tag: None,
        up_to_date: None,
        newer_tag: None,
        note: None,
    };
    let mut notes: Vec<String> = Vec::new();
    let default = Source::Remote(dep.url.clone());
    let refs: Option<Vec<RemoteRef>> = match source.unwrap_or(&default) {
        Source::Clone(path) => {
            match git.clone_head(path) {
                Ok(head) => status.head = Some(head),
                Err(e) => notes.push(format!("tête illisible : {e}")),
            }
            if status.head.is_some() {
                match git.has_commit(path, &dep.sha) {
                    Ok(true) => match git.count_behind(path, &dep.sha) {
                        Ok(n) => status.behind = Some(n),
                        Err(e) => notes.push(format!("retard illisible : {e}")),
                    },
                    Ok(false) => notes.push(format!(
                        "SHA épinglé absent du clone (lancer `git fetch` dans le clone) : {}",
                        dep.sha
                    )),
                    Err(e) => notes.push(format!("clone illisible : {e}")),
                }
            }
            match git.clone_tags(path) {
                Ok(tags) => Some(tags),
                Err(e) => {
                    notes.push(format!("étiquettes illisibles : {e}"));
                    None
                }
            }
        }
        Source::Remote(location) => match git.ls_remote(location) {
            Ok(refs) => {
                status.head = refs
                    .iter()
                    .find(|r| r.name == "HEAD")
                    .map(|r| r.sha.clone());
                if status.head.is_none() {
                    notes.push("l'amont n'annonce pas de HEAD".into());
                }
                notes.push(
                    "retard en commits inconnu sans clone local (option --clone nom=chemin)".into(),
                );
                Some(refs)
            }
            Err(e) => {
                notes.push(format!("amont illisible : {e}"));
                None
            }
        },
    };
    if let Some(refs) = refs {
        status.latest_tag = git::latest_tag(&refs).map(|(name, _)| name);
        status.newer_tag = status
            .latest_tag
            .as_deref()
            .and_then(|latest| newer(latest, &dep.version));
    }
    if let Some(head) = &status.head {
        status.up_to_date = Some(*head == dep.sha);
    }
    if !notes.is_empty() {
        status.note = Some(notes.join(" ; "));
    }
    status
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// Sortie texte : une ligne par dépendance, ses notes dessous.
#[must_use]
pub fn to_text(all: &[Status]) -> String {
    let mut out = String::new();
    for s in all {
        let lag = match (s.up_to_date, s.behind) {
            (Some(true), _) => "à jour".to_string(),
            (_, Some(1)) => "en retard de 1 commit".to_string(),
            (_, Some(n)) => format!("en retard de {n} commits"),
            (Some(false), None) => "en retard (commits inconnus)".to_string(),
            (None, None) => "retard inconnu".to_string(),
        };
        let tag = match (&s.latest_tag, s.newer_tag) {
            (Some(tag), Some(true)) => format!(
                "dernière version taguée {tag} (plus récente que {})",
                s.version
            ),
            (Some(tag), _) => format!("dernière version taguée {tag}"),
            (None, _) => "aucune version taguée connue".to_string(),
        };
        // Écrire dans une `String` ne peut pas échouer.
        let _ = writeln!(
            out,
            "{} [{}] {} @ {} : {lag} ; {tag}",
            s.name,
            s.nature.word(),
            s.version,
            short(&s.sha)
        );
        if let Some(note) = &s.note {
            let _ = writeln!(out, "  ! {note}");
        }
    }
    out
}

fn number(value: Option<u64>) -> String {
    value.map_or_else(|| "null".to_string(), |n| n.to_string())
}

fn boolean(value: Option<bool>) -> String {
    value.map_or_else(|| "null".to_string(), |b| b.to_string())
}

/// Sortie JSON : un tableau d'objets, une clé par ligne.
#[must_use]
pub fn to_json(all: &[Status]) -> String {
    let mut out = String::from("[\n");
    for (index, s) in all.iter().enumerate() {
        let fields = [
            ("nom", json::string(&s.name)),
            ("url", json::string(&s.url)),
            ("nature", json::string(s.nature.word())),
            ("sha", json::string(&s.sha)),
            ("version", json::string(&s.version)),
            ("tete", json::optional(s.head.as_deref())),
            ("retard_commits", number(s.behind)),
            ("derniere_version", json::optional(s.latest_tag.as_deref())),
            ("a_jour", boolean(s.up_to_date)),
            ("version_plus_recente", boolean(s.newer_tag)),
            ("note", json::optional(s.note.as_deref())),
        ];
        out.push_str("  {\n");
        for (at, (key, value)) in fields.iter().enumerate() {
            let comma = if at.saturating_add(1) < fields.len() {
                ","
            } else {
                ""
            };
            let _ = writeln!(out, "    \"{key}\": {value}{comma}");
        }
        out.push_str(if index.saturating_add(1) < all.len() {
            "  },\n"
        } else {
            "  }\n"
        });
    }
    out.push_str("]\n");
    out
}
