//! Le manifeste `dependances.toml` : format et analyse stricte.
//!
//! Le format est un sous-ensemble volontairement étroit de TOML (une
//! dépendance par table `[[dependance]]`, des chaînes entre guillemets, un
//! entier, une liste de chaînes sur une seule ligne) : toute autre forme,
//! tout champ inconnu, tout doublon est refusé avec la ligne en cause. Le
//! fichier est une donnée hostile : taille, longueur de ligne, nombres de
//! dépendances et de chemins sont bornés.
//!
//! ```toml
//! format = 1
//! licence_depot = "MIT OR Apache-2.0"
//!
//! [[dependance]]
//! nom = "gres"                                  # nom du dépôt pour un frère
//! url = "https://github.com/silex-forge/gres"   # https, sans « .git » final
//! sha = "a01418032cce52f65f500a68e2e8333540590ce4"  # 40 chiffres hexa
//! version = "0.4.1"                             # lisible, à titre d'information
//! licence = "MIT OR Apache-2.0"                 # expression SPDX
//! nature = "frere"  # frere | copie | porte | programme-separe | outil
//! chemins = ["Cargo.toml"]                      # où l'épinglage figure
//! correctifs = "toolchain/patches"              # facultatif
//! ```

use crate::spdx;

/// Version du format.
pub const FORMAT: u32 = 1;
/// Taille maximale du fichier, en octets.
pub const MAX_BYTES: usize = 256 * 1024;
/// Longueur maximale d'une ligne, en octets.
pub const MAX_LINE: usize = 4096;
/// Nombre maximal de dépendances.
pub const MAX_DEPENDENCIES: usize = 256;
/// Nombre maximal de chemins par dépendance.
pub const MAX_PATHS: usize = 64;
/// Longueur maximale d'une chaîne, en octets.
const MAX_STRING: usize = 512;

/// Nature d'une dépendance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nature {
    /// Dépôt frère de Silex.
    Frere,
    /// Code copié d'un amont.
    Copie,
    /// Code porté d'un amont.
    Porte,
    /// Programme séparé, jamais lié ni copié.
    ProgrammeSepare,
    /// Outil de construction ou d'essai.
    Outil,
}

impl Nature {
    /// Le mot du manifeste.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Frere => "frere",
            Self::Copie => "copie",
            Self::Porte => "porte",
            Self::ProgrammeSepare => "programme-separe",
            Self::Outil => "outil",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        [
            Self::Frere,
            Self::Copie,
            Self::Porte,
            Self::ProgrammeSepare,
            Self::Outil,
        ]
        .into_iter()
        .find(|nature| nature.word() == word)
    }
}

/// Une dépendance déclarée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// Nom (celui du dépôt, pour un frère).
    pub name: String,
    /// URL https de l'amont.
    pub url: String,
    /// SHA complet du commit épinglé.
    pub sha: String,
    /// Version lisible.
    pub version: String,
    /// Licence SPDX.
    pub licence: String,
    /// Nature.
    pub nature: Nature,
    /// Chemins du dépôt où l'épinglage figure ou s'applique.
    pub paths: Vec<String>,
    /// Dossier de correctifs éventuel.
    pub patches: Option<String>,
}

/// Un manifeste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// Licence du dépôt lui-même.
    pub repo_licence: String,
    /// Dépendances, dans l'ordre du fichier.
    pub dependencies: Vec<Dependency>,
}

/// Refus de l'analyse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestError {
    /// Ligne (à partir de 1), 0 si le refus ne tient pas à une ligne.
    pub line: usize,
    /// Message.
    pub message: String,
}

impl core::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "ligne {} : {}", self.line, self.message)
    }
}

fn fail<T>(line: usize, message: impl Into<String>) -> Result<T, ManifestError> {
    Err(ManifestError {
        line,
        message: message.into(),
    })
}

// --- validations (aussi utilisées avant de passer une valeur à `git`)

/// Vrai pour un SHA de 40 chiffres hexadécimaux minuscules.
#[must_use]
pub fn valid_sha(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Vrai pour un nom de dépendance : lettres, chiffres, `.`, `_`, `-`, de 1
/// à 64 caractères, le premier alphanumérique (jamais `-` : un nom ne peut
/// pas devenir une option).
#[must_use]
pub fn valid_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && text.len() <= 64
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Vrai pour une version lisible : de 1 à 64 caractères parmi les lettres,
/// chiffres, `.`, `_`, `+`, `-`.
#[must_use]
pub fn valid_version(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// Vrai pour `https://hôte/chemin` : hôte en lettres, chiffres, `.` et `-`,
/// segments en lettres, chiffres, `.`, `_`, `-`, jamais `.` ni `..`, ni
/// identifiants, ni port, ni requête ; sans `.git` ni `/` final.
#[must_use]
pub fn valid_url(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("https://") else {
        return false;
    };
    if text.len() > 200 {
        return false;
    }
    let mut parts = rest.split('/');
    let host = parts.next().unwrap_or("");
    let host_ok = !host.is_empty()
        && !host.starts_with(['.', '-'])
        && !host.contains("..")
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    let segments: Vec<&str> = parts.collect();
    host_ok
        && !segments.is_empty()
        && segments.iter().all(|s| {
            !s.is_empty()
                && *s != "."
                && *s != ".."
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        })
        && !text.ends_with(".git")
}

/// Vrai pour un chemin relatif au dépôt : composants non vides, jamais `.`
/// ni `..`, jamais absolu, ni `\`, ni espace, ni début en `-`.
#[must_use]
pub fn valid_path(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 256
        && !text.starts_with('-')
        && text.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '@'))
        })
}

// --- lecture des valeurs

enum Value {
    Text(String),
    Number(u64),
    List(Vec<String>),
}

/// Lit une chaîne entre guillemets au début de `text` ; rend la chaîne et
/// ce qui suit le guillemet fermant.
fn read_string(text: &str) -> Result<(String, &str), String> {
    let mut chars = text.char_indices();
    if chars.next().map(|(_, c)| c) != Some('"') {
        return Err("chaîne entre guillemets attendue".into());
    }
    let mut out = String::new();
    let mut escaped = false;
    for (at, c) in chars {
        if escaped {
            match c {
                '"' | '\\' => out.push(c),
                _ => {
                    return Err(format!(
                        "échappement `\\{c}` non géré (seuls `\\\"` et `\\\\` le sont)"
                    ));
                }
            }
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return Ok((out, text.get(at.saturating_add(1)..).unwrap_or("")));
        } else if c.is_control() {
            return Err("caractère de contrôle dans une chaîne".into());
        } else {
            out.push(c);
        }
        if out.len() > MAX_STRING {
            return Err(format!("chaîne de plus de {MAX_STRING} octets"));
        }
    }
    Err("chaîne non terminée (guillemet fermant absent)".into())
}

fn read_value(text: &str) -> Result<(Value, &str), String> {
    let text = text.trim_start();
    match text.chars().next() {
        Some('"') => read_string(text).map(|(s, rest)| (Value::Text(s), rest)),
        Some('[') => {
            let mut rest = text.get(1..).unwrap_or("").trim_start();
            let mut items = Vec::new();
            loop {
                if let Some(after) = rest.strip_prefix(']') {
                    return Ok((Value::List(items), after));
                }
                if rest.is_empty() {
                    return Err("liste non terminée (`]` absent)".into());
                }
                let (item, after) = read_string(rest)?;
                items.push(item);
                if items.len() > MAX_PATHS {
                    return Err(format!("plus de {MAX_PATHS} éléments"));
                }
                let after = after.trim_start();
                rest = if let Some(next) = after.strip_prefix(',') {
                    next.trim_start()
                } else if after.starts_with(']') {
                    after
                } else {
                    return Err("`,` ou `]` attendu dans la liste".into());
                };
            }
        }
        Some(c) if c.is_ascii_digit() => {
            let end = text
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(text.len());
            let digits = text.get(..end).unwrap_or("");
            let number = digits
                .parse::<u64>()
                .map_err(|_| "entier trop grand".to_string())?;
            Ok((Value::Number(number), text.get(end..).unwrap_or("")))
        }
        _ => Err("valeur illisible (chaîne, entier ou liste de chaînes attendus)".into()),
    }
}

/// Après une valeur : rien, ou un commentaire.
fn only_comment(rest: &str) -> bool {
    let rest = rest.trim();
    rest.is_empty() || rest.starts_with('#')
}

fn text_of(key: &str, value: Value) -> Result<String, String> {
    match value {
        Value::Text(text) => Ok(text),
        _ => Err(format!("`{key}` : chaîne entre guillemets attendue")),
    }
}

// --- analyse

#[derive(Default)]
struct Raw {
    line: usize,
    name: Option<String>,
    url: Option<String>,
    sha: Option<String>,
    version: Option<String>,
    licence: Option<String>,
    nature: Option<Nature>,
    paths: Option<Vec<String>>,
    patches: Option<String>,
}

fn set_once<T>(
    slot: &mut Option<T>,
    key: &str,
    value: T,
    line: usize,
) -> Result<(), ManifestError> {
    if slot.is_some() {
        return fail(line, format!("`{key}` écrit deux fois"));
    }
    *slot = Some(value);
    Ok(())
}

fn set_field(raw: &mut Raw, key: &str, value: Value, line: usize) -> Result<(), ManifestError> {
    let wrap = |message: String| ManifestError { line, message };
    match key {
        "nom" => {
            let text = text_of(key, value).map_err(wrap)?;
            if !valid_name(&text) {
                return fail(
                    line,
                    format!(
                        "`nom` « {text} » invalide (lettres, chiffres, `.`, `_`, `-`, premier caractère alphanumérique, 64 au plus)"
                    ),
                );
            }
            set_once(&mut raw.name, key, text, line)
        }
        "url" => {
            let text = text_of(key, value).map_err(wrap)?;
            if !valid_url(&text) {
                return fail(
                    line,
                    format!(
                        "`url` « {text} » invalide (https://hôte/chemin, sans identifiants, port, requête, `.git` ni `/` final)"
                    ),
                );
            }
            set_once(&mut raw.url, key, text, line)
        }
        "sha" => {
            let text = text_of(key, value).map_err(wrap)?;
            if !valid_sha(&text) {
                return fail(
                    line,
                    format!(
                        "`sha` « {text} » invalide : 40 chiffres hexadécimaux minuscules attendus, jamais une branche, une étiquette ni un SHA court"
                    ),
                );
            }
            set_once(&mut raw.sha, key, text, line)
        }
        "version" => {
            let text = text_of(key, value).map_err(wrap)?;
            if !valid_version(&text) {
                return fail(
                    line,
                    format!(
                        "`version` « {text} » invalide (lettres, chiffres, `.`, `_`, `+`, `-`, 64 au plus)"
                    ),
                );
            }
            set_once(&mut raw.version, key, text, line)
        }
        "licence" => {
            let text = text_of(key, value).map_err(wrap)?;
            if let Err(why) = spdx::parse(&text) {
                return fail(line, format!("`licence` « {text} » invalide : {why}"));
            }
            set_once(&mut raw.licence, key, text, line)
        }
        "nature" => {
            let text = text_of(key, value).map_err(wrap)?;
            let Some(nature) = Nature::from_word(&text) else {
                return fail(
                    line,
                    format!(
                        "`nature` « {text} » inconnue (frere, copie, porte, programme-separe, outil)"
                    ),
                );
            };
            set_once(&mut raw.nature, key, nature, line)
        }
        "chemins" => {
            let Value::List(list) = value else {
                return fail(line, "`chemins` : liste de chaînes attendue");
            };
            if list.is_empty() {
                return fail(line, "`chemins` : au moins un chemin attendu");
            }
            if let Some(bad) = list.iter().find(|path| !valid_path(path)) {
                return fail(
                    line,
                    format!(
                        "`chemins` : chemin « {bad} » invalide (relatif au dépôt, sans `..`, sans `.`, sans espace, sans `/` initial ni final)"
                    ),
                );
            }
            set_once(&mut raw.paths, key, list, line)
        }
        "correctifs" => {
            let text = text_of(key, value).map_err(wrap)?;
            if !valid_path(&text) {
                return fail(line, format!("`correctifs` : chemin « {text} » invalide"));
            }
            set_once(&mut raw.patches, key, text, line)
        }
        other => fail(line, format!("champ `{other}` inconnu dans [[dependance]]")),
    }
}

fn finish(raw: Raw) -> Result<Dependency, ManifestError> {
    let who = raw.name.clone().unwrap_or_else(|| "?".into());
    let missing = |field: &str| ManifestError {
        line: raw.line,
        message: format!("dépendance « {who} » : champ `{field}` absent"),
    };
    Ok(Dependency {
        name: raw.name.clone().ok_or_else(|| missing("nom"))?,
        url: raw.url.clone().ok_or_else(|| missing("url"))?,
        sha: raw.sha.clone().ok_or_else(|| missing("sha"))?,
        version: raw.version.clone().ok_or_else(|| missing("version"))?,
        licence: raw.licence.clone().ok_or_else(|| missing("licence"))?,
        nature: raw.nature.ok_or_else(|| missing("nature"))?,
        paths: raw.paths.clone().ok_or_else(|| missing("chemins"))?,
        patches: raw.patches,
    })
}

/// Analyse le texte d'un manifeste.
///
/// # Errors
///
/// Le premier refus rencontré, avec sa ligne.
pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
    if text.len() > MAX_BYTES {
        return fail(0, format!("fichier trop gros (plus de {MAX_BYTES} octets)"));
    }
    if text.contains('\0') {
        return fail(0, "octet NUL interdit");
    }
    let mut format: Option<u64> = None;
    let mut repo_licence: Option<String> = None;
    let mut raws: Vec<Raw> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let number = index.saturating_add(1);
        if line.len() > MAX_LINE {
            return fail(
                number,
                format!("ligne trop longue (plus de {MAX_LINE} octets)"),
            );
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            let header = trimmed.split('#').next().unwrap_or("").trim();
            if header != "[[dependance]]" {
                return fail(
                    number,
                    format!("table `{header}` inconnue (seule `[[dependance]]` existe)"),
                );
            }
            if raws.len() >= MAX_DEPENDENCIES {
                return fail(number, format!("plus de {MAX_DEPENDENCIES} dépendances"));
            }
            raws.push(Raw {
                line: number,
                ..Raw::default()
            });
            continue;
        }
        let Some((key, rest)) = trimmed.split_once('=') else {
            return fail(number, "`=` attendu (clé = valeur)");
        };
        let key = key.trim();
        let (value, after) = match read_value(rest) {
            Ok(read) => read,
            Err(why) => return fail(number, format!("`{key}` : {why}")),
        };
        if !only_comment(after) {
            return fail(number, format!("`{key}` : texte inattendu après la valeur"));
        }
        match raws.last_mut() {
            Some(raw) => set_field(raw, key, value, number)?,
            None => match (key, value) {
                ("format", Value::Number(n)) => set_once(&mut format, key, n, number)?,
                ("format", _) => return fail(number, "`format` : entier attendu"),
                ("licence_depot", Value::Text(licence)) => {
                    if let Err(why) = spdx::parse(&licence) {
                        return fail(
                            number,
                            format!("`licence_depot` « {licence} » invalide : {why}"),
                        );
                    }
                    set_once(&mut repo_licence, key, licence, number)?;
                }
                ("licence_depot", _) => return fail(number, "`licence_depot` : chaîne attendue"),
                (other, _) => {
                    return fail(
                        number,
                        format!("champ `{other}` inconnu avant la première [[dependance]]"),
                    );
                }
            },
        }
    }
    if format != Some(u64::from(FORMAT)) {
        return fail(
            0,
            format!(
                "`format = {FORMAT}` absent ou différent (ce manifeste est lu en format {FORMAT})"
            ),
        );
    }
    let Some(repo_licence) = repo_licence else {
        return fail(
            0,
            "`licence_depot` absent (la licence du dépôt, expression SPDX)",
        );
    };
    if raws.is_empty() {
        return fail(
            0,
            "aucune dépendance déclarée (écrire au moins une [[dependance]])",
        );
    }
    let mut dependencies: Vec<Dependency> = Vec::new();
    for raw in raws {
        let line = raw.line;
        let dep = finish(raw)?;
        if dependencies.iter().any(|other| other.name == dep.name) {
            return fail(line, format!("nom « {} » déclaré deux fois", dep.name));
        }
        if let Some(other) = dependencies.iter().find(|other| {
            crate::cargo::normalize_url(&other.url) == crate::cargo::normalize_url(&dep.url)
        }) {
            return fail(
                line,
                format!("url « {} » déjà déclarée par « {} »", dep.url, other.name),
            );
        }
        dependencies.push(dep);
    }
    Ok(Manifest {
        repo_licence,
        dependencies,
    })
}

// --- réécriture ciblée

/// Remplace la valeur de la ligne `clé = "…"` en gardant l'indentation et
/// ce qui suit la chaîne (commentaire).
fn replace_value(line: &str, key: &str, new: &str) -> String {
    let indent_len = line.len().saturating_sub(line.trim_start().len());
    let indent = line.get(..indent_len).unwrap_or("");
    let after = line
        .split_once('=')
        .and_then(|(_, rest)| read_string(rest.trim_start()).ok())
        .map_or("", |(_, rest)| rest);
    format!("{indent}{key} = \"{new}\"{after}")
}

/// Réécrit le SHA et la version de la dépendance `name`, le reste du texte
/// (commentaires, mise en forme, fins de ligne) intact.
///
/// # Errors
///
/// Un message si le manifeste est illisible, la dépendance absente ou une
/// valeur invalide.
pub fn rewrite_pin(text: &str, name: &str, sha: &str, version: &str) -> Result<String, String> {
    if !valid_sha(sha) {
        return Err(format!(
            "sha « {sha} » invalide : 40 chiffres hexadécimaux minuscules attendus"
        ));
    }
    if !valid_version(version) {
        return Err(format!("version « {version} » invalide"));
    }
    let manifest = parse(text).map_err(|e| e.to_string())?;
    if !manifest.dependencies.iter().any(|dep| dep.name == name) {
        return Err(format!("dépendance « {name} » absente du manifeste"));
    }
    // Les blocs : chaque ligne sait à quelle dépendance elle appartient.
    let lines: Vec<&str> = text.split('\n').collect();
    let mut block_of: Vec<Option<usize>> = Vec::with_capacity(lines.len());
    let mut block: Option<usize> = None;
    let mut names: Vec<Option<String>> = Vec::new();
    for line in &lines {
        if line.trim().split('#').next().unwrap_or("").trim() == "[[dependance]]" {
            names.push(None);
            block = Some(names.len().saturating_sub(1));
        } else if let (Some(at), Some((key, rest))) = (block, line.split_once('='))
            && key.trim() == "nom"
            && let Some(slot) = names.get_mut(at)
        {
            *slot = read_string(rest.trim_start()).ok().map(|(n, _)| n);
        }
        block_of.push(block);
    }
    let out: Vec<String> = lines
        .iter()
        .zip(&block_of)
        .map(|(line, block)| {
            let mine = block
                .and_then(|at| names.get(at))
                .is_some_and(|n| n.as_deref() == Some(name));
            let key = line.split_once('=').map(|(key, _)| key.trim());
            match key {
                Some("sha") if mine => replace_value(line, "sha", sha),
                Some("version") if mine => replace_value(line, "version", version),
                _ => (*line).to_string(),
            }
        })
        .collect();
    Ok(out.join("\n"))
}
