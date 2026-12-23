//! Appels à `git`. Toute sortie de `git` est une donnée hostile (un dépôt
//! d'amont, un clone local peuvent mentir) : la sortie est bornée en
//! taille, lue comme du texte ligne à ligne sans jamais être exécutée,
//! chaque SHA et chaque nom de référence est validé. Aucune valeur n'est
//! passée à `git` sans validation : jamais de début en `-` (une valeur ne
//! devient pas une option), toujours `--` avant un dépôt ou un chemin.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::manifest::valid_sha;

/// Taille maximale d'une sortie de `git`, en octets.
pub const MAX_OUTPUT: usize = 1 << 20;
/// Nombre maximal de lignes examinées dans une sortie.
const MAX_LINES: usize = 100_000;
/// Nombre maximal de références retenues.
pub const MAX_REFS: usize = 20_000;
/// Longueur maximale d'un nom de référence.
const MAX_REF_NAME: usize = 256;
/// Longueur maximale d'une valeur passée à `git`.
const MAX_ARG: usize = 4096;

/// D'où lire l'amont d'une dépendance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Un clone local (le dépôt contient les objets : retard en commits).
    Clone(PathBuf),
    /// Une URL ou un chemin interrogé par `git ls-remote` (têtes et
    /// étiquettes seulement).
    Remote(String),
}

/// Échec d'un appel à `git`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitError(pub String);

impl core::fmt::Display for GitError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Une référence annoncée par `git`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRef {
    /// SHA.
    pub sha: String,
    /// Nom de la référence (`HEAD`, `refs/tags/v1.0.0`, `refs/tags/v1.0.0^{}`…).
    pub name: String,
}

fn valid_ref_name(name: &str) -> bool {
    (name == "HEAD" || name.starts_with("refs/"))
        && name.len() <= MAX_REF_NAME
        && name.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '.' | '_' | '/' | '+' | '@' | '^' | '{' | '}' | '~' | '-')
        })
}

/// Lit des lignes `sha<TAB>référence` (sortie de `git ls-remote` ou de
/// `git for-each-ref`) ; toute ligne invalide est ignorée.
#[must_use]
pub fn parse_ls_remote(bytes: &[u8]) -> Vec<RemoteRef> {
    let mut refs = Vec::new();
    for raw in bytes.split(|b| *b == b'\n').take(MAX_LINES) {
        let Ok(line) = core::str::from_utf8(raw) else {
            continue;
        };
        let line = line.strip_suffix('\r').unwrap_or(line);
        let Some((sha, name)) = line.split_once('\t') else {
            continue;
        };
        if valid_sha(sha) && valid_ref_name(name) {
            refs.push(RemoteRef {
                sha: sha.to_string(),
                name: name.to_string(),
            });
            if refs.len() >= MAX_REFS {
                break;
            }
        }
    }
    refs
}

/// Clé d'ordre d'une étiquette de version (`v1.2.3` ou `1.2.3`) ; `None` si
/// l'étiquette n'en est pas une (suffixe, composant vide ou énorme).
#[must_use]
pub fn version_key(tag: &str) -> Option<Vec<u64>> {
    let digits = tag.strip_prefix('v').unwrap_or(tag);
    let mut key = Vec::new();
    for part in digits.split('.') {
        if part.is_empty() || part.len() > 9 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        key.push(part.parse::<u64>().ok()?);
        if key.len() > 8 {
            return None;
        }
    }
    Some(key)
}

/// La plus haute étiquette de version parmi des références `refs/tags/…`
/// (les étiquettes annotées se citent deux fois, la forme `^{}` donnant le
/// commit) ; rend son nom court et le SHA du commit.
#[must_use]
pub fn latest_tag(refs: &[RemoteRef]) -> Option<(String, String)> {
    tags(refs)
        .into_iter()
        .max_by(|a, b| version_key(&a.0).cmp(&version_key(&b.0)))
}

/// Toutes les étiquettes de version : (nom court, SHA du commit).
#[must_use]
pub fn tags(refs: &[RemoteRef]) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for r in refs {
        let Some(rest) = r.name.strip_prefix("refs/tags/") else {
            continue;
        };
        let (name, peeled) = rest
            .strip_suffix("^{}")
            .map_or((rest, false), |n| (n, true));
        if version_key(name).is_none() {
            continue;
        }
        match found.iter_mut().find(|(n, _)| n == name) {
            Some(entry) if peeled => entry.1 = r.sha.clone(),
            Some(_) => {}
            None => found.push((name.to_string(), r.sha.clone())),
        }
    }
    found
}

/// Refuse une valeur qui ne doit pas atteindre `git` : vide, trop longue,
/// début en `-`, octet NUL ou caractère de contrôle.
///
/// # Errors
///
/// Un message dit pourquoi.
pub fn safe_arg(value: &str) -> Result<&str, GitError> {
    if value.is_empty() || value.len() > MAX_ARG {
        return Err(GitError("valeur vide ou trop longue pour git".into()));
    }
    if value.starts_with('-') {
        return Err(GitError(format!(
            "« {value} » commence par `-` : refusé (ce serait une option)"
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(GitError(
            "caractère de contrôle refusé dans une valeur passée à git".into(),
        ));
    }
    Ok(value)
}

/// Résultat d'un appel.
#[derive(Debug)]
pub struct Output {
    /// `git` a rendu le code 0.
    pub ok: bool,
    /// Sortie standard, au plus [`MAX_OUTPUT`] octets.
    pub stdout: Vec<u8>,
}

/// Lanceur de `git`.
#[derive(Debug, Clone)]
pub struct Git {
    /// Durée maximale d'un appel.
    pub timeout: Duration,
}

impl Default for Git {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(60),
        }
    }
}

impl Git {
    /// Lance `git` avec ces arguments, dans un environnement vidé (ni
    /// configuration de l'utilisateur ni invite), sans extension de
    /// protocole, sortie bornée, délai plafonné.
    ///
    /// # Errors
    ///
    /// `git` introuvable, sortie trop grosse, délai dépassé.
    pub fn run(&self, args: &[&str]) -> Result<Output, GitError> {
        let mut command = Command::new("git");
        command
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "protocol.ext.allow=never",
            ])
            .args(args)
            .env_clear()
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ALLOW_PROTOCOL", "https:file")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        let mut child = command
            .spawn()
            .map_err(|e| GitError(format!("git ne se lance pas : {e}")))?;
        let Some(mut pipe) = child.stdout.take() else {
            return Err(GitError("sortie de git indisponible".into()));
        };
        let reader = std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let limit = u64::try_from(MAX_OUTPUT)
                .unwrap_or(u64::MAX)
                .saturating_add(1);
            let _ = (&mut pipe).take(limit).read_to_end(&mut buffer);
            buffer
        });
        let deadline = Instant::now().checked_add(self.timeout);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if deadline.is_some_and(|end| Instant::now() >= end) => break None,
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => {
                    let _ = child.kill();
                    return Err(GitError(format!("attente de git : {e}")));
                }
            }
        };
        let Some(status) = status else {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            return Err(GitError(format!(
                "git n'a pas fini en {} s",
                self.timeout.as_secs()
            )));
        };
        let stdout = reader
            .join()
            .map_err(|_| GitError("lecture de la sortie de git".into()))?;
        if stdout.len() > MAX_OUTPUT {
            return Err(GitError(format!(
                "sortie de git de plus de {MAX_OUTPUT} octets : refusée"
            )));
        }
        Ok(Output {
            ok: status.success(),
            stdout,
        })
    }

    fn ok_text(&self, args: &[&str]) -> Result<String, GitError> {
        let out = self.run(args)?;
        if !out.ok {
            return Err(GitError(format!(
                "`git {}` a échoué",
                args.first().copied().unwrap_or("")
            )));
        }
        String::from_utf8(out.stdout).map_err(|_| GitError("sortie de git non UTF-8".into()))
    }

    /// Les références d'un amont (`HEAD` et étiquettes), par `git ls-remote`.
    ///
    /// # Errors
    ///
    /// Valeur refusée, `git` en échec, sortie trop grosse.
    pub fn ls_remote(&self, location: &str) -> Result<Vec<RemoteRef>, GitError> {
        let location = safe_arg(location)?;
        let out = self.run(&["ls-remote", "--", location, "HEAD", "refs/tags/*"])?;
        if !out.ok {
            return Err(GitError(format!(
                "`git ls-remote` de « {location} » a échoué"
            )));
        }
        Ok(parse_ls_remote(&out.stdout))
    }

    /// Le SHA de `HEAD` d'un clone local.
    ///
    /// # Errors
    ///
    /// Chemin refusé, `git` en échec, sortie qui n'est pas un SHA.
    pub fn clone_head(&self, clone: &Path) -> Result<String, GitError> {
        let dir = clone_arg(clone)?;
        let text = self.ok_text(&["-C", dir, "rev-parse", "--verify", "HEAD^{commit}"])?;
        let sha = text.trim();
        if valid_sha(sha) {
            Ok(sha.to_string())
        } else {
            Err(GitError("HEAD du clone n'est pas un SHA".into()))
        }
    }

    /// Vrai si le clone contient le commit.
    ///
    /// # Errors
    ///
    /// SHA ou chemin refusé, `git` introuvable.
    pub fn has_commit(&self, clone: &Path, sha: &str) -> Result<bool, GitError> {
        let dir = clone_arg(clone)?;
        if !valid_sha(sha) {
            return Err(GitError(format!("sha « {sha} » invalide")));
        }
        let spec = format!("{sha}^{{commit}}");
        Ok(self.run(&["-C", dir, "cat-file", "-e", &spec])?.ok)
    }

    /// Le nombre de commits entre `sha` et `HEAD` du clone.
    ///
    /// # Errors
    ///
    /// SHA ou chemin refusé, `git` en échec, sortie qui n'est pas un nombre.
    pub fn count_behind(&self, clone: &Path, sha: &str) -> Result<u64, GitError> {
        let dir = clone_arg(clone)?;
        if !valid_sha(sha) {
            return Err(GitError(format!("sha « {sha} » invalide")));
        }
        let range = format!("{sha}..HEAD");
        let text = self.ok_text(&["-C", dir, "rev-list", "--count", &range])?;
        let digits = text.trim();
        if digits.is_empty() || digits.len() > 12 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(GitError("nombre de commits illisible".into()));
        }
        digits
            .parse()
            .map_err(|_| GitError("nombre de commits illisible".into()))
    }

    /// Les étiquettes d'un clone local, sous la forme de `ls-remote` (le
    /// commit pointé, étiquettes annotées pelées).
    ///
    /// # Errors
    ///
    /// Chemin refusé ou `git` en échec.
    pub fn clone_tags(&self, clone: &Path) -> Result<Vec<RemoteRef>, GitError> {
        let dir = clone_arg(clone)?;
        let format =
            "%(if)%(*objectname)%(then)%(*objectname)%(else)%(objectname)%(end)%09%(refname)";
        let out = self.run(&[
            "-C",
            dir,
            "for-each-ref",
            &format!("--format={format}"),
            "refs/tags",
        ])?;
        if !out.ok {
            return Err(GitError("`git for-each-ref` a échoué".into()));
        }
        Ok(parse_ls_remote(&out.stdout))
    }
}

/// Le chemin d'un clone, validé : la racine d'un dépôt (avec `.git`, ou nu),
/// pas un dossier qui se trouve dans un autre dépôt.
fn clone_arg(clone: &Path) -> Result<&str, GitError> {
    let text = clone
        .to_str()
        .ok_or_else(|| GitError("chemin du clone non UTF-8".into()))?;
    let text = safe_arg(text)?;
    let working = clone.join(".git").exists();
    let bare = clone.join("HEAD").is_file() && clone.join("objects").is_dir();
    if working || bare {
        Ok(text)
    } else {
        Err(GitError(format!(
            "« {text} » n'est pas la racine d'un dépôt git"
        )))
    }
}
