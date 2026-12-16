#!/usr/bin/env bash
# Porte de qualité de Grès : chaque brique vérifiée SEULE.
# Usage : ./check.sh [--no-miri | --miri-only] [--mutants] [brique…]
#   sans brique : toutes celles de l'espace de travail ;
#   --no-miri   : sans Miri (pour itérer vite) ;
#   --miri-only : Miri seul ;
#   --mutants   : en plus, la liste de mutants (scripts/mutants.py).
# Pour chaque brique : format, aucune dépendance hors de Grès (ni tierce, ni
# d'un autre projet de Silex, ni script de construction : donc aucun C),
# `#![no_std]` et `#![forbid(unsafe_code)]` en tête, puis, sans
# fonctionnalité et avec chaque fonctionnalité isolément : clippy
# `-D warnings` et construction pour `x86_64-unknown-none` ; enfin essais,
# documentation, fuzzing (`examples/fuzz.rs`, FUZZ_SECONDS secondes, 20 par
# défaut) et Miri (MIRI_SECONDS secondes au plus par brique, 900 par
# défaut). Une brique de l'hôte (`[package.metadata.gres] hote = true` :
# outils d'essai, banc) tire `std` : ni `#![no_std]` exigé, ni construction
# pour la cible sans `std`. `miri = false` (avec sa raison écrite dans le
# Cargo.toml de la brique) la retire de Miri.
# REQUIRE_MIRI=1 : échec si la chaîne de Miri manque (au lieu de sauter).
# Sur une machine partagée, lancer dans un cgroup à mémoire plafonnée.
set -euo pipefail

cd "$(dirname "$0")"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"

# Chaîne nocturne figée qui porte Miri (la chaîne stable vient de
# `rust-toolchain.toml`).
MIRI_TOOLCHAIN="${MIRI_TOOLCHAIN:-nightly-2026-12-06}"

step() { printf '\n== %s\n' "$*"; }

MIRI=1 CHECKS=1 MUTANTS=0
crates=()
for arg in "$@"; do
    case "$arg" in
        --no-miri) MIRI=0 ;;
        --miri-only) CHECKS=0 ;;
        --mutants) MUTANTS=1 ;;
        -*) echo "usage : $0 [--no-miri | --miri-only] [--mutants] [brique…]" >&2; exit 2 ;;
        *) crates+=("$arg") ;;
    esac
done

# Description des briques, tirée de `cargo metadata` : nom, fonctionnalités,
# dépendances (nom et chemin), cibles de construction.
metadata="$(cargo metadata --format-version 1 --no-deps --locked)"
describe() {
    python3 -I -c '
import json, sys
meta = json.load(sys.stdin)
what, name = sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else None
packages = [p for p in meta["packages"] if p["id"] in meta["workspace_members"]]
if what == "names":
    print("\n".join(sorted(p["name"] for p in packages)))
    sys.exit(0)
package = next(p for p in packages if p["name"] == name)
gres = (package.get("metadata") or {}).get("gres", {})
if what == "host":
    print("1" if gres.get("hote") else "0")
elif what == "miri":
    print("0" if gres.get("miri") is False else "1")
elif what == "features":
    print("\n".join(sorted(f for f in package["features"] if f != "default")))
elif what == "foreign":
    # Toute dépendance (normale, d essai, de construction) doit être une
    # autre brique, par chemin, dans crates/.
    for dep in package["dependencies"]:
        path = dep.get("path") or ""
        if not dep["name"].startswith("gres-") or "/crates/" not in path:
            print(dep["name"])
    for target in package["targets"]:
        if "custom-build" in target["kind"]:
            print("build.rs")
' "$@" <<<"$metadata"
}

if ((${#crates[@]} == 0)); then
    mapfile -t crates < <(describe names)
fi

check_crate() {
    local crate="$1" dir="crates/$1" foreign feature host attributes
    host="$(describe host "$crate")"
    step "$crate : format"
    cargo fmt -p "$crate" -- --check

    step "$crate : rien hors de Grès"
    foreign="$(describe foreign "$crate")"
    if [[ -n "$foreign" ]]; then
        echo "$crate dépend de ce qui n'est pas une brique de Grès : $foreign" >&2
        return 1
    fi
    attributes=('#![forbid(unsafe_code)]')
    ((host)) || attributes+=('#![no_std]')
    for attribute in "${attributes[@]}"; do
        if ! grep -qxF "$attribute" "$dir/src/lib.rs"; then
            echo "$crate : $attribute manque en tête de src/lib.rs" >&2
            return 1
        fi
    done

    # Sans fonctionnalité, puis chacune isolément.
    local features=("") flags
    mapfile -t -O 1 features < <(describe features "$crate")
    for feature in "${features[@]}"; do
        flags=(--no-default-features)
        [[ -n "$feature" ]] && flags+=(--features "$feature")
        if ((host)); then
            step "$crate ${feature:-(sans fonctionnalité)} : clippy (brique de l'hôte)"
            cargo clippy -p "$crate" --all-targets "${flags[@]}" -- -D warnings
        else
            step "$crate ${feature:-(sans fonctionnalité)} : clippy, construction no_std"
            cargo clippy -p "$crate" --all-targets "${flags[@]}" -- -D warnings
            cargo build --quiet -p "$crate" --target x86_64-unknown-none "${flags[@]}"
        fi
    done

    step "$crate : essais"
    cargo test --quiet -p "$crate" --all-features

    step "$crate : documentation (avertissements refusés)"
    RUSTDOCFLAGS="-D warnings" cargo doc --quiet -p "$crate" --all-features --no-deps

    if [[ -f "$dir/examples/fuzz.rs" ]] && ((${FUZZ_SECONDS:-20} > 0)); then
        step "$crate : fuzzing (${FUZZ_SECONDS:-20} s)"
        cargo build --quiet --release -p "$crate" --example fuzz
        # Espace d'adressage plafonné : une boucle qui alloue échoue vite.
        (
            ulimit -v 2097152
            timeout "$((${FUZZ_SECONDS:-20} + 120))" \
                "target/release/examples/fuzz" "${FUZZ_SECONDS:-20}"
        )
    fi
}

miri_crate() {
    local crate="$1"
    if [[ "$(describe miri "$crate")" == 0 ]]; then
        step "$crate : hors Miri (\`miri = false\`, raison dans son Cargo.toml)"
        return
    fi
    step "$crate : Miri (${MIRI_SECONDS:-900} s au plus)"
    timeout "${MIRI_SECONDS:-900}" cargo "+${MIRI_TOOLCHAIN}" miri test --quiet -p "$crate" --all-features
}

if ((CHECKS)); then
    for crate in "${crates[@]}"; do
        check_crate "$crate"
    done
fi

if ((MIRI)); then
    if cargo "+${MIRI_TOOLCHAIN}" miri --version >/dev/null 2>&1; then
        for crate in "${crates[@]}"; do
            miri_crate "$crate"
        done
    elif [[ "${REQUIRE_MIRI:-0}" == 1 || "$CHECKS" == 0 ]]; then
        echo "Miri absent pour ${MIRI_TOOLCHAIN} alors qu'il est exigé" >&2
        exit 1
    else
        step "Miri absent pour ${MIRI_TOOLCHAIN} : étape sautée"
    fi
fi

if ((MUTANTS)); then
    step "mutants : ${crates[*]}"
    python3 -I scripts/mutants.py "${crates[@]}"
fi

step "check.sh : tout est vert"
