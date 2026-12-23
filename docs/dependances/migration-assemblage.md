# Migration de l'assemblage (dépôt `silex`) vers `dependances.toml`

Relevé du 2026-12-23, corrigé après l'adoption réelle par l'assemblage (0.44.0,
tête `2be7077`) : l'assemblage prend ses sept frères **par chemin** (`../basalte`…) mais a
**aussi deux dépendances git**, dans `systeme/xtask/Cargo.toml` :

| Où | Quoi | Forme |
|---|---|---|
| `systeme/xtask/Cargo.toml` | `gres-crc32` et `gres-gpt` (Grès 0.4.1) | `git = ".../gres"` ; épinglées par étiquette (`tag = "v0.4.1"`) avant la migration, refusées par `verifier` ; devenues `rev = "a01418032cce52f65f500a68e2e8333540590ce4"` |
| `systeme/epinglage.toml` (avant) | sept SHA de frères, `nom = "sha" # version` | lus par `outils/freres.sh`, `systeme/xtask/src/pins.rs`, `outils/cle-recente.sh`, `.github/workflows/ci.yml` |

Sans l'entrée `gres`, `verifier` refuse le dépôt : « dépendance git non déclarée » pour
`systeme/xtask/Cargo.toml`. (Le relevé de 0.5.0 l'avait oubliée.)

## Ce qu'il faut changer

1. Dans `systeme/xtask/Cargo.toml`, `tag = "v0.4.1"` → `rev = "a01418032cce52f65f500a68e2e8333540590ce4"` pour `gres-crc32` et `gres-gpt` (puis `cargo update -p gres-crc32 -p gres-gpt`).
2. Écrire `dependances.toml` (contenu ci-dessous, tel que l'assemblage l'a écrit) ; il **remplace**
   `systeme/epinglage.toml`, qui est supprimé : un seul manifeste.
3. Faire lire `dependances.toml` à ceux qui lisaient `epinglage.toml`. Le format est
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
4. La porte de l'assemblage lance `gres-dependances verifier` (pour les frères pris par chemin, il ne vérifie que l'existence de
   `outils/freres.sh` ; pour `gres`, le `Cargo.toml` de `xtask` et son `Cargo.lock`) et la mise à jour
   d'un frère passe par `gres-dependances maj <nom>`.

Ce que l'assemblage a appris en l'adoptant :

- **Une seule table par URL** : le manifeste refuse deux tables d'une même URL. L'assemblage
  a voulu aussi épingler la révision de Grès qui fournit l'outil lui-même
  (`outils/gres-dependances.sh`, qui prend l'outil par `git archive` à une révision fixe) : ce n'est
  pas une dépendance compilée, elle reste dans le script, la table `gres` est celle que `xtask` compile.
- **Deux copies liées d'une même révision** : l'assemblage prenait `gres-gpt` à la fois par
  `tag = "v0.4.1"` (dans un frère) et par `rev = "a014180…"` (dans son `xtask`). Même SHA, mais cargo
  écrit deux sources dans `Cargo.lock` (`?tag=v0.4.1#a014180…` et `?rev=a014180…#a014180…`) : deux
  copies liées des crates. Depuis Grès 0.5.2, `verifier` le signale (« deux sources distinctes pour la même
  révision »), avec les paquets de chaque source ; même chose pour `branch` + `rev`. À changer : n'épingler
  l'amont que par `rev = "<sha>"`, partout, y compris dans le `Cargo.toml` du **frère** qui tire le paquet
  (`cargo tree -i <paquet>` dit lequel), puis republier ce frère. Un SHA différent, lui, relève du
  diagnostic « deux révisions » de 0.5.1.
- **Commentaires libres** : une ligne de commentaire `# publication : …` dans chaque table (et un
  en-tête daté) est ignorée par l'analyse ; l'assemblage s'en sert pour la table des révisions de son README.
- **Ce que l'outil ne couvre pas** : le contenu des copies de `freres/` (relu contre les objets Git),
  les copies imbriquées (le Basalte de Quartz et d'Ardoise…), l'état de publication de chaque frère.

## `dependances.toml`

Le contenu réel de l'assemblage (0.44.0) :

```toml
# Dépendances de l'assemblage Silex : les sept dépôts frères contre lesquels
# il est construit et ses scénarios joués (remplace systeme/epinglage.toml,
# format de Grès 0.5.0, vérifié par `gres-dependances verifier`). Les frères
# sont pris par chemin (`freres/<nom>`, posés par outils/freres.sh) ; la
# ligne `# publication : …` de chaque table, et la date ci-dessous, font la
# table des révisions du README (`cargo xtask revisions`).
# publication vérifiée le 2026-12-23
format = 1
licence_depot = "MIT OR Apache-2.0"

[[dependance]]
nom = "ardoise"
url = "https://github.com/silex-forge/ardoise"
sha = "117b936abac66a8b495dce0f7f0048ac1305f116"
version = "0.21.1"
# publication : étiquette `v0.21.1`
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "basalte"
url = "https://github.com/silex-forge/basalte"
sha = "409cf00ea57f32a222f00c02597d5c133c48e77a"
version = "0.33.0"
# publication : étiquette `v0.33.0`
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "galet"
url = "https://github.com/silex-forge/galet"
sha = "72749ae5787f141adcaa20e6df9f59422020759b"
version = "0.11.0"
# publication : étiquette `v0.11.0`
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "jaspe"
url = "https://github.com/silex-forge/jaspe"
sha = "8619b362f75c34f01a1a9c99657402e97e2f1518"
version = "0.69.0"
# publication : étiquette `v0.69.0`
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "onyx"
url = "https://github.com/silex-forge/onyx"
sha = "a7dd424de2c1ac3245f231a42db2684dde78e072"
version = "0.17.0"
# publication : étiquette `v0.17.0`
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "quartz"
url = "https://github.com/silex-forge/quartz"
sha = "9d6a8b3c924f7ffa12bc45c95225269db81ed5f7"
version = "0.35.0"
# publication : branche `main`, sans étiquette
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "tourmaline"
url = "https://github.com/silex-forge/tourmaline"
sha = "ae1fe18e6442a32a4490c6f3939334b36f4d1bf7"
version = "0.8.0"
# publication : étiquette `v0.8.0`
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["outils/freres.sh"]

[[dependance]]
nom = "gres"
url = "https://github.com/silex-forge/gres"
sha = "a01418032cce52f65f500a68e2e8333540590ce4"
version = "0.4.1"
# publication : étiquette `v0.4.1`
licence = "MIT OR Apache-2.0"
nature = "frere"
chemins = ["systeme/xtask/Cargo.toml"]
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
donne ce résultat (rejoué sur une archive de l'assemblage à sa tête 2be7077, avec le manifeste ci-dessus).
