//! La ligne de commande : `verifier`, `etat`, `maj`, `ordre`.
//!
//! Codes de sortie : 0 réussi, 1 refus (écart, manifeste illisible, cycle,
//! mise à jour refusée), 2 usage (commande ou option inconnue, valeur
//! invalide).

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::PathBuf;

use crate::git::{Git, Source, safe_arg};
use crate::manifest::{valid_name, valid_sha};
use crate::{etat, maj, ordre, verify};

const USAGE: &str = "usage :
  gres-dependances verifier [--depot DOSSIER]
  gres-dependances etat [--depot DOSSIER] [--json] [--clone NOM=CHEMIN]... [--amont NOM=URL-OU-CHEMIN]...
  gres-dependances maj [--depot DOSSIER] [--clone NOM=CHEMIN]... [--amont NOM=URL-OU-CHEMIN]... [--version V] [--simuler] NOM [SHA]
  gres-dependances ordre DOSSIER-DES-FRERES [--apres NOM]";

/// Refus de la ligne de commande (code 2).
struct Usage(String);

fn out(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

fn err(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

#[derive(Default)]
struct Options {
    depot: Option<PathBuf>,
    json: bool,
    simuler: bool,
    version: Option<String>,
    apres: Option<String>,
    clones: BTreeMap<String, Source>,
    remotes: BTreeMap<String, Source>,
    positional: Vec<String>,
}

fn named(value: &str, option: &str) -> Result<(String, String), Usage> {
    let (name, location) = value
        .split_once('=')
        .ok_or_else(|| Usage(format!("{option} : NOM=VALEUR attendu, reçu « {value} »")))?;
    if !valid_name(name) {
        return Err(Usage(format!("{option} : nom « {name} » invalide")));
    }
    safe_arg(location).map_err(|e| Usage(format!("{option} : {e}")))?;
    Ok((name.to_string(), location.to_string()))
}

fn parse(args: &[String]) -> Result<Options, Usage> {
    let mut options = Options::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = |name: &str| {
            iter.next()
                .cloned()
                .ok_or_else(|| Usage(format!("{name} attend une valeur")))
        };
        match arg.as_str() {
            "--json" => options.json = true,
            "--simuler" => options.simuler = true,
            "--depot" => {
                options.depot = Some(PathBuf::from(
                    safe_arg(&value("--depot")?).map_err(|e| Usage(e.to_string()))?,
                ))
            }
            "--version" => options.version = Some(value("--version")?),
            "--apres" => options.apres = Some(value("--apres")?),
            "--clone" => {
                let (name, path) = named(&value("--clone")?, "--clone")?;
                options
                    .clones
                    .insert(name, Source::Clone(PathBuf::from(path)));
            }
            "--amont" => {
                let (name, location) = named(&value("--amont")?, "--amont")?;
                options.remotes.insert(name, Source::Remote(location));
            }
            other if other.starts_with('-') => {
                return Err(Usage(format!("option « {other} » inconnue")));
            }
            other => options.positional.push(other.to_string()),
        }
    }
    Ok(options)
}

fn depot(options: &Options) -> PathBuf {
    options.depot.clone().unwrap_or_else(|| PathBuf::from("."))
}

fn run_verifier(options: &Options) -> i32 {
    match verify::verify(&depot(options)) {
        Ok(manifest) => {
            out(&format!(
                "dépôt cohérent : {} dépendance(s) vérifiée(s)",
                manifest.dependencies.len()
            ));
            0
        }
        Err(findings) => {
            for finding in &findings {
                err(&format!("écart : {finding}"));
            }
            err(&format!(
                "{} écart(s) : le manifeste et le dépôt ne disent pas la même chose",
                findings.len()
            ));
            1
        }
    }
}

fn run_etat(options: &Options) -> i32 {
    let (manifest, _) = match verify::load(&depot(options)) {
        Ok(loaded) => loaded,
        Err(why) => {
            err(&why);
            return 1;
        }
    };
    for name in options.clones.keys().chain(options.remotes.keys()) {
        if !manifest.dependencies.iter().any(|dep| dep.name == *name) {
            err(&format!(
                "avertissement : « {name} » (--clone ou --amont) n'est pas une dépendance du manifeste"
            ));
        }
    }
    let git = Git::default();
    let statuses: Vec<etat::Status> = manifest
        .dependencies
        .iter()
        .map(|dep| {
            etat::status(
                &git,
                dep,
                options
                    .clones
                    .get(&dep.name)
                    .or_else(|| options.remotes.get(&dep.name)),
            )
        })
        .collect();
    out(if options.json {
        etat::to_json(&statuses)
    } else {
        etat::to_text(&statuses)
    }
    .trim_end());
    0
}

fn run_maj(options: &Options) -> Result<i32, Usage> {
    let [name, rest @ ..] = options.positional.as_slice() else {
        return Err(Usage("maj : NOM attendu".into()));
    };
    if rest.len() > 1 {
        return Err(Usage("maj : trop d'arguments (NOM [SHA])".into()));
    }
    let sha = rest.first().map(String::as_str);
    if let Some(sha) = sha.filter(|sha| !valid_sha(sha)) {
        return Err(Usage(format!(
            "maj : sha « {sha} » invalide : 40 chiffres hexadécimaux minuscules attendus"
        )));
    }
    let root = depot(options);
    let source = options
        .clones
        .get(name)
        .or_else(|| options.remotes.get(name));
    let plan = match maj::plan(
        &Git::default(),
        &root,
        name,
        sha,
        options.version.as_deref(),
        source,
    ) {
        Ok(plan) => plan,
        Err(why) => {
            err(&format!("maj refusée : {why}"));
            return Ok(1);
        }
    };
    if options.simuler {
        out("simulation : rien n'est écrit");
    } else if let Err(why) = maj::apply(&plan) {
        err(&format!("maj interrompue : {why}"));
        return Ok(1);
    }
    for line in &plan.summary {
        out(line);
    }
    out("à lancer ensuite, dans l'ordre :");
    for command in &plan.commands {
        out(&format!("  {command}"));
    }
    Ok(0)
}

fn run_ordre(options: &Options) -> Result<i32, Usage> {
    let [dir] = options.positional.as_slice() else {
        return Err(Usage("ordre : DOSSIER-DES-FRERES attendu".into()));
    };
    if let Some(after) = options.apres.as_ref().filter(|after| !valid_name(after)) {
        return Err(Usage(format!("--apres : nom « {after} » invalide")));
    }
    let graph = match ordre::load_graph(std::path::Path::new(
        safe_arg(dir).map_err(|e| Usage(e.to_string()))?,
    )) {
        Ok(graph) => graph,
        Err(why) => {
            err(&why);
            return Ok(1);
        }
    };
    let order = match ordre::order(&graph) {
        Ok(order) => order,
        Err(why) => {
            err(&why);
            return Ok(1);
        }
    };
    let keep = options
        .apres
        .as_ref()
        .map(|name| ordre::dependents_of(&graph, name));
    for repo in order
        .iter()
        .filter(|repo| keep.as_ref().is_none_or(|set| set.contains(*repo)))
    {
        out(repo);
    }
    Ok(0)
}

/// Joue la commande ; rend le code de sortie.
#[must_use]
pub fn run(args: &[String]) -> i32 {
    let Some((command, rest)) = args.split_first() else {
        err(USAGE);
        return 2;
    };
    let result = parse(rest).and_then(|options| match command.as_str() {
        "verifier" => Ok(run_verifier(&options)),
        "etat" => Ok(run_etat(&options)),
        "maj" => run_maj(&options),
        "ordre" => run_ordre(&options),
        other => Err(Usage(format!("commande « {other} » inconnue"))),
    });
    result.unwrap_or_else(|Usage(why)| {
        err(&why);
        err(USAGE);
        2
    })
}
