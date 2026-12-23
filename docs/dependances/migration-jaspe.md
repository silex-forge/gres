# Migration de Jaspe vers `dependances.toml`

Relevé du 2026-12-23, relu contre la tête publiée `v0.69.0` (`8619b362f75c`) : rien n'a changé, `verifier` rejoué sur une archive de cette tête est vert pour les deux entrées : Jaspe n'a **aucune dépendance git**
dans ses `Cargo.toml` et aucun fichier `*.rev`. Ses origines sont du code et des
ressources **copiés** :

| Où | Origine | Précision |
|---|---|---|
| `crates/jaspe-vt` | `rustty-vt` du dépôt rustty, révision `fe3fe12` (`fe3fe12750159b33dbc098e8ad13940f06a5123c`), MIT OR Apache-2.0 | copiée puis adaptée ; rustty n'est jamais modifié (`crates/jaspe-vt/NOTICE`) |
| `assets/icons/iconpark` | IconPark, commit `8dc132da4c85671ba6a5962c87aa2bdafbf158e9`, Apache-2.0 | 73 SVG intacts |
| `assets/fonts` | Atkinson Hyperlegible Next 2.001 et JetBrains Mono 2.211, OFL 1.1, depuis `google/fonts` | **révision de `google/fonts` non notée** |
| `third_party/unicode` | fichiers Unicode 18.0.0 de unicode.org | pas un dépôt git : reste dans `NOTICE` |
| `crates/jaspe-text/…/width.rs` | tables dérivées de `unicode-width` 0.2.2 (registre) | reste dans `NOTICE` |

## Ce qu'il faut faire

1. Écrire `dependances.toml` (contenu exact ci-dessous : rustty et IconPark).
2. Établir la révision de `google/fonts` d'où les deux polices ont été prises
   (`git log -1 -- ofl/atkinsonhyperlegiblenext` dans un clone, à la date du
   téléchargement), puis ajouter :

```toml
# À AJOUTER quand le SHA est établi (le texte ci-dessous est refusé tant qu'il n'est pas remplacé).
[[dependance]]
nom = "google-fonts"
url = "https://github.com/google/fonts"
sha = "<SHA de 40 caractères>"
version = "<date ou étiquette>"
licence = "OFL-1.1"
nature = "copie"
chemins = ["assets/fonts"]
```

## `dependances.toml`

```toml
# Dépendances git de Jaspe : voir le README de Grès (section « Dépendances »).
format = 1
licence_depot = "MIT OR Apache-2.0"

# Émulateur de terminal copié de rustty puis adapté (no_std + alloc,
# analyseur et tables de largeur réécrits, images retirées) ; rustty
# lui-même n'est jamais modifié. Voir crates/jaspe-vt/NOTICE.
[[dependance]]
nom = "rustty"
url = "https://github.com/yrbane/rustty"
sha = "fe3fe12750159b33dbc098e8ad13940f06a5123c"
version = "fe3fe12"
licence = "MIT OR Apache-2.0"
nature = "copie"
chemins = ["crates/jaspe-vt"]

# 73 icônes SVG intactes (assets/icons/iconpark/NOTICE).
[[dependance]]
nom = "iconpark"
url = "https://github.com/bytedance/IconPark"
sha = "8dc132da4c85671ba6a5962c87aa2bdafbf158e9"
version = "8dc132d"
licence = "Apache-2.0"
nature = "copie"
chemins = ["assets/icons/iconpark"]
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
donne ce résultat (Jaspe n'a aucun changement à faire pour ces deux entrées).
