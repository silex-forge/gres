# Migration de Pyrite vers `dependances.toml`

Ce que Pyrite épingle, relevé le 2026-12-23 et relu contre `origin/main` (`f654cac96979`, 0.19.2 dans `Cargo.toml`) : mêmes épinglages ; `verifier` rejoué sur une archive de cette tête est rouge (2 écarts, deux `tag`) avant le changement, vert après :

| Où | Quoi | Forme actuelle |
|---|---|---|
| `crates/pyrite-banc/Cargo.toml` | `gres-banc` (Grès 0.4.1) | `tag = "v0.4.1"` (verrou : `a01418032cce…`) |
| `toolchain/sbuild/Cargo.toml` | `onyx-crypto` (Onyx 0.13.0) | `tag = "v0.13.0"` (verrou de `sbuild` : `aaf71fd109be…`) |
| `basalte.rev` | Basalte 0.29.0 | SHA complet |
| `ardoise.rev` | Ardoise 0.16.1 | SHA complet |
| `toolchain/patches/*.patch` (22), `toolchain/compilateur/*.patch` (7) | Rust 1.96.0 (bibliothèque standard et compilateur corrigés) | archive officielle `rustc-1.96.0-src.tar.xz`, somme dans `scripts/chaine.sh` ; commit de la version `ac68faa20c58` (`rustc +1.96.0 -vV`) |

## Ce qu'il faut changer

1. **Deux étiquettes deviennent des SHA** (une étiquette se déplace ; `verifier`
   la refuse) :
   - `crates/pyrite-banc/Cargo.toml` : `tag = "v0.4.1"` → `rev = "a01418032cce52f65f500a68e2e8333540590ce4"` ;
   - `toolchain/sbuild/Cargo.toml` : `tag = "v0.13.0"` → `rev = "aaf71fd109be5e28343550d89aea143a65512af6"`.
   Puis relancer un `cargo update -p gres-banc` (et `-p onyx-crypto` dans
   `toolchain/sbuild`) pour que les verrous notent `?rev=` ; le SHA ne change pas.
2. Écrire `dependances.toml` à la racine (contenu exact ci-dessous).
3. `NOTICE` : « pris à son tag publié » devient « pris au SHA de `dependances.toml` ».
4. Ajouter `gres-dependances verifier` à la porte (`scripts/porte.sh`).

Hors périmètre de Grès 0.5.0, et donc absent du manifeste : les crates du
registre (`libwild` 0.10.0 et ses correctifs `toolchain/crates/*-silex.patch`,
`iced-x86`, `object`…), tenues par leur `Cargo.lock`.

## `dependances.toml`

```toml
# Dépendances git de Pyrite : voir le README de Grès (section « Dépendances »).
format = 1
licence_depot = "MIT OR Apache-2.0"

[[dependance]]
nom = "gres"
url = "https://github.com/silex-forge/gres"
sha = "a01418032cce52f65f500a68e2e8333540590ce4"
version = "0.4.1"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["crates/pyrite-banc/Cargo.toml"]

[[dependance]]
nom = "onyx"
url = "https://github.com/silex-forge/onyx"
sha = "aaf71fd109be5e28343550d89aea143a65512af6"
version = "0.13.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["toolchain/sbuild/Cargo.toml"]

[[dependance]]
nom = "basalte"
url = "https://github.com/silex-forge/basalte"
sha = "a204be8e99048e035dcb8451a77a6cc944ad94c2"
version = "0.29.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["basalte.rev"]

[[dependance]]
nom = "ardoise"
url = "https://github.com/silex-forge/ardoise"
sha = "159406444110e37f00109ae46b7d62cbb376e1b3"
version = "0.16.1"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["ardoise.rev"]

# Rust 1.96.0 reconstruit sur l'hôte : la bibliothèque standard et le
# compilateur reçoivent les correctifs de toolchain/patches et de
# toolchain/compilateur (archive officielle, commit de la version).
[[dependance]]
nom = "rust"
url = "https://github.com/rust-lang/rust"
sha = "ac68faa20c58cbccd01ee7208bf3b6e93a7d7f96"
version = "1.96.0"
licence = "MIT OR Apache-2.0"
nature = "porte"
chemins = ["toolchain/compilateur", "toolchain/patches"]
correctifs = "toolchain/patches"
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
donne ce résultat après les deux changements de l'étape 1 (avant : deux écarts, une étiquette par fichier).
