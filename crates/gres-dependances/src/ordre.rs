//! Ordre de mise à jour en cascade d'un graphe de dépôts : les dépôts dont
//! les autres dépendent d'abord, par niveaux (tous ceux d'un même niveau
//! peuvent être mis à jour sans s'attendre), ordre alphabétique dans un
//! niveau. Un cycle est refusé et nommé.

use std::collections::{BTreeMap, BTreeSet};

/// Graphe : dépôt → dépôts dont il dépend.
pub type Graph = BTreeMap<String, BTreeSet<String>>;

/// Les dépôts, dépendances d'abord. Un dépôt cité seulement comme
/// dépendance est un nœud sans dépendance.
///
/// # Errors
///
/// Le cycle, sous la forme `cycle de dépendances entre dépôts : a -> b -> a`.
pub fn order(graph: &Graph) -> Result<Vec<String>, String> {
    let mut remaining: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (node, deps) in graph {
        remaining
            .entry(node)
            .or_default()
            .extend(deps.iter().map(String::as_str));
        for dep in deps {
            remaining.entry(dep).or_default();
        }
    }
    let mut done: BTreeSet<&str> = BTreeSet::new();
    let mut out = Vec::with_capacity(remaining.len());
    while !remaining.is_empty() {
        let level: Vec<&str> = remaining
            .iter()
            .filter(|(_, deps)| deps.iter().all(|dep| done.contains(dep)))
            .map(|(node, _)| *node)
            .collect();
        if level.is_empty() {
            return Err(format!(
                "cycle de dépendances entre dépôts : {}",
                find_cycle(&remaining)
            ));
        }
        for node in level {
            remaining.remove(node);
            done.insert(node);
            out.push(node.to_string());
        }
    }
    Ok(out)
}

/// Suit des dépendances non réglées jusqu'à retomber sur un nœud déjà vu.
fn find_cycle(remaining: &BTreeMap<&str, BTreeSet<&str>>) -> String {
    let mut path: Vec<&str> = Vec::new();
    let mut current = remaining.keys().next().copied();
    while let Some(node) = current {
        if let Some(at) = path.iter().position(|seen| *seen == node) {
            let mut cycle: Vec<&str> = path.get(at..).unwrap_or(&[]).to_vec();
            cycle.push(node);
            return cycle.join(" -> ");
        }
        path.push(node);
        current = remaining
            .get(node)
            .and_then(|deps| deps.iter().find(|dep| remaining.contains_key(*dep)))
            .copied();
    }
    path.join(" -> ")
}

/// Les dépôts qui dépendent de `name`, de près ou de loin.
#[must_use]
pub fn dependents_of(graph: &Graph, name: &str) -> BTreeSet<String> {
    let mut found: BTreeSet<String> = BTreeSet::new();
    let mut frontier: Vec<String> = vec![name.to_string()];
    while let Some(target) = frontier.pop() {
        for (node, deps) in graph {
            if deps.contains(&target) && found.insert(node.clone()) {
                frontier.push(node.clone());
            }
        }
    }
    found.remove(name);
    found
}

/// Nombre maximal de dépôts lus.
const MAX_REPOS: usize = 1000;

/// Lit le graphe des dépôts frères : chaque sous-dossier de `dir` qui a un
/// `dependances.toml` est un nœud, chaque dépendance de nature `frere` une
/// arête vers le dépôt du même nom. Un lien symbolique n'est jamais suivi.
///
/// # Errors
///
/// Dossier illisible, ou manifeste refusé (avec le nom du dépôt).
pub fn load_graph(dir: &std::path::Path) -> Result<Graph, String> {
    use crate::manifest::{self, Nature};
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("{} illisible ({e})", dir.display()))?;
    let mut repos: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{} illisible ({e})", dir.display()))?;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if let (true, Some(name)) = (kind.is_dir(), entry.file_name().to_str()) {
            repos.push(name.to_string());
        }
    }
    repos.sort();
    let mut graph = Graph::new();
    for repo in repos {
        let file = dir.join(&repo).join(crate::verify::MANIFEST_FILE);
        if std::fs::symlink_metadata(&file).is_err() {
            continue;
        }
        if graph.len() >= MAX_REPOS {
            return Err(format!("plus de {MAX_REPOS} dépôts : refusé"));
        }
        let text = crate::fsutil::read_text(&file, manifest::MAX_BYTES)
            .map_err(|e| format!("{repo} : {e}"))?;
        let parsed = manifest::parse(&text).map_err(|e| format!("{repo} : {e}"))?;
        let deps = parsed
            .dependencies
            .into_iter()
            .filter(|d| d.nature == Nature::Frere)
            .map(|d| d.name)
            .collect();
        graph.insert(repo, deps);
    }
    Ok(graph)
}
