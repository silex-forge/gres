# Migration de Galet vers `dependances.toml`

Relevé du 2026-12-23, relu contre la tête publiée `v0.11.0` (`72749ae5787f`) : les épinglages sont les mêmes, `verifier` rejoué sur une archive de cette tête est vert (relevé initial : branche `travail/audit`, `4d6245c`, 0.8.1) :

| Où | Quoi | Forme actuelle |
|---|---|---|
| `Cargo.toml` | cinq crates `basalte-*` (Basalte 0.10.1) | `rev = "ceb59d2d…"`, URL en `….git` |
| `Cargo.toml` | cinq crates `jaspe-*` (Jaspe 0.41.5) | `rev = "b77533af…"`, URL en `….git` |
| `jaspe.rev` | Jaspe 0.41.5 | même SHA que `Cargo.toml` |

Rien à changer : les SHA sont déjà complets et d'accord entre `Cargo.toml` et
`jaspe.rev` ; l'outil compare les URL sans leur `.git` final. (Le code de Galet
« vient du dépôt de Basalte, historique compris » : cette origine est un historique
git fusionné, sans révision de référence ; elle reste dans `NOTICE`.)

## `dependances.toml`

```toml
# Dépendances git de Galet : voir le README de Grès (section « Dépendances »).
format = 1
licence_depot = "MIT OR Apache-2.0"

[[dependance]]
nom = "basalte"
url = "https://github.com/silex-forge/basalte"
sha = "ceb59d2d367a130a56f2f56d7fe11037a78637ce"
version = "0.10.1"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["Cargo.toml"]

[[dependance]]
nom = "jaspe"
url = "https://github.com/silex-forge/jaspe"
sha = "b77533afc3b50be2df9bf4a759dbf368e2c016de"
version = "0.41.5"
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["Cargo.toml", "jaspe.rev"]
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
