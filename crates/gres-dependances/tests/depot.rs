//! Les essais qui touchent le disque et lancent `git` : dépôts jetables
//! créés ici (dans le dossier temporaire du banc d'essai de Cargo), amonts
//! locaux, cas hostiles. Aucun accès réseau. Hors Miri (processus).

#![cfg(not(miri))]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use gres_dependances::etat::{self, Status};
use gres_dependances::git::{Git, Source};
use gres_dependances::manifest;
use gres_dependances::{maj, ordre, verify};

const URL: &str = "https://github.com/silex-forge/gres";
const URL_B: &str = "https://github.com/silex-forge/basalte";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dependances-{name}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=essai",
            "-c",
            "user.email=essai@example.org",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} : {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// Un amont local : `commits` commits vides ; renvoie son dossier et les SHA.
fn upstream(name: &str, commits: usize) -> (PathBuf, Vec<String>) {
    let dir = scratch(name);
    git(&dir, &["init", "-q"]);
    let mut shas = Vec::new();
    for i in 0..commits {
        git(
            &dir,
            &[
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                &format!("commit {i}"),
            ],
        );
        shas.push(git(&dir, &["rev-parse", "HEAD"]));
    }
    (dir, shas)
}

fn manifest_text(sha: &str, version: &str, licence: &str, nature: &str, extra: &str) -> String {
    format!(
        r#"format = 1
licence_depot = "MIT OR Apache-2.0"

[[dependance]]
nom = "gres"
url = "{URL}"
sha = "{sha}"
version = "{version}"
licence = "{licence}"
nature = "{nature}"
chemins = ["Cargo.toml", "services/x/Cargo.toml"]

[[dependance]]
nom = "basalte"
url = "{URL_B}"
sha = "{sha}"
version = "0.33.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["basalte.rev"]
{extra}"#
    )
}

/// Un dépôt cohérent : deux Cargo.toml (gres), un basalte.rev, un Cargo.lock.
fn depot(name: &str, sha: &str) -> PathBuf {
    let root = scratch(name);
    fs::create_dir_all(root.join("services/x")).unwrap();
    fs::create_dir_all(root.join("target/debug")).unwrap();
    fs::write(
        root.join("dependances.toml"),
        manifest_text(sha, "0.4.1", "MIT OR Apache-2.0", "frere", ""),
    )
    .unwrap();
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[workspace.dependencies]\ngres-gpt = {{ git = \"{URL}.git\", rev = \"{sha}\" }}\n"
        ),
    )
    .unwrap();
    fs::write(
        root.join("services/x/Cargo.toml"),
        format!("[dependencies]\ngres-crc32 = {{ git = \"{URL}\", rev = \"{sha}\" }}\n"),
    )
    .unwrap();
    fs::write(root.join("basalte.rev"), format!("{sha}\n")).unwrap();
    fs::write(
        root.join("Cargo.lock"),
        format!(
            "[[package]]\nname = \"gres-gpt\"\nsource = \"git+{URL}?rev={sha}#{sha}\"\n\n[[package]]\nname = \"serde\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
        ),
    )
    .unwrap();
    // Un arbre de construction qui contient de faux épinglages : ignoré.
    fs::write(
        root.join("target/debug/Cargo.toml"),
        "x = { git = \"https://github.com/z/z\", tag = \"v1\" }\n",
    )
    .unwrap();
    fs::write(root.join("target/debug/autre.rev"), "main\n").unwrap();
    root
}

const SHA: &str = "a01418032cce52f65f500a68e2e8333540590ce4";
const SHA2: &str = "159406444110e37f00109ae46b7d62cbb376e1b3";

fn findings(root: &Path) -> String {
    verify::verify(root)
        .expect_err("devait être refusé")
        .join("\n")
}

fn edit(path: &Path, from: &str, to: &str) {
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains(from), "{from}");
    fs::write(path, text.replacen(from, to, 1)).unwrap();
}

// --- verifier

#[test]
fn verify_accepts_a_coherent_depot() {
    let root = depot("v-ok", SHA);
    let m = verify::verify(&root).unwrap();
    assert_eq!(m.dependencies.len(), 2);
}

#[test]
fn verify_refuses_a_cargo_toml_that_disagrees() {
    let root = depot("v-cargo", SHA);
    edit(&root.join("Cargo.toml"), SHA, SHA2);
    let message = findings(&root);
    assert!(
        message.contains("Cargo.toml") && message.contains(SHA2) && message.contains(SHA),
        "{message}"
    );
}

#[test]
fn verify_refuses_tag_branch_and_missing_pin() {
    for (pin, word) in [
        ("tag = \"v0.4.1\"", "étiquette"),
        ("branch = \"main\"", "branche"),
        ("", "rev"),
    ] {
        let root = depot("v-tag", SHA);
        let text = format!("[dependencies]\ngres-crc32 = {{ git = \"{URL}\", {pin} }}\n")
            .replace(", }", " }");
        fs::write(root.join("services/x/Cargo.toml"), text).unwrap();
        let message = findings(&root);
        assert!(
            message.contains(word) && message.contains("services/x/Cargo.toml"),
            "{pin} : {message}"
        );
    }
}

#[test]
fn verify_refuses_a_stale_rev_file() {
    let root = depot("v-rev", SHA);
    fs::write(root.join("basalte.rev"), format!("{SHA2}\n")).unwrap();
    let message = findings(&root);
    assert!(
        message.contains("basalte.rev") && message.contains(SHA2),
        "{message}"
    );
    fs::write(root.join("basalte.rev"), "main\n").unwrap();
    assert!(findings(&root).contains("basalte.rev"));
    fs::write(
        root.join("basalte.rev"),
        format!("{SHA}\n{}", "x".repeat(1000)),
    )
    .unwrap();
    assert!(findings(&root).contains("basalte.rev"));
}

#[test]
fn verify_refuses_a_lock_that_disagrees_or_is_missing() {
    let root = depot("v-lock", SHA);
    edit(
        &root.join("Cargo.lock"),
        &format!("#{SHA}"),
        &format!("#{SHA2}"),
    );
    let message = findings(&root);
    assert!(
        message.contains("Cargo.lock") && message.contains(SHA2),
        "{message}"
    );
    let root = depot("v-nolock", SHA);
    fs::remove_file(root.join("Cargo.lock")).unwrap();
    assert!(findings(&root).contains("Cargo.lock"));
    // Un verrou sans la source : périmé.
    let root = depot("v-lock-empty", SHA);
    fs::write(root.join("Cargo.lock"), "version = 4\n").unwrap();
    assert!(findings(&root).contains("Cargo.lock"));
}

#[test]
fn verify_refuses_what_the_manifest_does_not_declare() {
    let root = depot("v-undeclared", SHA);
    fs::create_dir_all(root.join("outils/y")).unwrap();
    fs::write(
        root.join("outils/y/Cargo.toml"),
        format!("[dependencies]\nonyx-crypto = {{ git = \"https://github.com/silex-forge/onyx\", rev = \"{SHA}\" }}\n"),
    )
    .unwrap();
    let message = findings(&root);
    assert!(
        message.contains("outils/y/Cargo.toml")
            && message.contains("onyx")
            && message.contains("non déclarée"),
        "{message}"
    );
    let root = depot("v-undeclared-rev", SHA);
    fs::write(root.join("quartz.rev"), format!("{SHA}\n")).unwrap();
    let message = findings(&root);
    assert!(
        message.contains("quartz.rev") && message.contains("non déclaré"),
        "{message}"
    );
    // Un Cargo.toml déclaré dont la dépendance a disparu.
    let root = depot("v-gone", SHA);
    fs::write(
        root.join("services/x/Cargo.toml"),
        "[dependencies]\nserde = \"1\"\n",
    )
    .unwrap();
    let message = findings(&root);
    assert!(
        message.contains("services/x/Cargo.toml") && message.contains("aucune dépendance"),
        "{message}"
    );
}

#[test]
fn verify_refuses_missing_and_dangerous_paths() {
    let root = depot("v-path", SHA);
    edit(
        &root.join("dependances.toml"),
        "\"services/x/Cargo.toml\"",
        "\"services/absent/Cargo.toml\"",
    );
    assert!(findings(&root).contains("services/absent/Cargo.toml"));
    // Un lien symbolique n'est jamais suivi.
    let root = depot("v-link", SHA);
    fs::write(root.join("secret.rev"), format!("{SHA}\n")).unwrap();
    fs::remove_file(root.join("basalte.rev")).unwrap();
    std::os::unix::fs::symlink("secret.rev", root.join("basalte.rev")).unwrap();
    let message = findings(&root);
    assert!(
        message.contains("basalte.rev") && message.contains("lien"),
        "{message}"
    );
}

#[test]
fn verify_refuses_copyleft_in_a_permissive_depot_except_separate_programs() {
    for (licence, nature, accepted) in [
        ("GPL-3.0-only", "copie", false),
        ("LGPL-2.1-or-later", "porte", false),
        ("AGPL-3.0-only", "frere", false),
        ("GPL-3.0-only", "programme-separe", true),
        ("GPL-2.0-only OR BSD-3-Clause", "porte", true),
        ("MIT", "copie", true),
    ] {
        let root = depot("v-licence", SHA);
        fs::write(
            root.join("dependances.toml"),
            manifest_text(SHA, "0.4.1", licence, nature, ""),
        )
        .unwrap();
        let result = verify::verify(&root);
        if accepted {
            assert!(result.is_ok(), "{licence}/{nature} : {result:?}");
        } else {
            let message = result.unwrap_err().join("\n");
            assert!(
                message.contains(licence)
                    && message.contains("copyleft")
                    && message.contains("programme-separe"),
                "{message}"
            );
        }
    }
    // Un dépôt lui-même GPL n'est pas concerné.
    let root = depot("v-licence-gpl", SHA);
    let text = manifest_text(SHA, "0.4.1", "GPL-3.0-only", "copie", "").replace(
        "licence_depot = \"MIT OR Apache-2.0\"",
        "licence_depot = \"GPL-3.0-only\"",
    );
    fs::write(root.join("dependances.toml"), text).unwrap();
    assert!(verify::verify(&root).is_ok());
}

#[test]
fn verify_refuses_bad_manifests_without_panicking() {
    let root = depot("v-bad", SHA);
    let good = fs::read_to_string(root.join("dependances.toml")).unwrap();
    for end in (0..good.len()).step_by(7) {
        fs::write(root.join("dependances.toml"), &good.as_bytes()[..end]).unwrap();
        let _ = verify::verify(&root);
    }
    fs::write(
        root.join("dependances.toml"),
        &good.as_bytes()[..good.len() - 30],
    )
    .unwrap();
    let message = findings(&root);
    assert!(
        message.contains("dependances.toml") && message.contains("ligne"),
        "{message}"
    );
    fs::remove_file(root.join("dependances.toml")).unwrap();
    assert!(findings(&root).contains("dependances.toml"));
    fs::write(root.join("dependances.toml"), vec![0xffu8; 100]).unwrap();
    assert!(findings(&root).contains("UTF-8"));
    fs::write(root.join("dependances.toml"), "x".repeat(300_000)).unwrap();
    assert!(findings(&root).contains("trop gros"));
}

#[test]
fn verify_reports_every_discrepancy_at_once() {
    let root = depot("v-all", SHA);
    edit(&root.join("Cargo.toml"), SHA, SHA2);
    fs::write(root.join("basalte.rev"), format!("{SHA2}\n")).unwrap();
    let message = findings(&root);
    assert!(
        message.contains("Cargo.toml") && message.contains("basalte.rev"),
        "{message}"
    );
    assert!(message.lines().count() >= 2);
}

// --- etat

fn dep_for(sha: &str, version: &str) -> manifest::Dependency {
    let text = manifest_text(sha, version, "MIT", "frere", "");
    manifest::parse(&text).unwrap().dependencies.remove(0)
}

#[test]
fn etat_with_a_local_clone_counts_commits_and_finds_the_last_tag() {
    let (dir, shas) = upstream("e-clone", 5);
    git(&dir, &["tag", "v0.1.0", &shas[1]]);
    git(&dir, &["tag", "-a", "v0.2.0", "-m", "annotée", &shas[3]]);
    git(&dir, &["tag", "ancienne", &shas[4]]);
    git(&dir, &["tag", "v0.10.0-rc1", &shas[4]]);
    let dep = dep_for(&shas[1], "0.1.0");
    let status = etat::status(&Git::default(), &dep, Some(&Source::Clone(dir)));
    assert_eq!(status.head.as_deref(), Some(shas[4].as_str()));
    assert_eq!(status.behind, Some(3));
    assert_eq!(status.latest_tag.as_deref(), Some("v0.2.0"));
    assert_eq!(status.up_to_date, Some(false));
    assert_eq!(status.newer_tag, Some(true));
    assert_eq!(status.note, None);
    let current = etat::status(
        &Git::default(),
        &dep_for(&shas[4], "0.2.0"),
        Some(&Source::Clone(scratch_path("e-clone"))),
    );
    assert_eq!(current.behind, Some(0));
    assert_eq!(current.up_to_date, Some(true));
    assert_eq!(current.newer_tag, Some(false));
}

fn scratch_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dependances-{name}"))
}

#[test]
fn etat_with_ls_remote_against_a_local_repository() {
    let (dir, shas) = upstream("e-remote", 3);
    git(&dir, &["tag", "-a", "v1.2.0", "-m", "x", &shas[1]]);
    let dep = dep_for(&shas[0], "1.0.0");
    let source = Source::Remote(dir.to_str().unwrap().to_string());
    let status = etat::status(&Git::default(), &dep, Some(&source));
    assert_eq!(status.head.as_deref(), Some(shas[2].as_str()));
    assert_eq!(status.behind, None);
    assert_eq!(status.latest_tag.as_deref(), Some("v1.2.0"));
    assert_eq!(status.up_to_date, Some(false));
    assert_eq!(status.newer_tag, Some(true));
    assert!(status.note.as_deref().unwrap().contains("clone"));
}

#[test]
fn etat_hostile_cases_are_notes_not_panics() {
    let (dir, shas) = upstream("e-hostile", 2);
    // SHA inexistant dans le clone.
    let dep = dep_for(SHA, "0.4.1");
    let status = etat::status(&Git::default(), &dep, Some(&Source::Clone(dir.clone())));
    assert_eq!(status.behind, None);
    assert!(
        status.note.as_deref().unwrap().contains("absent"),
        "{status:?}"
    );
    assert_eq!(status.head.as_deref(), Some(shas[1].as_str()));
    // Amont qui n'existe pas, valeur qui serait une option, chemin NUL.
    for bad in [
        "/chemin/qui/n/existe/pas",
        "--upload-pack=touch /tmp/x",
        "-x",
        "",
        "a\0b",
        "ext::sh -c id",
    ] {
        let status = etat::status(
            &Git::default(),
            &dep,
            Some(&Source::Remote(bad.to_string())),
        );
        assert_eq!(status.head, None, "{bad}");
        assert!(status.note.is_some(), "{bad}");
    }
    for bad in ["/chemin/qui/n/existe/pas", "-x"] {
        let status = etat::status(
            &Git::default(),
            &dep,
            Some(&Source::Clone(PathBuf::from(bad))),
        );
        assert!(status.note.is_some(), "{bad}");
    }
    // Un dossier qui n'est pas un dépôt.
    let plain = scratch("e-plain");
    let status = etat::status(&Git::default(), &dep, Some(&Source::Clone(plain)));
    assert!(status.note.is_some());
    // Un délai dépassé est un refus, pas un blocage.
    let slow = Git {
        timeout: std::time::Duration::from_nanos(1),
    };
    let status = etat::status(&slow, &dep, Some(&Source::Clone(dir)));
    assert!(status.note.is_some());
}

#[test]
fn etat_output_text_and_json() {
    let (dir, shas) = upstream("e-out", 3);
    git(&dir, &["tag", "v0.3.0", &shas[2]]);
    let dep = dep_for(&shas[0], "0.1.0");
    let statuses: Vec<Status> = vec![
        etat::status(&Git::default(), &dep, Some(&Source::Clone(dir))),
        etat::status(
            &Git::default(),
            &dep,
            Some(&Source::Remote("/absent".into())),
        ),
    ];
    let text = etat::to_text(&statuses);
    assert!(
        text.contains("gres") && text.contains("2 commits") && text.contains("v0.3.0"),
        "{text}"
    );
    let json = etat::to_json(&statuses);
    assert!(
        json.starts_with('[') && json.trim_end().ends_with(']'),
        "{json}"
    );
    assert!(
        json.contains("\"retard_commits\": 2") && json.contains("\"derniere_version\": \"v0.3.0\""),
        "{json}"
    );
    assert!(
        json.contains("\"tete\": null") && json.contains("\"note\": \""),
        "{json}"
    );
    // Le JSON est valide : python le relit.
    let path = scratch("e-out-json").join("etat.json");
    fs::write(&path, &json).unwrap();
    let ok = Command::new("python3").args(["-I", "-c", "import json,sys; d=json.load(open(sys.argv[1])); assert len(d)==2 and d[0]['nom']=='gres'"]).arg(&path).status().unwrap();
    assert!(ok.success());
}

// --- maj

fn clone_source(dir: &Path) -> Source {
    Source::Clone(dir.to_path_buf())
}

#[test]
fn maj_rewrites_every_pin_and_prints_the_next_commands() {
    let (up, shas) = upstream("m-up", 4);
    git(&up, &["tag", "v0.5.0", &shas[3]]);
    let root = depot("m-depot", &shas[0]);
    fs::write(root.join("check.sh"), "#!/bin/sh\n").unwrap();
    let plan = maj::plan(
        &Git::default(),
        &root,
        "gres",
        None,
        None,
        Some(&clone_source(&up)),
    )
    .unwrap();
    // Rien n'est écrit tant que `apply` n'est pas appelé.
    assert!(
        fs::read_to_string(root.join("Cargo.toml"))
            .unwrap()
            .contains(&shas[0])
    );
    let touched: Vec<String> = plan
        .writes
        .iter()
        .map(|w| w.path.strip_prefix(&root).unwrap().display().to_string())
        .collect();
    assert_eq!(
        touched,
        ["dependances.toml", "Cargo.toml", "services/x/Cargo.toml"]
    );
    let commands = plan.commands.join("\n");
    assert!(
        commands.contains(&format!(
            "cargo update --manifest-path Cargo.toml -p gres-gpt --precise {}",
            shas[3]
        )),
        "{commands}"
    );
    assert!(
        commands.contains("-p gres-crc32") && commands.contains("./check.sh"),
        "{commands}"
    );
    maj::apply(&plan).unwrap();
    let m = manifest::parse(&fs::read_to_string(root.join("dependances.toml")).unwrap()).unwrap();
    assert_eq!(
        (
            m.dependencies[0].sha.as_str(),
            m.dependencies[0].version.as_str()
        ),
        (shas[3].as_str(), "0.5.0")
    );
    // L'autre dépendance n'a pas bougé.
    assert_eq!(m.dependencies[1].sha, shas[0]);
    assert!(
        fs::read_to_string(root.join("Cargo.toml"))
            .unwrap()
            .contains(&format!("{URL}.git\", rev = \"{}\"", shas[3]))
    );
    assert!(
        fs::read_to_string(root.join("services/x/Cargo.toml"))
            .unwrap()
            .contains(&shas[3])
    );
    assert!(
        fs::read_to_string(root.join("Cargo.lock"))
            .unwrap()
            .contains(&shas[0])
    );
    // Le verrou n'est pas touché : la vérification le dit, puis passe quand il est à jour.
    let message = findings(&root);
    assert!(message.contains("Cargo.lock"), "{message}");
    let lock = fs::read_to_string(root.join("Cargo.lock"))
        .unwrap()
        .replace(&shas[0], &shas[3]);
    fs::write(root.join("Cargo.lock"), lock).unwrap();
    verify::verify(&root).unwrap();
    // Aucun commit, aucun dépôt créé par l'outil.
    assert!(!root.join(".git").exists());
}

#[test]
fn maj_updates_rev_files_and_takes_an_explicit_sha_and_version() {
    let (up, shas) = upstream("m2-up", 3);
    let root = depot("m2-depot", &shas[0]);
    let plan = maj::plan(
        &Git::default(),
        &root,
        "basalte",
        Some(&shas[1]),
        Some("0.34.0"),
        Some(&clone_source(&up)),
    )
    .unwrap();
    maj::apply(&plan).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("basalte.rev")).unwrap(),
        format!("{}\n", shas[1])
    );
    let m = manifest::parse(&fs::read_to_string(root.join("dependances.toml")).unwrap()).unwrap();
    assert_eq!(m.dependencies[1].version, "0.34.0");
    // Rien à passer au verrou pour un .rev seul.
    assert!(
        plan.commands.iter().all(|c| !c.contains("cargo update")),
        "{:?}",
        plan.commands
    );
    verify::verify(&root).unwrap();
}

#[test]
fn maj_refuses_unproven_or_hostile_input_and_writes_nothing() {
    let (up, shas) = upstream("m3-up", 3);
    let root = depot("m3-depot", &shas[0]);
    let snapshot = |root: &Path| -> Vec<String> {
        [
            "dependances.toml",
            "Cargo.toml",
            "basalte.rev",
            "services/x/Cargo.toml",
        ]
        .iter()
        .map(|f| fs::read_to_string(root.join(f)).unwrap())
        .collect()
    };
    let before = snapshot(&root);
    let source = clone_source(&up);
    let go = |name: &str, sha: Option<&str>, version: Option<&str>| {
        maj::plan(&Git::default(), &root, name, sha, version, Some(&source)).unwrap_err()
    };
    // SHA inexistant, court, branche, option.
    assert!(go("gres", Some(SHA2), Some("1")).contains("inexistant"));
    assert!(go("gres", Some("main"), Some("1")).contains("40"));
    assert!(go("gres", Some(&shas[1][..7]), Some("1")).contains("40"));
    assert!(go("gres", Some("--force"), Some("1")).contains("40"));
    // Nom inconnu, nom qui serait une option.
    assert!(go("absent", Some(&shas[1]), Some("1")).contains("absent"));
    assert!(go("-x", Some(&shas[1]), Some("1")).contains("nom"));
    // Version à donner quand aucune étiquette ne la dit, version invalide.
    assert!(go("gres", Some(&shas[1]), None).contains("--version"));
    assert!(go("gres", Some(&shas[1]), Some("a b")).contains("version"));
    // Déjà à ce SHA.
    assert!(go("gres", Some(&shas[0]), Some("0.4.1")).contains("déjà"));
    assert_eq!(snapshot(&root), before);
    // Un dépôt incohérent est refusé avant tout.
    fs::write(root.join("basalte.rev"), format!("{SHA2}\n")).unwrap();
    let message = go("gres", Some(&shas[1]), Some("1"));
    assert!(
        message.contains("verifier") && message.contains("basalte.rev"),
        "{message}"
    );
}

#[test]
fn maj_from_ls_remote_needs_the_sha_to_be_a_ref() {
    let (up, shas) = upstream("m4-up", 3);
    git(&up, &["tag", "v0.2.0", &shas[1]]);
    let root = depot("m4-depot", &shas[0]);
    let source = Source::Remote(up.to_str().unwrap().to_string());
    // Sans SHA : la tête de l'amont ; sans étiquette sur elle : --version demandé.
    let message = maj::plan(&Git::default(), &root, "gres", None, None, Some(&source)).unwrap_err();
    assert!(message.contains("--version"), "{message}");
    // Un SHA qui n'est pas une référence de l'amont est refusé.
    let message = maj::plan(
        &Git::default(),
        &root,
        "gres",
        Some(&shas[2]),
        Some("0.3.0"),
        Some(&source),
    )
    .map(|_| ())
    .err();
    assert!(
        message.is_none(),
        "la tête est une référence (HEAD) : {message:?}"
    );
    let message = maj::plan(
        &Git::default(),
        &root,
        "gres",
        Some(SHA2),
        Some("0.3.0"),
        Some(&source),
    )
    .unwrap_err();
    assert!(message.contains("référence"), "{message}");
    // Le SHA d'une étiquette donne sa version.
    let plan = maj::plan(
        &Git::default(),
        &root,
        "gres",
        Some(&shas[1]),
        None,
        Some(&source),
    )
    .unwrap();
    assert!(
        plan.summary.join("\n").contains("0.2.0"),
        "{:?}",
        plan.summary
    );
}

// --- ordre (lecture du graphe sur disque)

fn repo_manifest(root: &Path, repo: &str, deps: &[&str]) {
    let dir = root.join(repo);
    fs::create_dir_all(&dir).unwrap();
    let mut text = String::from("format = 1\nlicence_depot = \"MIT\"\n");
    for dep in deps {
        text.push_str(&format!(
            "\n[[dependance]]\nnom = \"{dep}\"\nurl = \"https://github.com/silex-forge/{dep}\"\nsha = \"{SHA}\"\nversion = \"1\"\nlicence = \"MIT\"\nnature = \"frere\"\nchemins = [\"{dep}.rev\"]\n"
        ));
    }
    if deps.is_empty() {
        text.push_str(&format!(
            "\n[[dependance]]\nnom = \"outil\"\nurl = \"https://github.com/x/outil\"\nsha = \"{SHA}\"\nversion = \"1\"\nlicence = \"MIT\"\nnature = \"outil\"\nchemins = [\"x\"]\n"
        ));
    }
    fs::write(dir.join("dependances.toml"), text).unwrap();
}

#[test]
fn ordre_reads_sibling_manifests() {
    let root = scratch("o-ok");
    repo_manifest(&root, "basalte", &[]);
    repo_manifest(&root, "jaspe", &["basalte"]);
    repo_manifest(&root, "galet", &["basalte", "jaspe"]);
    fs::create_dir_all(root.join("sans-manifeste")).unwrap();
    fs::write(root.join("fichier"), "x").unwrap();
    let graph = ordre::load_graph(&root).unwrap();
    assert_eq!(ordre::order(&graph).unwrap(), ["basalte", "jaspe", "galet"]);
    // Un dépôt nature « outil » n'est pas une arête.
    assert!(graph["basalte"].is_empty());
}

#[test]
fn ordre_refuses_cycles_and_bad_manifests() {
    let root = scratch("o-cycle");
    repo_manifest(&root, "a", &["b"]);
    repo_manifest(&root, "b", &["a"]);
    let graph = ordre::load_graph(&root).unwrap();
    assert!(ordre::order(&graph).unwrap_err().contains("a -> b -> a"));
    fs::write(
        root.join("b/dependances.toml"),
        "format = 1\nlicence_depot = \"MIT\"\n[[dependance]]\nnom = \"x\"",
    )
    .unwrap();
    let message = ordre::load_graph(&root).unwrap_err();
    assert!(
        message.contains("b") && message.contains("ligne"),
        "{message}"
    );
    assert!(ordre::load_graph(&root.join("absent")).is_err());
}

// --- binaire

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_gres-dependances"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn binary_verifier_etat_maj_ordre() {
    let (up, shas) = upstream("b-up", 3);
    git(&up, &["tag", "v0.9.0", &shas[2]]);
    let root = depot("b-depot", &shas[0]);
    let dir = root.to_str().unwrap();
    let (code, out, _) = run(&["verifier", "--depot", dir]);
    assert_eq!((code, out.contains("cohérent")), (0, true), "{out}");
    let upstr = up.to_str().unwrap();
    let (code, out, _) = run(&[
        "etat",
        "--depot",
        dir,
        "--clone",
        &format!("gres={upstr}"),
        "--clone",
        &format!("basalte={upstr}"),
    ]);
    assert_eq!(code, 0);
    assert!(out.contains("2 commits"), "{out}");
    let (code, out, _) = run(&[
        "etat",
        "--json",
        "--depot",
        dir,
        "--clone",
        &format!("gres={upstr}"),
        "--clone",
        &format!("basalte={upstr}"),
    ]);
    assert_eq!(code, 0);
    assert!(out.contains("\"retard_commits\": 2"), "{out}");
    let (code, out, err) = run(&[
        "maj",
        "--depot",
        dir,
        "--clone",
        &format!("gres={upstr}"),
        "gres",
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("cargo update") && out.contains("0.9.0"),
        "{out}"
    );
    assert!(
        fs::read_to_string(root.join("Cargo.toml"))
            .unwrap()
            .contains(&shas[2])
    );
    // Le verrou n'a pas suivi : la vérification refuse (code 1).
    let (code, _, err) = run(&["verifier", "--depot", dir]);
    assert_eq!(code, 1);
    assert!(err.contains("Cargo.lock"), "{err}");
}

#[test]
fn binary_refuses_bad_usage_and_option_injection() {
    for args in [
        &[][..],
        &["inconnu"],
        &["verifier", "--depot"],
        &["maj"],
        &["maj", "-x"],
        &["maj", "--depot", "/absent", "gres", "main"],
        &["etat", "--clone", "sans-egal"],
        &["etat", "--clone", "-x=/tmp"],
        &["ordre"],
        &["ordre", "/absent"],
    ] {
        let (code, _, err) = run(args);
        assert!(code == 1 || code == 2, "{args:?} -> {code}");
        assert!(!err.is_empty(), "{args:?}");
    }
    let root = scratch("b-ordre");
    repo_manifest(&root, "a", &["b"]);
    repo_manifest(&root, "b", &["a"]);
    let (code, _, err) = run(&["ordre", root.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert!(err.contains("cycle"), "{err}");
    let ok = scratch("b-ordre-ok");
    repo_manifest(&ok, "basalte", &[]);
    repo_manifest(&ok, "jaspe", &["basalte"]);
    repo_manifest(&ok, "galet", &["jaspe"]);
    let (code, out, _) = run(&["ordre", ok.to_str().unwrap()]);
    assert_eq!(
        (code, out.lines().collect::<Vec<_>>()),
        (0, vec!["basalte", "jaspe", "galet"])
    );
    let (code, out, _) = run(&["ordre", ok.to_str().unwrap(), "--apres", "jaspe"]);
    assert_eq!((code, out.lines().collect::<Vec<_>>()), (0, vec!["galet"]));
}

// --- sortie de git hostile, options, simulation

#[test]
fn git_output_over_the_limit_is_refused_without_blocking() {
    let (dir, _) = upstream("g-big", 1);
    fs::write(dir.join("gros"), vec![b'x'; 2 * 1024 * 1024]).unwrap();
    let blob = git(&dir, &["hash-object", "-w", "gros"]);
    let started = std::time::Instant::now();
    let error = Git::default()
        .run(&["-C", dir.to_str().unwrap(), "cat-file", "-p", &blob])
        .unwrap_err();
    assert!(error.0.contains("plus de"), "{error}");
    assert!(started.elapsed() < std::time::Duration::from_secs(30));
    // Sous la limite : accepté.
    let small = git(&dir, &["rev-parse", "HEAD"]);
    assert!(
        Git::default()
            .run(&["-C", dir.to_str().unwrap(), "cat-file", "-p", &small])
            .unwrap()
            .ok
    );
}

#[test]
fn hostile_reference_names_in_the_upstream_are_ignored() {
    let (dir, shas) = upstream("g-refs", 2);
    git(&dir, &["update-ref", "refs/tags/-evil", &shas[0]]);
    git(&dir, &["update-ref", "refs/tags/v9.9.9-rc1", &shas[0]]);
    git(&dir, &["update-ref", "refs/tags/v0.3.0", &shas[0]]);
    git(&dir, &["update-ref", "refs/tags/--upload-pack=x", &shas[0]]);
    let dep = dep_for(&shas[0], "0.1.0");
    for source in [
        Source::Clone(dir.clone()),
        Source::Remote(dir.to_str().unwrap().to_string()),
    ] {
        let status = etat::status(&Git::default(), &dep, Some(&source));
        assert_eq!(status.latest_tag.as_deref(), Some("v0.3.0"), "{source:?}");
    }
}

#[test]
fn a_clone_must_be_a_repository_root_not_a_folder_inside_one() {
    let (dir, shas) = upstream("g-root", 1);
    fs::create_dir_all(dir.join("sous/dossier")).unwrap();
    let dep = dep_for(&shas[0], "0.1.0");
    let status = etat::status(
        &Git::default(),
        &dep,
        Some(&Source::Clone(dir.join("sous/dossier"))),
    );
    assert!(
        status.head.is_none() && status.note.as_deref().unwrap().contains("racine"),
        "{status:?}"
    );
}

#[test]
fn binary_simulation_writes_nothing() {
    let (up, shas) = upstream("s-up", 2);
    git(&up, &["tag", "v0.2.0", &shas[1]]);
    let root = depot("s-depot", &shas[0]);
    let before = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let upstr = up.to_str().unwrap();
    let (code, out, err) = run(&[
        "maj",
        "--simuler",
        "--depot",
        root.to_str().unwrap(),
        "--clone",
        &format!("gres={upstr}"),
        "gres",
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("simulation") && out.contains("cargo update"),
        "{out}"
    );
    assert_eq!(fs::read_to_string(root.join("Cargo.toml")).unwrap(), before);
    // --amont passe par ls-remote.
    let (code, out, _) = run(&[
        "etat",
        "--depot",
        root.to_str().unwrap(),
        "--amont",
        &format!("gres={upstr}"),
        "--clone",
        &format!("basalte={upstr}"),
    ]);
    assert_eq!(code, 0);
    assert!(
        out.contains("commits inconnus") && out.contains("v0.2.0"),
        "{out}"
    );
}

#[test]
fn binary_warns_about_an_option_for_an_unknown_dependency() {
    let (up, shas) = upstream("w-up", 1);
    let root = depot("w-depot", &shas[0]);
    let upstr = up.to_str().unwrap();
    let (code, _, err) = run(&[
        "etat",
        "--depot",
        root.to_str().unwrap(),
        "--clone",
        &format!("inconnue={upstr}"),
        "--clone",
        &format!("gres={upstr}"),
        "--clone",
        &format!("basalte={upstr}"),
    ]);
    assert_eq!(code, 0);
    assert!(
        err.contains("inconnue") && err.contains("avertissement"),
        "{err}"
    );
}

#[test]
fn verify_names_two_copies_of_the_same_upstream_at_two_revisions() {
    let root = depot("v-two-copies", SHA);
    // Un verrou qui résout le même amont à deux révisions : deux copies de ses crates.
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    let second =
        format!("\n[[package]]\nname = \"gres-gpt\"\nsource = \"git+{URL}?tag=v0.3.0#{SHA2}\"\n");
    fs::write(root.join("Cargo.lock"), format!("{lock}{second}")).unwrap();
    let message = findings(&root);
    assert!(
        message.contains("deux révisions") && message.contains(SHA) && message.contains(SHA2),
        "{message}"
    );
    assert!(message.contains("copies"), "{message}");
    // Un seul SHA dans le verrou : pas de ce diagnostic.
    fs::write(root.join("Cargo.lock"), lock).unwrap();
    assert!(verify::verify(&root).is_ok());
}

#[test]
fn verify_flags_one_revision_taken_by_two_selectors() {
    // Même SHA, mais une source `?tag=` et une source `?rev=` : cargo y voit
    // deux dépôts, donc deux copies liées des crates (deux `gres-gpt`).
    for (other, word) in [("tag=v0.4.1", "tag=v0.4.1"), ("branch=main", "branch=main")] {
        let root = depot("v-selectors", SHA);
        let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
        let second = format!(
            "\n[[package]]\nname = \"gres-gpt\"\nsource = \"git+{URL}?{other}#{SHA}\"\n\n[[package]]\nname = \"gres-crc32\"\nsource = \"git+{URL}?{other}#{SHA}\"\n"
        );
        fs::write(root.join("Cargo.lock"), format!("{lock}{second}")).unwrap();
        let message = findings(&root);
        assert!(
            message.contains("deux sources distinctes pour la même révision")
                && message.contains(word)
                && message.contains(&format!("rev={SHA}"))
                && message.contains("gres-gpt")
                && message.contains("cargo tree -i")
                && message.contains("rev = \""),
            "{word} : {message}"
        );
        assert!(!message.contains("deux révisions"), "{message}");
    }
    // La même forme répétée par plusieurs paquets : une seule source, rien à dire.
    let root = depot("v-selectors-same", SHA);
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    let again =
        format!("\n[[package]]\nname = \"gres-crc32\"\nsource = \"git+{URL}?rev={SHA}#{SHA}\"\n");
    fs::write(root.join("Cargo.lock"), format!("{lock}{again}")).unwrap();
    assert!(verify::verify(&root).is_ok());
}
