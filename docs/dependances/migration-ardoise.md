# Migration d'Ardoise vers `dependances.toml`

Relevé du 2026-12-23, relu contre la tête publiée `v0.21.1` (`117b936abac6`) : mêmes épinglages, toujours trois `tag = "v0.4.1"` à remplacer ; `verifier` rejoué sur une archive de cette tête est rouge (3 écarts) avant le changement, vert après (relevé initial : `conception/chiffrement-au-repos`, `8d62c79`, 0.21.0) :

| Où | Quoi | Forme actuelle |
|---|---|---|
| `Cargo.toml` | `onyx-crypto` (Onyx 0.17.0) | `rev = "a7dd424d…"` |
| `Cargo.toml` | `gres-crc32`, `gres-essai`, `gres-gpt` (Grès 0.4.1) | `tag = "v0.4.1"` ×3 (verrou : `a01418032cce…`) |
| `basalte.rev` | Basalte 0.28.0 | SHA complet |
| `quartz.rev` | Quartz 0.20.0 | SHA complet |

## Ce qu'il faut changer

1. `Cargo.toml` : les trois `tag = "v0.4.1"` → `rev = "a01418032cce52f65f500a68e2e8333540590ce4"`, puis `cargo update -p gres-crc32 -p gres-essai -p gres-gpt`.
2. Écrire `dependances.toml` (contenu exact ci-dessous). Ses quatre dépendances sont des
   frères (`onyx`, `gres`, `basalte`, `quartz`) ; `ordre` en tire le graphe.
3. `scripts/` et `outils/` qui lisent `basalte.rev` et `quartz.rev` n'ont rien à changer :
   les fichiers restent, `verifier` les tient d'accord avec le manifeste.

## `dependances.toml`

```toml
# Dépendances git d'Ardoise : voir le README de Grès (section « Dépendances »).
format = 1
licence_depot = "MIT OR Apache-2.0"

[[dependance]]
nom = "onyx"
url = "https://github.com/silex-forge/onyx"
sha = "a7dd424de2c1ac3245f231a42db2684dde78e072"
version = "0.17.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["Cargo.toml"]

[[dependance]]
nom = "gres"
url = "https://github.com/silex-forge/gres"
sha = "a01418032cce52f65f500a68e2e8333540590ce4"
version = "0.4.1"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["Cargo.toml"]

[[dependance]]
nom = "basalte"
url = "https://github.com/silex-forge/basalte"
sha = "b77e720fad74cea35034893c44d9bbc93f2bbfec"
version = "0.28.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["basalte.rev"]

[[dependance]]
nom = "quartz"
url = "https://github.com/silex-forge/quartz"
sha = "89c5507b4570bc37965f81d918fb4639b27a0f96"
version = "0.20.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["quartz.rev"]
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
donne ce résultat après l'étape 1 (avant : trois écarts, une étiquette par crate de Grès).
