//! L'analyse pure (aucun fichier, aucun processus : joue aussi sous Miri) :
//! manifeste, licences SPDX, lecture de Cargo.toml et Cargo.lock, sortie de
//! `git`, graphe, JSON.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::collections::{BTreeMap, BTreeSet};

use gres_dependances::cargo::{self, Pin};
use gres_dependances::git::{parse_ls_remote, safe_arg, version_key};
use gres_dependances::manifest::{self, Nature, valid_sha};
use gres_dependances::{json, ordre, spdx};
use gres_essai::{campaign, hostile};

const SHA: &str = "a01418032cce52f65f500a68e2e8333540590ce4";
const SHA2: &str = "159406444110e37f00109ae46b7d62cbb376e1b3";

const VALID: &str = r#"# Dépendances de ce dépôt.
format = 1
licence_depot = "MIT OR Apache-2.0"

[[dependance]]
nom = "gres"
url = "https://github.com/silex-forge/gres"
sha = "a01418032cce52f65f500a68e2e8333540590ce4"
version = "0.4.1"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["Cargo.toml", "services/partition/Cargo.toml"]

[[dependance]]
nom = "rustty"   # copié puis adapté
url = "https://github.com/yrbane/rustty"
sha = "fe3fe12750159b33dbc098e8ad13940f06a5123c"
version = "0.1.0"
licence = "MIT OR Apache-2.0"
nature = "copie"
chemins = ["crates/jaspe-vt"]
correctifs = "patches/rustty"
"#;

fn refused(text: &str) -> String {
    manifest::parse(text)
        .expect_err("devait être refusé")
        .to_string()
}

/// Le manifeste valide, un champ remplacé par `to` (ou retiré si `to` est vide).
fn with(field_line: &str, to: &str) -> String {
    assert!(VALID.contains(field_line), "{field_line}");
    VALID.replacen(field_line, to, 1)
}

// --- manifeste

#[test]
fn manifest_valid_is_read() {
    let m = manifest::parse(VALID).unwrap();
    assert_eq!(m.repo_licence, "MIT OR Apache-2.0");
    assert_eq!(m.dependencies.len(), 2);
    let gres = &m.dependencies[0];
    assert_eq!(gres.name, "gres");
    assert_eq!(gres.url, "https://github.com/silex-forge/gres");
    assert_eq!(gres.sha, SHA);
    assert_eq!(gres.version, "0.4.1");
    assert_eq!(gres.nature, Nature::Frere);
    assert_eq!(gres.paths, ["Cargo.toml", "services/partition/Cargo.toml"]);
    assert_eq!(gres.patches, None);
    let rustty = &m.dependencies[1];
    assert_eq!(rustty.nature, Nature::Copie);
    assert_eq!(rustty.patches.as_deref(), Some("patches/rustty"));
}

#[test]
fn manifest_all_natures() {
    for (word, nature) in [
        ("frere", Nature::Frere),
        ("copie", Nature::Copie),
        ("porte", Nature::Porte),
        ("programme-separe", Nature::ProgrammeSepare),
        ("outil", Nature::Outil),
    ] {
        let text = with("nature = \"frere\"", &format!("nature = \"{word}\""));
        assert_eq!(
            manifest::parse(&text).unwrap().dependencies[0].nature,
            nature
        );
    }
}

#[test]
fn manifest_refuses_unknown_field_with_its_line() {
    let text = with(
        "version = \"0.4.1\"",
        "version = \"0.4.1\"\nbranche = \"main\"",
    );
    let message = refused(&text);
    assert!(
        message.contains("branche") && message.contains("inconnu"),
        "{message}"
    );
    assert!(message.starts_with("ligne 10"), "{message}");
}

#[test]
fn manifest_refuses_branch_tag_and_short_sha() {
    for bad in [
        "main",
        "v0.4.1",
        "a014180",
        "A01418032CCE52F65F500A68E2E8333540590CE4",
        "a01418032cce52f65f500a68e2e8333540590ce",
        "a01418032cce52f65f500a68e2e8333540590ce44",
        "a01418032cce52f65f500a68e2e8333540590cez4",
        "",
    ] {
        let text = with(&format!("sha = \"{SHA}\""), &format!("sha = \"{bad}\""));
        let message = refused(&text);
        assert!(
            message.contains("sha") && message.contains("40"),
            "{bad} : {message}"
        );
    }
}

#[test]
fn manifest_refuses_missing_licence_and_names_the_dependency() {
    let text = with(
        "licence = \"MIT OR Apache-2.0\"\nnature = \"frere\"",
        "nature = \"frere\"",
    );
    let message = refused(&text);
    assert!(
        message.contains("licence") && message.contains("absent"),
        "{message}"
    );
    assert!(message.contains("gres"), "{message}");
}

#[test]
fn manifest_refuses_each_missing_field() {
    for field in ["nom", "url", "sha", "version", "nature", "chemins"] {
        let kept: Vec<&str> = VALID
            .lines()
            .filter(|l| !l.starts_with(&format!("{field} =")) || l.contains("rustty"))
            .collect();
        // Les deux dépendances perdent le champ : le refus nomme le champ.
        let message = refused(&kept.join("\n"));
        assert!(
            message.contains(field) && message.contains("absent"),
            "{field} : {message}"
        );
    }
}

#[test]
fn manifest_refuses_invalid_licence_expression() {
    for bad in [
        "",
        "MIT OR",
        "(MIT",
        "MIT)) OR X",
        "MIT AND AND X",
        "mit ou apache",
        "MIT;rm -rf",
    ] {
        let text = with(
            "licence = \"MIT OR Apache-2.0\"\nnature",
            &format!("licence = \"{bad}\"\nnature"),
        );
        let message = refused(&text);
        assert!(message.contains("licence"), "{bad} : {message}");
    }
}

#[test]
fn manifest_refuses_unknown_nature_duplicates_and_bad_urls() {
    let message = refused(&with("nature = \"frere\"", "nature = \"ami\""));
    assert!(
        message.contains("nature") && message.contains("ami"),
        "{message}"
    );
    let message = refused(&with(
        "nom = \"rustty\"   # copié puis adapté",
        "nom = \"gres\"",
    ));
    assert!(
        message.contains("gres") && message.contains("deux fois"),
        "{message}"
    );
    let message = refused(&with(
        "url = \"https://github.com/yrbane/rustty\"",
        "url = \"https://github.com/silex-forge/gres.git\"",
    ));
    assert!(message.contains("url"), "{message}");
    for bad in [
        "http://github.com/x/y",
        "https://user:token@github.com/x/y",
        "https://github.com/x/y z",
        "-https://github.com/x/y",
        "--upload-pack=touch x",
        "ext::sh -c id",
        "file:///etc",
        "/srv/depots/gres",
        "https://",
        "https://github.com/../x",
        "https://github.com/x/y?a=b",
    ] {
        let message = refused(&with(
            "url = \"https://github.com/yrbane/rustty\"",
            &format!("url = \"{bad}\""),
        ));
        assert!(message.contains("url"), "{bad} : {message}");
    }
}

#[test]
fn manifest_refuses_bad_names_and_paths() {
    for bad in ["-gres", "--help", "a b", "", "a/b", "é", "gres\\x"] {
        let message = refused(&with("nom = \"gres\"", &format!("nom = \"{bad}\"")));
        assert!(message.contains("nom"), "{bad} : {message}");
    }
    for bad in [
        "/etc/passwd",
        "../x",
        "a/../b",
        "-x",
        "a//b",
        "",
        "a\\b",
        "./a",
    ] {
        let message = refused(&with(
            "chemins = [\"crates/jaspe-vt\"]",
            &format!("chemins = [\"{bad}\"]"),
        ));
        assert!(message.contains("chemin"), "{bad} : {message}");
    }
}

#[test]
fn manifest_refuses_bad_structure() {
    assert!(refused("").contains("format"));
    assert!(refused(&VALID.replace("format = 1", "format = 2")).contains("format"));
    assert!(refused(&VALID.replace("format = 1\n", "")).contains("format"));
    assert!(
        refused(&VALID.replace("licence_depot = \"MIT OR Apache-2.0\"\n", ""))
            .contains("licence_depot")
    );
    assert!(refused(&VALID.replace("format = 1", "format = 1\nformat = 1")).contains("deux fois"));
    assert!(refused(&VALID.replace("[[dependance]]", "[dependance]")).contains("table"));
    assert!(refused(&VALID.replace("[[dependance]]", "[[autre]]")).contains("table"));
    assert!(refused(&VALID.replace("version = \"0.4.1\"", "version = 4")).contains("version"));
    assert!(refused(&VALID.replace("sha = \"a0", "sha = 'a0")).contains("ligne"));
    assert!(
        refused(&VALID.replace("\"Cargo.toml\", ", "\"Cargo.toml\" \"x\", ")).contains("chemins")
    );
    assert!(refused(&VALID.replace("nom = \"gres\"", "nom = gres")).contains("nom"));
    assert!(refused(&VALID.replace("format = 1", "format = 1 2")).contains("format"));
    assert!(refused("nom = \"x\"\nformat = 1").contains("inconnu"));
    assert!(refused(&VALID.replace("format = 1", "format \"1\"")).contains("="));
    // Sans aucune dépendance : refus (un manifeste vide cache un oubli).
    assert!(refused("format = 1\nlicence_depot = \"MIT\"\n").contains("aucune"));
}

#[test]
fn manifest_refuses_bounds() {
    let long = format!("{VALID}\n{}", "#".repeat(5000));
    assert!(refused(&long).contains("trop longue"));
    let big = "x".repeat(300_000);
    assert!(refused(&big).contains("trop gros"));
    assert!(refused(&VALID.replace("format = 1", "format = 1\0")).contains("NUL"));
    // Trop de dépendances.
    let mut many = String::from("format = 1\nlicence_depot = \"MIT\"\n");
    for i in 0..257 {
        many.push_str(&format!(
            "[[dependance]]\nnom = \"d{i}\"\nurl = \"https://x.org/d{i}\"\nsha = \"{SHA}\"\nversion = \"1\"\nlicence = \"MIT\"\nnature = \"outil\"\nchemins = [\"a\"]\n"
        ));
    }
    let message = refused(&many);
    assert!(
        message.contains("256") || message.contains("deux fois") || message.contains("trop"),
        "{message}"
    );
}

#[test]
fn manifest_truncated_at_every_byte_never_panics_and_cuts_are_refused() {
    let mut refused_count = 0;
    // Sous Miri, une coupure sur sept : l'interprète est des milliers de fois plus lent.
    let step = if cfg!(miri) { 7 } else { 1 };
    for end in (0..VALID.len()).step_by(step) {
        if !VALID.is_char_boundary(end) {
            continue;
        }
        let cut = &VALID[..end];
        if manifest::parse(cut).is_err() {
            refused_count += 1;
        }
    }
    // Presque toute coupure est refusée ; la seule acceptée est celle qui
    // tombe sur une fin de dépendance complète (ici : jamais avant la
    // dernière ligne `chemins` de la deuxième dépendance).
    assert!(
        refused_count > (VALID.len() - 400) / step,
        "{refused_count}"
    );
    // Une coupure en pleine chaîne est refusée et dit pourquoi.
    let cut = &VALID[..VALID.find("0.4.1").unwrap() + 2];
    let message = refused(cut);
    assert!(
        message.contains("chaîne") || message.contains("terminée"),
        "{message}"
    );
}

#[test]
fn sha_validation() {
    assert!(valid_sha(SHA));
    assert!(!valid_sha(&SHA[..39]));
    assert!(!valid_sha(&SHA.to_uppercase()));
    assert!(!valid_sha("main"));
    assert!(!valid_sha(&format!("{SHA}\n")));
}

#[test]
fn manifest_rewrites_one_dependency_only() {
    let out = manifest::rewrite_pin(VALID, "gres", SHA2, "0.5.0").unwrap();
    let m = manifest::parse(&out).unwrap();
    assert_eq!(m.dependencies[0].sha, SHA2);
    assert_eq!(m.dependencies[0].version, "0.5.0");
    assert_eq!(
        m.dependencies[1],
        manifest::parse(VALID).unwrap().dependencies[1]
    );
    // Commentaires et mise en forme gardés.
    assert!(out.contains("nom = \"rustty\"   # copié puis adapté"));
    assert_eq!(out.lines().count(), VALID.lines().count());
    assert!(manifest::rewrite_pin(VALID, "absent", SHA2, "1").is_err());
    assert!(manifest::rewrite_pin(VALID, "gres", "main", "1").is_err());
    assert!(manifest::rewrite_pin(VALID, "gres", SHA2, "a\"b").is_err());
}

// --- SPDX

#[test]
fn spdx_parse_and_copyleft() {
    let forced = |text: &str| spdx::forces_copyleft(&spdx::parse(text).unwrap());
    assert!(!forced("MIT"));
    assert!(!forced("MIT OR Apache-2.0"));
    assert!(!forced("(MIT OR Apache-2.0) AND Apache-2.0"));
    assert!(forced("GPL-2.0-only"));
    assert!(forced("GPL-3.0-or-later"));
    assert!(forced("LGPL-2.1"));
    assert!(forced("AGPL-3.0"));
    assert!(forced("GPL-2.0+"));
    assert!(forced("GPL-2.0 WITH Classpath-exception-2.0"));
    // Au choix : l'alternative permissive suffit (Quartz prend rtw89 sous BSD).
    assert!(!forced("GPL-2.0 OR BSD-3-Clause"));
    assert!(forced("GPL-2.0 AND BSD-3-Clause"));
    assert!(forced("MIT AND (GPL-3.0-only OR AGPL-3.0-only)"));
    assert!(!forced("MIT AND (GPL-3.0-only OR BSD-2-Clause)"));
    assert!(!spdx::is_copyleft_id("MPL-2.0"));
    assert!(!spdx::is_copyleft_id("GPLish"));
}

#[test]
fn spdx_refuses_malformed() {
    for bad in [
        "",
        " ",
        "OR",
        "MIT OR",
        "AND MIT",
        "(",
        ")",
        "(MIT",
        "MIT)",
        "MIT MIT",
        "MIT WITH",
        "MIT OR OR MIT",
        "M$T",
        "MIT\nOR X",
        "a".repeat(200).as_str(),
    ] {
        assert!(spdx::parse(bad).is_err(), "{bad:?}");
    }
    // Profondeur et taille bornées.
    let deep = format!("{}MIT{}", "(".repeat(100), ")".repeat(100));
    assert!(spdx::parse(&deep).is_err());
    let wide = vec!["MIT"; 200].join(" OR ");
    assert!(spdx::parse(&wide).is_err());
}

// --- Cargo.toml / Cargo.lock

#[test]
fn cargo_scan_reads_inline_git_dependencies() {
    let text = format!(
        r#"[workspace.dependencies]
serde = "1"
gres-gpt = {{ git = "https://github.com/silex-forge/gres", tag = "v0.4.1" }}
onyx-crypto = {{ git = "https://github.com/silex-forge/onyx", rev = "{SHA}", default-features = false, features = ["aead", "kdf"] }}
x = {{ git = "https://github.com/a/b.git" }}
y = {{ git = "https://github.com/a/c", branch = "main" }}
# z = {{ git = "https://github.com/a/commente", rev = "{SHA}" }}
local = {{ path = "../local" }}
"#
    );
    let deps = cargo::scan_manifest(&text).unwrap();
    assert_eq!(deps.len(), 4);
    assert_eq!(deps[0].key, "gres-gpt");
    assert_eq!(deps[0].pin, Pin::Tag("v0.4.1".into()));
    assert_eq!(deps[0].line, 3);
    assert_eq!(deps[1].key, "onyx-crypto");
    assert_eq!(deps[1].pin, Pin::Rev(SHA.into()));
    assert_eq!(deps[2].pin, Pin::None);
    assert_eq!(deps[3].pin, Pin::Branch("main".into()));
}

#[test]
fn cargo_scan_refuses_forms_it_cannot_read() {
    let multi = "[dependencies.foo]\ngit = \"https://github.com/a/b\"\nrev = \"x\"\n";
    let message = cargo::scan_manifest(multi).unwrap_err();
    assert!(
        message.contains("ligne 2") && message.contains("en ligne"),
        "{message}"
    );
    let spread = "foo = { git = \"https://github.com/a/b\",\n  rev = \"x\" }\n";
    assert!(cargo::scan_manifest(spread).is_err());
    // Une valeur non terminée ne panique pas.
    assert!(cargo::scan_manifest("foo = { git = \"https://a").is_err());
    assert!(cargo::scan_manifest("foo = { git = 3 }").is_err());
}

#[test]
fn cargo_url_normalization() {
    let n = cargo::normalize_url;
    assert_eq!(
        n("https://github.com/silex-forge/basalte.git"),
        n("https://GitHub.com/silex-forge/basalte")
    );
    assert_eq!(
        n("https://github.com/silex-forge/basalte/"),
        n("https://github.com/silex-forge/basalte")
    );
    assert_ne!(
        n("https://github.com/silex-forge/basalte"),
        n("https://github.com/silex-forge/jaspe")
    );
    // Le chemin garde sa casse.
    assert_ne!(n("https://github.com/A/b"), n("https://github.com/a/b"));
}

#[test]
fn cargo_lock_sources() {
    let lock = format!(
        r#"[[package]]
name = "gres-gpt"
version = "0.4.1"
source = "git+https://github.com/silex-forge/gres?tag=v0.4.1#{SHA}"

[[package]]
name = "onyx-crypto"
source = "git+https://github.com/silex-forge/onyx?rev={SHA2}#{SHA2}"

[[package]]
name = "serde"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "mauvais"
source = "git+https://github.com/a/b#court"
"#
    );
    let sources = cargo::lock_sources(&lock);
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].url, "https://github.com/silex-forge/gres");
    assert_eq!(sources[0].sha, SHA);
    assert_eq!(sources[1].sha, SHA2);
    assert_eq!(sources[0].query, "tag=v0.4.1");
    assert_eq!(sources[0].packages, ["gres-gpt"]);
    assert_eq!(sources[1].query, format!("rev={SHA2}"));
    // Plusieurs paquets d'une même source : une source, tous les noms.
    let shared = format!(
        "[[package]]\nname = \"a\"\nsource = \"git+https://x.org/r?rev={SHA}#{SHA}\"\n[[package]]\nname = \"b\"\nsource = \"git+https://x.org/r?rev={SHA}#{SHA}\"\n[[package]]\nname = \"c\"\nsource = \"git+https://x.org/r?tag=v1#{SHA}\"\n[[package]]\nname = \"d\"\nsource = \"git+https://x.org/r#{SHA}\"\n"
    );
    let found = cargo::lock_sources(&shared);
    assert_eq!(found.len(), 3);
    assert_eq!(found[0].packages, ["a", "b"]);
    assert_eq!(found[2].query, "");
    assert!(cargo::lock_sources("source = \"git+").is_empty());
}

#[test]
fn cargo_rewrite_changes_only_matching_rev_lines() {
    let text = format!(
        "a = {{ git = \"https://github.com/silex-forge/jaspe.git\", rev = \"{SHA}\", default-features = false }}\nb = {{ git = \"https://github.com/silex-forge/basalte\", rev = \"{SHA}\" }}\n"
    );
    let (out, n) = cargo::rewrite_pin(&text, "https://github.com/silex-forge/jaspe", SHA2).unwrap();
    assert_eq!(n, 1);
    assert!(out.contains(&format!("jaspe.git\", rev = \"{SHA2}\", default-features")));
    assert!(out.contains(&format!("basalte\", rev = \"{SHA}\"")));
    // Une étiquette seule n'est pas réécrite en silence.
    let tagged = "a = { git = \"https://github.com/silex-forge/gres\", tag = \"v1\" }\n";
    assert!(cargo::rewrite_pin(tagged, "https://github.com/silex-forge/gres", SHA2).is_err());
    // Rien à réécrire : zéro ligne.
    let (same, zero) =
        cargo::rewrite_pin("x = 1\n", "https://github.com/silex-forge/gres", SHA2).unwrap();
    assert_eq!((same.as_str(), zero), ("x = 1\n", 0));
}

// --- sortie de git

#[test]
fn ls_remote_output_is_hostile_data() {
    let good = format!("{SHA}\tHEAD\n{SHA2}\trefs/tags/v1.0.0\n{SHA}\trefs/tags/v1.0.0^{{}}\n");
    let refs = parse_ls_remote(good.as_bytes());
    assert_eq!(refs.len(), 3);
    assert_eq!(refs[1].name, "refs/tags/v1.0.0");
    // Lignes invalides ignorées : SHA court, sans tabulation, nom à option,
    // nom énorme, caractère de contrôle, octets non UTF-8, ligne vide.
    let hostile_lines = format!(
        "\n{short}\tHEAD\n{SHA} HEAD\n{SHA}\t--upload-pack=x\n{SHA}\t{huge}\n{SHA}\trefs/tags/\u{1b}[31m\n\u{ff}\u{fe}\n{SHA}\trefs/heads/ok\n",
        short = &SHA[..10],
        huge = "x".repeat(5000)
    );
    let refs = parse_ls_remote(hostile_lines.as_bytes());
    assert_eq!(refs.len(), 1, "{refs:?}");
    assert_eq!(refs[0].name, "refs/heads/ok");
    let mut raw = format!("{SHA}\trefs/heads/a\n").into_bytes();
    raw.extend_from_slice(&[0xff, 0xfe, b'\n', 0, 0]);
    assert_eq!(parse_ls_remote(&raw).len(), 1);
    // Borne du nombre de références.
    // La borne de 20 000 références se joue hors Miri (trop de lignes pour l'interprète).
    if !cfg!(miri) {
        let many = format!("{SHA}\trefs/heads/x\n").repeat(100_000);
        assert_eq!(parse_ls_remote(many.as_bytes()).len(), 20_000);
    }
}

#[test]
fn tag_version_keys_order_like_versions() {
    let key = |t: &str| version_key(t);
    assert_eq!(key("v0.4.1"), Some(vec![0, 4, 1]));
    assert_eq!(key("1.96.0"), Some(vec![1, 96, 0]));
    assert!(key("v0.10.0") > key("v0.9.9"));
    assert!(key("v1.0.0") > key("v0.99.99"));
    for not_version in [
        "latest",
        "v",
        "vx.1",
        "v1..2",
        "v1.2.3-rc1",
        "",
        "v1.2.",
        "v99999999999999999999.1",
    ] {
        assert_eq!(key(not_version), None, "{not_version}");
    }
    assert_eq!(key(&format!("v{}", ["1"; 20].join("."))), None);
}

#[test]
fn values_passed_to_git_are_checked() {
    for ok in [
        "/srv/depots/gres",
        "https://github.com/silex-forge/gres",
        "relatif/depot",
        "a-b",
    ] {
        assert_eq!(safe_arg(ok).unwrap(), ok);
    }
    // Jamais une option, jamais vide, jamais de contrôle, jamais énorme.
    for bad in [
        "-x",
        "--upload-pack=touch x",
        "-",
        "",
        "a\nb",
        "a\0b",
        "a\u{1b}[0m",
    ] {
        assert!(safe_arg(bad).is_err(), "{bad:?}");
    }
    assert!(safe_arg(&"a".repeat(5000)).is_err());
    assert!(safe_arg(&"a".repeat(4096)).is_ok());
}

// --- graphe

fn graph(edges: &[(&str, &[&str])]) -> ordre::Graph {
    let mut g: ordre::Graph = BTreeMap::new();
    for (node, deps) in edges {
        g.entry((*node).into())
            .or_default()
            .extend(deps.iter().map(|d| (*d).to_string()));
        for d in *deps {
            g.entry((*d).into()).or_default();
        }
    }
    g
}

#[test]
fn order_puts_dependencies_first_and_is_deterministic() {
    let g = graph(&[
        ("galet", &["basalte", "jaspe"]),
        ("jaspe", &["basalte"]),
        ("quartz", &["basalte"]),
        ("ardoise", &["basalte", "quartz", "onyx"]),
        ("pyrite", &["basalte", "ardoise"]),
    ]);
    let order = ordre::order(&g).unwrap();
    assert_eq!(
        order,
        [
            "basalte", "onyx", "jaspe", "quartz", "ardoise", "galet", "pyrite"
        ]
    );
    assert_eq!(ordre::order(&g).unwrap(), order);
}

#[test]
fn order_refuses_cycles_and_names_them() {
    let g = graph(&[("a", &["b"]), ("b", &["c"]), ("c", &["a"]), ("d", &[])]);
    let message = ordre::order(&g).unwrap_err();
    assert!(message.contains("cycle"), "{message}");
    assert!(message.contains("a -> b -> c -> a"), "{message}");
    let own = graph(&[("x", &["x"])]);
    assert!(ordre::order(&own).unwrap_err().contains("x -> x"));
    assert!(ordre::order(&ordre::Graph::new()).unwrap().is_empty());
}

#[test]
fn dependents_of_selects_the_cascade() {
    let g = graph(&[
        ("galet", &["basalte", "jaspe"]),
        ("jaspe", &["basalte"]),
        ("onyx", &[]),
    ]);
    let only: BTreeSet<String> = ordre::dependents_of(&g, "jaspe");
    assert_eq!(only, BTreeSet::from(["galet".to_string()]));
    let all = ordre::dependents_of(&g, "basalte");
    assert_eq!(
        all,
        BTreeSet::from(["galet".to_string(), "jaspe".to_string()])
    );
    assert!(ordre::dependents_of(&g, "inconnu").is_empty());
}

// --- JSON

#[test]
fn json_strings_are_escaped() {
    assert_eq!(
        json::string("a\"b\\c\nd\te\u{1}"),
        "\"a\\\"b\\\\c\\nd\\te\\u0001\""
    );
    assert_eq!(json::string("é"), "\"é\"");
    assert_eq!(json::string(""), "\"\"");
}

// --- campagnes (le manifeste est une entrée hostile)

#[test]
fn campaign_mutated_manifests_never_panic() {
    campaign("dependances-manifeste", 3000, |rng| {
        let mut bytes = VALID.as_bytes().to_vec();
        for _ in 0..rng.index(6) {
            match rng.index(4) {
                0 => bytes = hostile::truncated(rng, &bytes),
                1 if !bytes.is_empty() => {
                    let at = rng.index(bytes.len());
                    bytes[at] = rng.byte();
                }
                2 if !bytes.is_empty() => {
                    let at = rng.index(bytes.len());
                    bytes.insert(at, b"\"[]=#\n \\"[rng.index(8)]);
                }
                _ if !bytes.is_empty() => {
                    let at = rng.index(bytes.len());
                    bytes.remove(at);
                }
                _ => {}
            }
        }
        let text = String::from_utf8_lossy(&bytes);
        if let Ok(m) = manifest::parse(&text) {
            // Tout manifeste accepté tient ses invariants.
            assert!(!m.dependencies.is_empty() && m.dependencies.len() <= 256);
            let mut seen = BTreeSet::new();
            for d in &m.dependencies {
                assert!(valid_sha(&d.sha) && seen.insert(d.name.clone()));
                assert!(d.url.starts_with("https://") && !d.name.starts_with('-'));
                assert!(!d.paths.is_empty() && spdx::parse(&d.licence).is_ok());
                assert!(
                    d.paths
                        .iter()
                        .all(|p| !p.starts_with('/') && !p.contains(".."))
                );
            }
        }
        let _ = spdx::parse(&text);
        let _ = cargo::scan_manifest(&text);
        let _ = cargo::lock_sources(&text);
        let _ = parse_ls_remote(&bytes);
    });
}
