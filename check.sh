#!/usr/bin/env bash
# Porte de qualité de Grès : les outils communs de Silex (`outils/`), réglés
# par `porte.toml`, la liste de mutants dans `mutants.toml`.
# Usage : ./check.sh [--sans-miri | --miri-seul] [--tranche i/n] [--mutants] [brique…]
#   sans brique  : toutes celles de l'espace de travail ;
#   --sans-miri  : sans Miri (pour itérer vite) ;
#   --miri-seul  : Miri seul, un processus par essai, en tranche i sur n ;
#   --mutants    : en plus, les mutants (outils/mutants.py).
# Le détail des étapes est en tête d'`outils/porte.py`. Sur une machine
# partagée, lancer dans un cgroup à mémoire plafonnée.
set -euo pipefail

cd "$(dirname "$0")"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"

# Les outils de la porte, essayés avant de juger quoi que ce soit.
python3 -I outils/essai_outils.py
exec python3 -I outils/porte.py "$@"
