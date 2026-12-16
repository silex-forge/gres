#!/usr/bin/env python3
"""Mutants écrits à la main, commun aux dépôts de Silex (sur le modèle de
Quartz et d'Onyx) : chaque défaut injecté doit faire échouer les essais de
sa brique.

La liste vient du fichier que nomme `[mutants] liste` dans `porte.toml`
(`mutants.toml` par défaut) :

    [[mutant]]
    brique = "gres-gpt"
    fichier = "src/lib.rs"
    avant = "if found.is_some() {"
    apres = "if false {"

Chaque mutant est joué sur une **copie** des sources (`target/mutants/`) :
l'arbre de travail n'est jamais modifié, même si le script est interrompu.
La porte échoue si un mutant survit, si son texte d'origine n'apparaît pas
exactement une fois (liste périmée), ou s'il ne compile pas. Les essais
d'un mutant tournent sous un plafond d'espace d'adressage (`[mutants]
espace_adresse`, 3G par défaut : un mutant qui retire une borne échoue
vite au lieu de remplir la machine) et un délai (`delai`, 600 s).

Ce que cela vaut : les contrôles listés sont tenus par un essai. Ce que
cela ne vaut pas : une mutation systématique de tout le code.

Usage : mutants.py [--config porte.toml] [brique…]
"""
import argparse
import os
import pathlib
import resource
import shutil
import subprocess
import sys
import tomllib

ROOT = pathlib.Path.cwd()
WORK = ROOT / "target" / "mutants"
TREE = WORK / "tree"
# Ce que la copie prend de l'arbre : le reste (target/, .git/) est laissé.
COPIED_FILES = ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "clippy.toml")


def size(text):
    units = {"K": 1 << 10, "M": 1 << 20, "G": 1 << 30}
    text = str(text)
    return int(text[:-1]) * units[text[-1]] if text[-1] in units else int(text)


def load(config_path):
    with open(config_path, "rb") as file:
        config = tomllib.load(file).get("mutants", {})
    settings = {
        "liste": config.get("liste", "mutants.toml"),
        "espace_adresse": size(config.get("espace_adresse", "3G")),
        "delai": int(config.get("delai", 600)),
        "dossiers": config.get("dossiers", ["crates"]),
    }
    # La liste est rangée à côté du fichier de réglages.
    with open(pathlib.Path(config_path).parent / settings["liste"], "rb") as file:
        mutants = tomllib.load(file).get("mutant", [])
    for m in mutants:
        missing = {"brique", "fichier", "avant", "apres"} - m.keys()
        if missing:
            sys.exit(f"mutant incomplet ({', '.join(sorted(missing))}) : {m}")
    return settings, mutants


def apply(text, old, new):
    """Le texte muté, ou `None` si `old` n'y est pas exactement une fois
    (liste périmée, ou mutant ambigu)."""
    if text.count(old) != 1:
        return None
    return text.replace(old, new)


def copy_tree(folders):
    if TREE.exists():
        shutil.rmtree(TREE)
    TREE.mkdir(parents=True)
    for name in COPIED_FILES:
        if (ROOT / name).is_file():
            shutil.copy2(ROOT / name, TREE / name)
    for folder in folders:
        shutil.copytree(ROOT / folder, TREE / folder)


def cargo(arguments, settings, limited=False):
    """Code de sortie, ou `None` si le délai est dépassé."""
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = str(WORK / "target")
    env["CARGO_INCREMENTAL"] = "0"
    space = settings["espace_adresse"]

    def limit():
        resource.setrlimit(resource.RLIMIT_AS, (space, space))

    try:
        done = subprocess.run(
            ["cargo", *arguments, "--locked", "--offline"],
            cwd=TREE, env=env, capture_output=True, text=True,
            timeout=settings["delai"], preexec_fn=limit if limited else None)
    except subprocess.TimeoutExpired:
        return None
    return done.returncode


def crate_dir(brique, folders):
    for folder in folders:
        candidate = TREE / folder / brique
        if candidate.is_dir():
            return candidate
    return TREE / folders[0] / brique


def main():
    parser = argparse.ArgumentParser(description="Mutants écrits à la main")
    parser.add_argument("--config", default="porte.toml")
    parser.add_argument("briques", nargs="*")
    args = parser.parse_args()
    settings, mutants = load(ROOT / args.config)
    copy_tree(settings["dossiers"])
    failures, played = [], 0
    for m in mutants:
        if args.briques and m["brique"] not in args.briques:
            continue
        old, new = m["avant"], m["apres"]
        shown = " ".join(new.split())[:40]
        label = f"{m['brique']} {m['fichier']} : {old.strip().splitlines()[0][:60]} → {shown}"
        path = crate_dir(m["brique"], settings["dossiers"]) / m["fichier"]
        text = path.read_text() if path.is_file() else ""
        mutated = apply(text, old, new)
        if mutated is None:
            print(f"ABSENT       {label} ({text.count(old)} fois)", flush=True)
            failures.append(label)
            continue
        played += 1
        path.write_text(mutated)
        try:
            built = cargo(["test", "-q", "-p", m["brique"], "--no-run"], settings)
            if built != 0:
                verdict = "DÉLAI DÉPASSÉ À LA COMPILATION" if built is None else "NE COMPILE PAS"
                print(f"{verdict} {label}", flush=True)
                failures.append(label)
                continue
            killed = cargo(["test", "-q", "-p", m["brique"]], settings, limited=True) != 0
        finally:
            path.write_text(text)
        print(("tué          " if killed else "SURVIT       ") + label, flush=True)
        if not killed:
            failures.append(label)
    print(f"{played} mutants joués, {len(failures)} en défaut")
    return 1 if failures or played == 0 else 0


if __name__ == "__main__":
    sys.exit(main())
