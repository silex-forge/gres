#!/usr/bin/env python3
"""Porte de qualité commune de Silex : chaque brique (crate) d'un espace de
travail Cargo vérifiée SEULE, réglée par le `porte.toml` du dépôt.

Pour chaque brique :
  1. format (`cargo fmt --check`) ;
  2. dépendances : seulement celles que `porte.toml` permet (préfixes de
     noms, par chemin) — ni tierce, ni d'un autre projet, ni `build.rs`,
     donc aucun C ; seule exception, le `core` facultatif d'une brique que
     `std` tire (`rustc-std-workspace-core` renommé `core`) ;
  3. en-têtes : `#![forbid(unsafe_code)]` toujours, `#![no_std]` sauf pour
     une brique de l'hôte (`[package.metadata.gres] hote = true`) ;
  4. sans fonctionnalité, puis avec chacune isolément : clippy
     `-D warnings` (toutes cibles) et, hors hôte, construction pour la
     cible sans `std` ;
  5. essais, documentation (avertissements refusés) ;
  6. fuzzing : `examples/fuzz.rs` joué `fuzz_secondes` secondes, sous un
     plafond d'espace d'adressage ;
  7. Miri, **un processus par essai**, `miri_taches` à la fois : chaque
     essai mesuré, plafond `miri_plafond` secondes, et la porte exige une
     marge de moitié (un essai à plus de la moitié du plafond échoue : la
     machine de l'intégration continue est plus lente). En tranches
     (`--tranche i/n`) pour répartir Miri entre des travaux.

Une étape n'est verte que si elle a produit tous ses résultats attendus
(chaque essai listé a un verdict, aucune liste vide).

Usage : porte.py [--sans-miri | --miri-seul] [--tranche i/n] [--mutants]
                 [--config porte.toml] [brique…]
"""
import argparse
import json
import os
import pathlib
import resource
import signal
import subprocess
import sys
import time
import tomllib

ROOT = pathlib.Path.cwd()


def step(text):
    print(f"\n== {text}", flush=True)


def fail(text):
    print(f"ÉCHEC : {text}", file=sys.stderr, flush=True)
    sys.exit(1)


def run(arguments, env=None, limit=None, timeout=None, capture=False):
    """Lance une commande ; échoue la porte si elle échoue."""
    def preexec():
        if limit:
            resource.setrlimit(resource.RLIMIT_AS, (limit, limit))

    try:
        done = subprocess.run(
            arguments,
            cwd=ROOT,
            env=env,
            preexec_fn=preexec if limit else None,
            timeout=timeout,
            capture_output=capture,
            text=True,
        )
    except subprocess.TimeoutExpired:
        fail(f"délai dépassé ({timeout} s) : {' '.join(arguments)}")
    if done.returncode != 0:
        if capture:
            print(done.stdout[-4000:], done.stderr[-4000:], file=sys.stderr)
        fail(f"code {done.returncode} : {' '.join(arguments)}")
    return done.stdout if capture else ""


def size(text):
    """« 3G », « 512M » ou un nombre d'octets."""
    units = {"K": 1 << 10, "M": 1 << 20, "G": 1 << 30}
    text = str(text)
    return int(text[:-1]) * units[text[-1]] if text[-1] in units else int(text)


def load_config(path):
    defaults = {
        "cible_sans_std": "x86_64-unknown-none",
        "chaine_miri": "nightly-2026-12-06",
        "miri_plafond": 300,
        "miri_taches": 2,
        "fuzz_secondes": 20,
        "fuzz_memoire": "2G",
        "dependances": [],
    }
    with open(path, "rb") as file:
        config = tomllib.load(file)
    porte = {**defaults, **config.get("porte", {})}
    porte["mutants"] = config.get("mutants", {})
    return porte


def metadata():
    meta = json.loads(
        run(["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"], capture=True)
    )
    members = set(meta["workspace_members"])
    packages = {p["name"]: p for p in meta["packages"] if p["id"] in members}
    return packages, meta["target_directory"]


def settings(package):
    """`[package.metadata.gres]` : `hote = true` (brique de l'hôte, `std`),
    `miri = false` (hors Miri, raison écrite à côté)."""
    return (package.get("metadata") or {}).get("gres", {})


def is_host(package):
    return bool(settings(package).get("hote"))


# Seule dépendance du registre permise : le `core` d'une brique que `std`
# tire (`rustc-dep-of-std`), facultatif et renommé `core`. Ce n'est pas du
# code : `pub use core::*`, remplacé par l'espace de travail de `library/`.
STD_CORE = "rustc-std-workspace-core"


STD_CORE_REQ = "^1.0.0"
STD_CORE_SOURCE = "registry+https://github.com/rust-lang/crates.io-index"
# La seule version que Cargo.lock peut figer, et sa somme de contrôle.
STD_CORE_LOCK = ("1.0.1", "aa9c45b374136f52f2d6311062c7146bff20fec063c3f5d46a410bd937746955")


def is_std_core(dep):
    """Le `core` de `rustc-dep-of-std` : nom, renommage, facultatif,
    dépendance normale, version et source du registre exactes."""
    return (
        dep["name"] == STD_CORE
        and dep.get("optional")
        and dep.get("rename") == "core"
        and dep.get("kind") is None
        and dep.get("req") == STD_CORE_REQ
        and dep.get("source") == STD_CORE_SOURCE
    )


def check_std_core_lock(path="Cargo.lock"):
    """Cargo.lock ne fige `rustc-std-workspace-core` qu'en une version, du
    registre, avec la somme de contrôle connue."""
    lock = tomllib.loads(pathlib.Path(path).read_text())
    found = [p for p in lock.get("package", []) if p["name"] == STD_CORE]
    wanted = [(STD_CORE_LOCK[0], STD_CORE_SOURCE, STD_CORE_LOCK[1])]
    got = [(p.get("version"), p.get("source"), p.get("checksum")) for p in found]
    if got and got != wanted:
        fail(f"Cargo.lock : {STD_CORE} inattendu : {got}")


def check_dependencies(name, package, allowed):
    foreign = []
    for dep in package["dependencies"]:
        if is_std_core(dep):
            continue
        path = dep.get("path")
        if not path or not any(dep["name"].startswith(prefix) for prefix in allowed):
            foreign.append(dep["name"])
    if any("custom-build" in t["kind"] for t in package["targets"]):
        foreign.append("build.rs")
    if foreign:
        fail(f"{name} dépend de ce que porte.toml ne permet pas : {', '.join(foreign)}")


def check_headers(name, package):
    lib = next((t for t in package["targets"] if "lib" in t["kind"]), None)
    if lib is None:
        return
    lines = pathlib.Path(lib["src_path"]).read_text().splitlines()
    wanted = ["#![forbid(unsafe_code)]"] + ([] if is_host(package) else ["#![no_std]"])
    for attribute in wanted:
        if attribute not in lines:
            fail(f"{name} : {attribute} manque en tête de {lib['src_path']}")


def check_crate(name, package, config):
    step(f"{name} : format")
    run(["cargo", "fmt", "-p", name, "--", "--check"])
    step(f"{name} : dépendances et en-têtes")
    check_dependencies(name, package, config["dependances"])
    check_headers(name, package)
    features = [""] + sorted(f for f in package["features"] if f != "default")
    for feature in features:
        flags = ["--no-default-features"] + (["--features", feature] if feature else [])
        step(f"{name} {feature or '(sans fonctionnalité)'} : clippy"
             + ("" if is_host(package) else ", construction sans std"))
        run(["cargo", "clippy", "-q", "-p", name, "--all-targets", *flags, "--", "-D", "warnings"])
        if not is_host(package):
            run(["cargo", "build", "-q", "-p", name, "--target", config["cible_sans_std"], *flags])
    step(f"{name} : essais")
    run(["cargo", "test", "-q", "-p", name, "--all-features"])
    step(f"{name} : documentation")
    run(["cargo", "doc", "-q", "-p", name, "--all-features", "--no-deps"],
        env={**os.environ, "RUSTDOCFLAGS": "-D warnings"})
    fuzz = pathlib.Path(package["manifest_path"]).parent / "examples" / "fuzz.rs"
    seconds = int(config["fuzz_secondes"])
    if fuzz.is_file() and seconds > 0:
        step(f"{name} : fuzzing, {seconds} s")
        run(["cargo", "build", "-q", "--release", "-p", name, "--example", "fuzz"])
        # Le programme seul sous le plafond d'espace d'adressage, pas cargo.
        binary = pathlib.Path(config["dossier_cible"]) / "release" / "examples" / "fuzz"
        run([str(binary), str(seconds)], limit=size(config["fuzz_memoire"]),
            timeout=seconds + 120)


def miri_tests(name, package, toolchain):
    """Les essais de la brique : (cible, nom), listés par Miri lui-même."""
    cargo = ["cargo", f"+{toolchain}", "miri", "test", "-q", "-p", name, "--all-features"]
    tests = []
    for target in package["targets"]:
        kinds = target["kind"]
        if "lib" in kinds:
            selector = ["--lib"]
        elif "test" in kinds:
            selector = ["--test", target["name"]]
        else:
            continue
        listed = run([*cargo, *selector, "--", "--list", "--format", "terse"], capture=True)
        names = [line[: -len(": test")] for line in listed.splitlines() if line.endswith(": test")]
        tests += [(selector, test) for test in names]
    # Un fichier d'essais peut être hors Miri (`#![cfg(not(miri))]`) ; une
    # brique entière, jamais.
    if not tests:
        fail(f"Miri : aucun essai listé pour {name}")
    return cargo, tests


def in_tranche(work, index, count):
    """La tranche `index` (de 1 à `count`) : un essai sur `count`, en
    alternance, pour que chaque tranche ait des essais de chaque brique."""
    return [w for i, w in enumerate(work) if i % count == index - 1]


def passed(returncode, output):
    """Un essai Miri est vert s'il a fini sans erreur ET que libtest dit
    qu'il a tourné (un filtre qui ne trouve rien rendrait 0 aussi)."""
    return returncode == 0 and (
        "test result: ok. 1 passed" in output or "0 failed; 1 ignored" in output)


def without_margin(results, ceiling):
    """Les essais verts qui ont pris plus de la moitié du plafond."""
    return [r for r in results if r[3] and r[2] > ceiling / 2]


def miri(selected, config, tranche):
    toolchain = config["chaine_miri"]
    ceiling = int(config["miri_plafond"])
    jobs = int(config["miri_taches"])
    if subprocess.run(["cargo", f"+{toolchain}", "miri", "--version"], cwd=ROOT,
                      capture_output=True).returncode != 0:
        fail(f"Miri absent pour {toolchain} (--sans-miri pour s'en passer)")
    work = []
    for name, package in selected:
        if settings(package).get("miri") is False:
            step(f"{name} : hors Miri (miri = false, raison dans son Cargo.toml)")
            continue
        cargo, tests = miri_tests(name, package, toolchain)
        work += [(name, cargo, selector, test) for selector, test in tests]
    index, count = tranche
    work = in_tranche(work, index, count)
    step(f"Miri : {len(work)} essais (tranche {index}/{count}), {jobs} à la fois, "
         f"plafond {ceiling} s, marge de moitié exigée ({ceiling // 2} s)")
    # Sortie de chaque essai dans un fichier (un tube plein bloquerait
    # l'essai) ; chaque essai dans son groupe de processus, tué en entier
    # au plafond (cargo-miri lance l'interprète en sous-processus).
    logs = pathlib.Path(config["dossier_cible"]) / "porte-miri"
    logs.mkdir(parents=True, exist_ok=True)
    running, results = [], []
    queue = list(enumerate(work))
    while queue or running:
        while queue and len(running) < jobs:
            rank, (name, cargo, selector, test) = queue.pop(0)
            log = open(logs / f"{rank}.log", "w+")
            process = subprocess.Popen(
                [*cargo, *selector, "--", "--exact", test],
                cwd=ROOT, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
            running.append((name, test, process, time.monotonic(), log))
        time.sleep(0.2)
        for item in list(running):
            name, test, process, start, log = item
            elapsed = time.monotonic() - start
            if process.poll() is None and elapsed < ceiling:
                continue
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait()
            log.seek(0)
            output = log.read(1 << 20)
            log.close()
            results.append((name, test, elapsed, passed(process.returncode, output), output))
            running.remove(item)
    if len(results) != len(work):
        fail(f"Miri : {len(work)} essais listés, {len(results)} verdicts")
    slow = sorted(results, key=lambda r: -r[2])
    print("Les plus lents :")
    for name, test, elapsed, _, _ in slow[:8]:
        print(f"  {elapsed:7.1f} s  {name} {test}")
    failed = [r for r in results if not r[3]]
    for name, test, elapsed, _, output in failed:
        print(f"--- {name} {test} ({elapsed:.0f} s)\n{output[-3000:]}", file=sys.stderr)
    beyond = without_margin(results, ceiling)
    for name, test, elapsed, _, _ in beyond:
        print(f"marge perdue : {name} {test} a pris {elapsed:.0f} s (plus de {ceiling // 2} s)",
              file=sys.stderr)
    if failed or beyond:
        fail(f"Miri : {len(failed)} en échec, {len(beyond)} sans marge")
    print(f"Miri : {len(results)} essais verts, tous sous {ceiling // 2} s")


def main():
    parser = argparse.ArgumentParser(description="Porte de qualité commune de Silex")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--sans-miri", action="store_true")
    mode.add_argument("--miri-seul", action="store_true")
    parser.add_argument("--tranche", default="1/1")
    parser.add_argument("--mutants", action="store_true")
    parser.add_argument("--config", default="porte.toml")
    parser.add_argument("briques", nargs="*")
    args = parser.parse_args()
    index, count = (int(x) for x in args.tranche.split("/"))
    if not 1 <= index <= count:
        fail(f"tranche impossible : {args.tranche}")
    config = load_config(ROOT / args.config)
    all_packages, config["dossier_cible"] = metadata()
    check_std_core_lock(ROOT / "Cargo.lock")
    names = args.briques or sorted(all_packages)
    unknown = [n for n in names if n not in all_packages]
    if unknown:
        fail(f"briques inconnues : {', '.join(unknown)}")
    selected = [(n, all_packages[n]) for n in names]
    if not args.miri_seul:
        for name, package in selected:
            check_crate(name, package, config)
    if not args.sans_miri:
        miri(selected, config, (index, count))
    if args.mutants:
        step("mutants")
        here = pathlib.Path(__file__).resolve().parent
        run([sys.executable, "-I", str(here / "mutants.py"), "--config", args.config, *names])
    step("porte : tout est vert")


if __name__ == "__main__":
    main()
