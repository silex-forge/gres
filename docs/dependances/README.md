# Dépendances git de Silex : guides de migration

Grès 0.5.0 apporte un manifeste unique, `dependances.toml`, et un outil unique,
`gres-dependances` (voir la section « Dépendances » du `README.md` de Grès).
Chaque dépôt qui épingle quelque chose écrit son manifeste ; Grès n'écrit
rien chez les autres. Une page par dépôt, avec le contenu exact proposé, vérifié
par l'outil sur une copie des `Cargo.toml`, `Cargo.lock` et `*.rev` du dépôt :

| Dépôt | Page | Ce qui change dans le dépôt |
|---|---|---|
| Pyrite | [migration-pyrite.md](migration-pyrite.md) | deux étiquettes → SHA ; 5 entrées |
| Quartz | [migration-quartz.md](migration-quartz.md) | une étiquette → SHA ; 2 entrées + la révision de Linux à établir |
| Ardoise | [migration-ardoise.md](migration-ardoise.md) | trois étiquettes → SHA ; 4 entrées |
| Tourmaline | [migration-tourmaline.md](migration-tourmaline.md) | rien ; 1 entrée |
| Jaspe | [migration-jaspe.md](migration-jaspe.md) | rien ; 2 copies + la révision de `google/fonts` à établir |
| Galet | [migration-galet.md](migration-galet.md) | rien ; 2 entrées |
| Assemblage | [migration-assemblage.md](migration-assemblage.md) | `systeme/epinglage.toml` remplacé ; 7 frères + `gres` (deux crates de `xtask`, tag → SHA) ; 8 entrées |

Basalte, Onyx et Grès n'ont aucune dépendance git ni fichier `*.rev` : pas de
manifeste (un manifeste sans dépendance est refusé, il cacherait un oubli).

## Le relevé, en bref (2026-12-23, relu le même jour contre les têtes publiées)

- Quatre dépôts (Pyrite, Quartz, Ardoise et l'assemblage, par `xtask`) épinglent Grès **par étiquette seule** (`tag = "v0.4.1"`) : forme refusée par
  `verifier`, remplacée par `rev = "<sha>"` (le verrou garde déjà le SHA).
- Six fichiers `*.rev` (SHA complets) ne sont lus que par des scripts, jamais recoupés avec
  un `Cargo.toml` : le manifeste les déclare dans `chemins` et `verifier` les compare.
- Aucune licence ni version lisible n'était notée à côté des SHA.
- Deux origines n'ont pas de révision notée : le pilote `rtw89` de Linux (Quartz) et
  `google/fonts` (Jaspe) ; ces entrées sont à établir par leurs dépôts.
- Les crates du registre (crates.io) restent tenues par `Cargo.lock` : hors périmètre.

## Ordre de mise à jour en cascade

Une fois les manifestes écrits, dans un dossier qui contient les dépôts frères :

```sh
gres-dependances ordre ~/Dev                  # dépendances d'abord, par niveaux
gres-dependances ordre ~/Dev --apres basalte  # ceux qu'un changement de Basalte oblige à suivre
```
