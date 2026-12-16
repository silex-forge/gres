//! Localisation du micrologiciel OVMF (UEFI pour QEMU).
//!
//! Si les deux variables d'environnement du projet (`<PRÉFIXE>_OVMF_CODE`
//! et `<PRÉFIXE>_OVMF_VARS`) sont définies, elles seules comptent : un
//! fichier absent est une erreur qui le nomme, jamais remplacé en silence ;
//! une seule des deux définie est une erreur aussi. Sinon, le premier
//! couple connu dont les deux fichiers existent.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

/// Couples (code, variables) connus, essayés dans cet ordre : Arch Linux
/// (`edk2-ovmf`), Debian et Ubuntu (`ovmf`), Fedora (`edk2-ovmf`).
pub const KNOWN_PATHS: [(&str, &str); 3] = [
    (
        "/usr/share/edk2/x64/OVMF_CODE.4m.fd",
        "/usr/share/edk2/x64/OVMF_VARS.4m.fd",
    ),
    (
        "/usr/share/OVMF/OVMF_CODE_4M.fd",
        "/usr/share/OVMF/OVMF_VARS_4M.fd",
    ),
    (
        "/usr/share/edk2/ovmf/OVMF_CODE.fd",
        "/usr/share/edk2/ovmf/OVMF_VARS.fd",
    ),
];

/// Fichiers du micrologiciel : code (lecture seule) et modèle de variables
/// (copié avant chaque démarrage).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ovmf {
    /// Code, en lecture seule.
    pub code: PathBuf,
    /// Modèle des variables.
    pub vars: PathBuf,
}

/// OVMF introuvable, ou désigné à tort par l'environnement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OvmfError {
    /// Aucun couple connu trouvé.
    NotFound {
        /// Chemins essayés.
        searched: Vec<PathBuf>,
        /// Les deux variables qui permettent d'en désigner un autre.
        variables: (String, String),
    },
    /// Une seule des deux variables est définie.
    Incomplete {
        /// Celle qui l'est.
        set: String,
        /// Celle qui ne l'est pas.
        unset: String,
    },
    /// Les variables désignent des fichiers absents : (variable, chemin).
    Missing(Vec<(String, PathBuf)>),
}

impl fmt::Display for OvmfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound {
                searched,
                variables,
            } => {
                writeln!(f, "micrologiciel OVMF introuvable ; chemins essayés :")?;
                for path in searched {
                    writeln!(f, "  {}", path.display())?;
                }
                write!(
                    f,
                    "définir {} et {} pour indiquer un autre emplacement",
                    variables.0, variables.1
                )
            }
            Self::Incomplete { set, unset } => write!(
                f,
                "{set} est définie mais pas {unset} : définir les deux, ou aucune"
            ),
            Self::Missing(missing) => {
                for (i, (name, path)) in missing.iter().enumerate() {
                    if i > 0 {
                        writeln!(f)?;
                    }
                    write!(f, "{name} désigne un fichier absent : {}", path.display())?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for OvmfError {}

impl Ovmf {
    /// Cherche OVMF pour le projet `prefix` (`GALET`, `BASALTE`, `SILEX`…),
    /// dans l'environnement du processus et le système de fichiers.
    ///
    /// # Errors
    ///
    /// [`OvmfError`].
    pub fn locate(prefix: &str) -> Result<Self, OvmfError> {
        Self::locate_with(prefix, &|name| std::env::var_os(name), &|path| {
            path.is_file()
        })
    }

    /// La même recherche, environnement (valeurs brutes, comme
    /// `std::env::var_os`) et système de fichiers injectés.
    ///
    /// # Errors
    ///
    /// [`OvmfError`].
    pub fn locate_with(
        prefix: &str,
        env: &dyn Fn(&str) -> Option<OsString>,
        exists: &dyn Fn(&Path) -> bool,
    ) -> Result<Self, OvmfError> {
        let code_var = format!("{prefix}_OVMF_CODE");
        let vars_var = format!("{prefix}_OVMF_VARS");
        match (env(&code_var), env(&vars_var)) {
            (Some(code), Some(vars)) => {
                let (code, vars) = (PathBuf::from(code), PathBuf::from(vars));
                let missing: Vec<_> = [(&code_var, &code), (&vars_var, &vars)]
                    .into_iter()
                    .filter(|(_, path)| !exists(path))
                    .map(|(name, path)| (name.clone(), path.clone()))
                    .collect();
                return if missing.is_empty() {
                    Ok(Self { code, vars })
                } else {
                    Err(OvmfError::Missing(missing))
                };
            }
            (Some(_), None) => {
                return Err(OvmfError::Incomplete {
                    set: code_var,
                    unset: vars_var,
                });
            }
            (None, Some(_)) => {
                return Err(OvmfError::Incomplete {
                    set: vars_var,
                    unset: code_var,
                });
            }
            (None, None) => {}
        }
        KNOWN_PATHS
            .iter()
            .map(|(code, vars)| (PathBuf::from(code), PathBuf::from(vars)))
            .find(|(code, vars)| exists(code) && exists(vars))
            .map(|(code, vars)| Self { code, vars })
            .ok_or_else(|| OvmfError::NotFound {
                searched: KNOWN_PATHS
                    .iter()
                    .flat_map(|(code, vars)| [PathBuf::from(code), PathBuf::from(vars)])
                    .collect(),
                variables: (code_var, vars_var),
            })
    }
}
