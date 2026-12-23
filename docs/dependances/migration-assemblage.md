# Migration de l'assemblage (dépôt `silex`) vers `dependances.toml`

Relevé du 2026-12-23 (tête `b840ad3`, 0.42.0) : l'assemblage n'a aucune dépendance
git dans ses `Cargo.toml` (les frères y sont pris **par chemin**, `../basalte`…) ;
ses sept épinglages vivent dans `systeme/epinglage.toml` (`nom = "sha" # version`),
lus par `outils/freres.sh` (qui en tire `freres/<nom>` par `git archive`) et
par `systeme/xtask/src/pins.rs`, `outils/cle-recente.sh`, `.github/workflows/ci.yml`
(références dans `README.md`, `docs/etat.md`, `docs/manual/dev.html`, `CHANGELOG.md`).

## Ce qu'il faut changer

1. Écrire `dependances.toml` (contenu exact ci-dessous) ; il **remplace**
   `systeme/epinglage.toml`, qui est supprimé : un seul manifeste.
2. Faire lire `dependances.toml` à ceux qui lisaient `epinglage.toml`. Le format est
   volontairement lisible ligne à ligne : dans chaque table, la ligne `nom = "…"`
   puis la ligne `sha = "…"`. Pour `outils/freres.sh` :

```sh
# Lit les couples (nom, sha) de dependances.toml, une table [[dependance]] après l'autre.
while IFS= read -r line; do
  if [[ $line =~ ^nom[[:space:]]*=[[:space:]]*\"([a-z0-9._-]+)\" ]]; then name=${BASH_REMATCH[1]}; fi
  if [[ $line =~ ^sha[[:space:]]*=[[:space:]]*\"([0-9a-f]{40})\" && -n ${name:-} ]]; then
    rev=${BASH_REMATCH[1]}
    # … le corps actuel de la boucle, avec $name et $rev …
    name=
  fi
done <"$root/dependances.toml"
```

   `pins.rs` (xtask) et `cle-recente.sh` suivent le même principe ; `xtask` peut aussi
   appeler `gres-dependances etat --json` pour le retard sur les amonts.
3. La porte de l'assemblage lance `gres-dependances verifier` (l'existence de
   `outils/freres.sh` est tout ce qu'il y vérifie : les frères sont pris par chemin) et la mise à jour
   d'un frère passe par `gres-dependances maj <nom>`.

## `dependances.toml`

```toml
# Dépendances de l'assemblage Silex : les sept dépôts frères contre lesquels
# il est construit et ses scénarios joués (remplace systeme/epinglage.toml).
format = 1
licence_depot = "MIT OR Apache-2.0"

[[dependance]]
nom = "ardoise"
url = "https://github.com/silex-forge/ardoise"
sha = "05caa75bf608addcfeb48a31995c563219186bfc"
version = "0.18.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "basalte"
url = "https://github.com/silex-forge/basalte"
sha = "a204be8e99048e035dcb8451a77a6cc944ad94c2"
version = "0.29.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "galet"
url = "https://github.com/silex-forge/galet"
sha = "fe285e5cd191b81b193976ae0458dc1fc04598c1"
version = "0.8.1"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "jaspe"
url = "https://github.com/silex-forge/jaspe"
sha = "95dcca930d8f75416607ecca728245852ed487dc"
version = "0.68.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "onyx"
url = "https://github.com/silex-forge/onyx"
sha = "d9b3149419d8b4f5538bf767fc10aadee2c2ce52"
version = "0.16.1"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "quartz"
url = "https://github.com/silex-forge/quartz"
sha = "a7ff40d1e0a70a5e03ec4a325b4bb3f8ebeaf2ce"
version = "0.34.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "tourmaline"
url = "https://github.com/silex-forge/tourmaline"
sha = "8216d9ae542af0908fdc3bb74d90d9977c17fd01"
version = "0.7.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]
```

## Vérifier

Depuis la racine du dépôt, avec l'outil de Grès (`cargo run -p gres-dependances --`
depuis un clone de Grès, ou le binaire construit) :

```sh
gres-dependances verifier --depot .
```

Le résultat attendu : `dépôt cohérent : N dépendance(s) vérifiée(s)`. Cette
page a été essayée : le manifeste ci-dessus, posé sur une copie des
`Cargo.toml`, `Cargo.lock` et `*.rev` du dépôt (relevée le 2026-12-23),
donne ce résultat (sur une copie réduite à `outils/freres.sh`).
