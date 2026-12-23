# Migration de Quartz vers `dependances.toml`

Relevé du 2026-12-23, relu contre `origin/main` (`9d6a8b3c924f`, 0.35.0) : toujours un `tag = "v0.4.1"` à remplacer ; `verifier` rejoué sur une archive de cette tête est rouge (1 écart) avant le changement, vert après (relevé initial : `travail/puce`, `1a8ff13`, 0.34.0) :

| Où | Quoi | Forme actuelle |
|---|---|---|
| `services/partition/Cargo.toml` | `gres-gpt` (Grès 0.4.1) | `tag = "v0.4.1"` (verrou : `services/Cargo.lock`, `a01418032cce…`) |
| `basalte.rev` | Basalte 0.33.0 | SHA complet |
| `crates/quartz-rtw89`, `services/wifi` | pilote `rtw89` de Linux (RTL8851BE), porté en Rust, pris sous BSD-3-Clause | **aucune révision de Linux notée** (`NOTICE` cite les fichiers, pas le commit) |

## Ce qu'il faut changer

1. `services/partition/Cargo.toml` : `tag = "v0.4.1"` → `rev = "a01418032cce52f65f500a68e2e8333540590ce4"`, puis `cargo update -p gres-gpt` dans `services/`.
2. Écrire `dependances.toml` (contenu exact ci-dessous).
3. **Établir la révision de Linux portée** et ajouter l'entrée ci-dessous : dans un clone de
   `https://github.com/torvalds/linux`, `git log -1 --format=%H <révision étudiée> -- drivers/net/wireless/realtek/rtw89`
   donne le commit ; la version du noyau va dans `version`. Tant que le SHA n'est
   pas écrit, `verifier` refuse l'entrée : c'est voulu (une origine inconnue ne se déclare pas).
   La licence `GPL-2.0 OR BSD-3-Clause` est acceptée par `verifier` parce que l'alternative
   BSD est permissive (Quartz prend la branche BSD) ; sous `GPL-2.0-only` seule, elle serait refusée.

```toml
# À AJOUTER quand le SHA est établi (ne pas l'écrire avant : le texte ci-dessous est refusé).
[[dependance]]
nom = "linux-rtw89"
url = "https://github.com/torvalds/linux"
sha = "<SHA de 40 caractères du commit de Linux dont rtw89 a été porté>"
version = "<version du noyau, par exemple 6.12>"
licence = "GPL-2.0 OR BSD-3-Clause"
nature = "porte"
chemins = ["crates/quartz-rtw89", "services/wifi"]
```

Le micrologiciel binaire de Realtek n'est pas distribué : il n'a pas d'entrée.

## `dependances.toml`

```toml
# Dépendances git de Quartz : voir le README de Grès (section « Dépendances »).
format = 1
licence_depot = "MIT OR Apache-2.0"

[[dependance]]
nom = "gres"
url = "https://github.com/silex-forge/gres"
sha = "a01418032cce52f65f500a68e2e8333540590ce4"
version = "0.4.1"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["services/partition/Cargo.toml"]

[[dependance]]
nom = "basalte"
url = "https://github.com/silex-forge/basalte"
sha = "409cf00ea57f32a222f00c02597d5c133c48e77a"
version = "0.33.0"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["basalte.rev"]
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
donne ce résultat après l'étape 1 (avant : un écart, l'étiquette).
