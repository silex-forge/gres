# Migration de Tourmaline vers `dependances.toml`

Relevé du 2026-12-23, relu contre la tête publiée `v0.8.0` (`ae1fe18e6442`) : rien n'a changé, `verifier` rejoué sur une archive de cette tête est vert :

| Où | Quoi | Forme actuelle |
|---|---|---|
| `Cargo.toml` | `onyx-crypto` et `onyx-rustls` (Onyx 0.16.1) | `rev = "d9b3149419d8…"` (déjà un SHA complet) |

Rien à changer dans `Cargo.toml` ni dans `Cargo.lock` : Tourmaline épingle déjà
par SHA. Les versions des crates du registre de son `porte.toml` (`[dependances]`)
restent où elles sont : le registre n'est pas du périmètre de Grès 0.5.0.

## `dependances.toml`

```toml
# Dépendances git de Tourmaline : voir le README de Grès (section « Dépendances »).
format = 1
licence_depot = "MIT OR Apache-2.0"

[[dependance]]
nom = "onyx"
url = "https://github.com/silex-forge/onyx"
sha = "d9b3149419d8b4f5538bf767fc10aadee2c2ce52"
version = "0.16.1"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["Cargo.toml"]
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
donne ce résultat sans aucun changement du dépôt.
