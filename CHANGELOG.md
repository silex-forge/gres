# Journal des versions de Grès

## 0.7.0 — 2026-12-24 · « Effacer pour de bon, une seule fois »

- **Nouvelle brique `gres-wipe`** : l'effacement non éliminable de la
  mémoire sensible (phrases, clés, saisie, contenu déchiffré), jusqu'ici
  réécrit dans Jaspe (`jaspe-wipe`) et dans Ardoise (`ardoise-proto`), et
  impossible dans `gres-pty`. `no_std`, sans dépendance, interface
  entièrement sûre. Chaque zéro est une écriture volatile (octet par octet
  jusqu'à un mot aligné, puis mot par mot, puis la fin), suivie d'une
  barrière (`compiler_fence`).
- **Interface** : `wipe(&mut [u8])` ; `wipe_plain` pour les entiers et les
  tableaux d'entiers (trait scellé `Plain`) ; trait `Wipe` et garde
  `Wiped<T>`, qui efface à la libération une valeur possédée ou un emprunt
  (sortie anticipée et panique déroulée comprises), ni `Clone` ni `Copy`,
  `Debug` muet ; `WipeOnFree<A>`, allocateur enveloppe qui efface chaque
  bloc avant de le rendre (`realloc` jamais délégué : l'ancien bloc d'un
  agrandissement passe par `dealloc`). Avec la fonctionnalité `alloc` :
  `wipe_vec` et `wipe_string` (la **capacité** entière, bourrage des
  éléments compris, bloc gardé), `wipe_spare` (au-delà de la longueur),
  `reserve` (grandir en effaçant l'ancien bloc), `Wipe` pour `Vec`, `String`
  et `Box`. Fonctionnalité `rustc-dep-of-std` (sans `alloc`).
- **`unsafe`, pour la première fois dans Grès, et borné** : deux fichiers,
  `src/raw.rs` (l'écriture volatile, seul code qui écrit) et `src/heap.rs`
  (`GlobalAlloc` est un trait `unsafe`). La brique les déclare
  (`[package.metadata.gres] unsafe = ["raw.rs", "heap.rs"]`) et doit être
  nommée par `porte.toml` (`[porte] unsafe = ["gres-wipe"]` : une brique ne
  s'accorde pas ce droit seule) ; la porte (`outils/porte.py`) exige alors
  `#![deny(unsafe_code)]` en tête, refuse le mot `unsafe` dans tout autre
  fichier des sources, levée de l'interdit comprise, et refuse `include!`
  et l'attribut `path` (code amené d'ailleurs, qu'elle ne lirait pas). Elle
  lit le code sans ses commentaires ni ses chaînes : un `//` dans une
  chaîne ne cache plus la suite, un en-tête dans un commentaire de bloc ne
  compte plus (ce dernier défaut datait d'avant, pour `forbid` aussi). Sans
  le réglage, `#![forbid(unsafe_code)]` reste exigé. **Ce que cela tient :**
  l'erreur. **Ce que cela ne tient pas :** l'intention (macro d'une autre
  crate, fichier déclaré qui grossit, code des essais) ; la relecture du
  diff reste la vraie barrière.
- **`gres-pty` adopte la brique** : sa saisie était effacée par `fill(0)`
  suivi de `black_box` (promis « au mieux »), faute d'`unsafe` ; elle l'est
  par `gres_wipe::wipe`. La limite disparaît, `gres-pty` reste
  `#![forbid(unsafe_code)]`, et sa fonctionnalité `rustc-dep-of-std`
  entraîne celle de `gres-wipe` (Pyrite devra fournir la brique à
  `library/`).
- **Ce qui est prouvé.**
  - *L'écriture n'est pas retirée* (`tests/elimination.rs`) : une sonde qui
    inclut `raw.rs` tel quel est compilée par le `rustc` du dépôt (1.96.0,
    x86_64) en `opt-level = 3`, et l'essai lit le code intermédiaire de LLVM
    après optimisation. Le `fill(0)` du témoin a disparu ; pour la brique,
    chaque octet de la zone est une écriture volatile (64, 67 et 66 octets
    comptés selon le découpage), aucune écriture de zéro n'est ordinaire, la
    barrière suit. L'essai échoue si le témoin n'est plus retiré ; le témoin
    refuse toute écriture après la lecture de la clé, quelle qu'en soit la
    forme (`store` scalaire ou vectoriel, `zeroinitializer`, `memset`), et
    un essai de l'essai le tient (vu rouge avec le premier filtre).
  - *La zone couverte* : chaque position et chaque longueur, octets et
    mots ; la capacité d'un `Vec` et d'une `String` relue octet par octet
    par un pointeur brut tant que le bloc vit ; un bloc libéré, vu par un
    allocateur témoin au moment où il le reçoit (seul regard possible sans
    comportement indéfini).
  - *Miri* : 35 essais verts (tout sauf `elimination`, qui lance un
    compilateur), dont l'effacement d'une capacité jamais initialisée,
    relue ensuite en entier. La première passe a trouvé un défaut, dans un
    essai et non dans la brique (pointeur d'une `String` vide relu au-delà
    de ses droits) ; corrigé.
  - *Mutants* : 31 de plus, sans survivant ; ceux qui rendent une
    écriture ordinaire (`write` pour `write_volatile`) ou retirent la
    barrière ne changent rien qu'un essai puisse relire, et sont tués par
    `elimination`.
- **Ce qui ne l'est pas.** Le code machine n'est lu par aucun essai :
  l'assembleur de la sonde a été relu à la main (aucune écriture de zéro
  dans le témoin ; dans les trois sondes de la brique, 8 `movq $0`, puis 8
  et 3 `movb $0`, puis 7 et 10, sans aucun saut), une fois, pour cette
  version. Rien n'est mesuré pour un autre compilateur ni une
  autre cible (`x86_64-unknown-none` est construite, pas sondée). Mesuré
  aussi : rustc 1.96.0 ne retire **pas** un `fill(0)` juste avant une
  libération ; sur le tas, les essais montrent donc la couverture, pas
  l'élimination.
- **Limites, écrites dans la brique** : elle n'efface que la zone qu'on lui
  montre (une copie sur la pile, dans un registre ou chez un appelé lui
  échappe : garder un secret de taille fixe sur le tas) ; un `Vec` qui
  grandit par `push` rend son ancien bloc tel quel (tenu par un essai) ;
  la garde `Wiped` n'efface qu'à sa libération (`mem::forget`, fuite,
  `panic = "abort"` : rien), ce qu'on en sort par `mem::take` n'est plus
  gardé (tenu par un essai), l'original d'une valeur `Copy` reste chez
  l'appelant ; pas de `Wipe` pour un `Vec` d'éléments non `Copy` ;
  `WipeOnFree` écrit par mots de 8 octets, sans vectorisation, et ôte
  l'agrandissement sur place (coût non mesuré ici) ; rien ne protège de ce
  qui sort de la mémoire du processus.
- **Aucun autre dépôt n'est modifié.** Jaspe et Ardoise peuvent retirer
  leur `unsafe` d'effacement (section « Migration » du README) ; Onyx n'a
  rien à factoriser (il emploie `zeroize`, que ses primitives tirent de
  toute façon).
- **Porte et mutants** : une brique qui a des fonctionnalités est essayée
  sans aucune, puis avec toutes (le code hors `alloc` de `gres-wipe` est
  donc essayé seul) ; les mutants jouent les essais comme la porte
  (`--all-features`), sans quoi le code gardé par une fonctionnalité
  n'était pas essayé (13 mutants de `gres-wipe` survivaient à tort à la
  première passe).
- CI : `gres-wipe` dans la matrice des briques. Essais des outils : la
  déclaration des fichiers `unsafe`, la lecture du code sans commentaires
  ni chaînes, les passes d'essais (17 essais des outils). Les essais de
  `gres-wipe` tournent optimisés (`opt-level = 3`), ce qui ne change rien à
  l'essai `elimination` (sa sonde est compilée à part).
- **Relue avant publication** par une relecture indépendante (aucun défaut
  dans le code `unsafe`) : ses remarques sur le témoin, la porte et les
  limites non dites sont traitées dans cette version.

## 0.6.1 — 2026-12-24 · « Des mutants qui compilent partout »

- **La 0.6.0 n'a pas d'étiquette** : sa CI a échoué à l'étape des mutants
  (« 173 mutants joués, 173 en défaut », tous « NE COMPILE PAS »). Le code
  de la 0.6.0 n'est pas en cause : `gres-secu` et `gres-pty` dépendent
  désormais de `rustc-std-workspace-core` (crate du registre, pour la
  `std` de Pyrite), et `outils/mutants.py` construit chaque mutant avec
  `--offline` ; sur un exécuteur neuf, sans aucune crate du registre, aucune
  construction ne se résolvait. Chez nous le registre était déjà là.
- `outils/mutants.py` prend les crates du registre une fois, en ligne
  (`cargo fetch --locked`), avant le premier mutant, puis joue hors ligne ;
  un échec de `fetch` arrête tout et le dit.
- Un mutant qui ne compile pas montre le message du compilateur (le premier
  sur 40 lignes, les suivants sur 5) : la sortie n'est plus avalée.
- La CI vérifie aussi `gres-pty` dans la matrice des briques (elle n'y
  était pas).
- Essais des outils : commande en ligne et hors ligne, message du
  compilateur montré et coupé (14 essais des outils).

## 0.6.0 — 2026-12-24 · « Un terminal sans le noyau »

- **Nouvelle brique `gres-pty`** : le pseudo-terminal de Silex, servi par le
  Terminal de Jaspe (ou un faux terminal d'essai) à tous les processus qui
  tiennent la poignée `tty`, sans signaux ni pty dans Basalte. `no_std`, sans
  allocation, sans `unsafe`, sur `gres-secu` seule.
- **Protocole** (`wire`) : une trame par message de Basalte (256 octets au
  plus, données de 248), douze demandes et dix réponses (dix refus) ; lu comme une donnée
  hostile dans les deux sens (le serveur décode des clients quelconques, le
  client un serveur qu'il ne connaît pas) ; toute trame acceptée se réécrit à
  l'identique ; `Reply::answers` refuse une réponse qui ne correspond pas à sa
  demande (plus d'octets que demandés, autre genre).
- **Discipline de ligne**, côté serveur : mode canonique (ligne de 4 096
  octets, 8 192 octets et 64 lignes prêtes au plus, cloche au-delà),
  effacement d'un caractère UTF-8 entier, d'un mot (`IEXTEN`), de la ligne,
  tabulation effacée jusqu'à sa colonne, fin de saisie, écho et `^X`,
  `ECHONL`, `ICRNL`/`INLCR`/`IGNCR`, `OPOST`/`ONLCR`, `^C` et `^\` (`ISIG`,
  `NOFLSH`), mode brut (`VMIN` 0 ou 1, `VTIME` 0 : pas d'horloge dans le
  serveur), passage d'un mode à l'autre sans perdre la saisie.
- **Clients** (`Session`), selon un modèle d'accès écrit avant le code
  (`docs/gres-pty-acces.md`) : 32 au plus, reconnus par l'étiquette de la
  poignée que le terminal leur donne, jamais par ce qu'ils déclarent. La
  poignée de base n'inscrit qu'une fois, le meneur ; tout autre client est
  inscrit par son parent (`Join::Own`, `Join::New`, ou un groupe que le parent
  a créé), et le serveur attribue les groupes, sans jamais redonner un
  numéro ; le groupe du meneur n'a que lui. Hors du premier plan, lecture
  refusée (`NotForeground` : une erreur, pas une suspension), réglages et
  taille réservés au premier plan et au meneur. Seul le meneur change le
  premier plan, vers un groupe qui existe (`NoGroup` sinon). Aucune éviction :
  table pleine, `TooManyClients` ; 16 places au plus par travail (`Quota`).
  Un numéro de groupe n'est pris qu'à une inscription réussie ; les
  2³² − 2 numéros épuisés (plus d'un an à cent commandes par seconde), refus
  dédié `GroupsExhausted`.
  Aucune place perdue pour de bon : la tête d'un compte l'emporte en partant
  (`HUP | READY` aux restes), le meneur rend un travail récolté d'une demande
  (`EndJob`), et `client_died(slot, tag)` attend la notification de Basalte (P1) ; place et
  étiquette, un avis tardif ne touche pas le nouvel occupant. Le
  départ du meneur ferme la session (`hang_up`), sans nouveau meneur ; une
  session fermée ne sert plus que les lectures, les `Get…` et `Detach`.
  `abort_attach(slot, tag)` défait une inscription dont la poignée n'a pas pu être
  remise. Bits `HUP`, `INT`, `QUIT`, `TERM` (réservé à brush), `WINCH`,
  `READY` ; le serveur ne diffère jamais une réponse (`Wait`, puis `READY`).
  Les appels système restent à l'hôte, en effets (`Served`,
  `take_notifications`, `take_released`).
- **Saisie effacée** : un octet tapé est mis à zéro là où il était dès qu'il
  est lu, effacé, jeté ou passé de la ligne à la file, ainsi qu'à la fin de
  vie ; `Session` et `Discipline` ne sont plus `Clone`, et leur `Debug` ne
  montre aucun tampon. Effacer un mot ou la ligne coûte un seul parcours
  (une ligne de tabulations était quadratique). Au passage en mode brut, ce
  qui n'entre pas dans la file est compté dans `dropped` et la cloche sonne.
- **Preuves** : 69 essais (règles de la discipline, refus du protocole —
  trames tronquées, trop longues, codes inconnus, champs hors bornes —,
  clients, modèle d'accès : vol de ligne, avalanche d'inscriptions, réglages
  d'arrière-plan, départ du meneur, inscription défaite, places orphelines
  rendues, mille travaux sans fuite, session fermée sans droits, groupe du
  meneur fermé, contournements par le petit-enfant ou la base), trois campagnes à graine (touches et lectures, octets au hasard,
  clients hostiles), Miri, 26 mutants, cible de fuzzing jouée par la porte.
- Limite dite : un caractère large compte pour une colonne à l'effacement.
- **`gres-pty` et `gres-secu` dans `std`** : fonctionnalité `rustc-dep-of-std`
  (le `core` de l'espace de travail de `library/`, comme `ardoise-proto`) ; la
  porte commune (`outils/porte.py`) permet ce seul `core` facultatif renommé,
  en dépendance normale, en version `^1.0.0` du registre de crates.io, figé
  dans `Cargo.lock` en 1.0.1 avec sa somme de contrôle ; elle le refuse
  autrement (essais dans `outils/essai_outils.py`).

## 0.5.2 — 2026-12-23 · « Deux sources, une seule révision »

- **`verifier` signale une même révision prise par deux sélecteurs** : le
  `Cargo.lock` de l'assemblage (Silex 0.44.0) avait `gres-gpt` en
  `?tag=v0.4.1#a014180…` et en `?rev=a014180…#a014180…` : même SHA, donc le
  diagnostic de 0.5.1 (révisions différentes) se taisait, mais cargo y voit deux
  sources, donc deux copies liées des crates. Le cas `branch` + `rev` est
  couvert de même. Le message nomme les sources avec leurs paquets, dit quoi
  changer (n'épingler que par `rev = "<sha>"`, partout) et chez qui (le
  `Cargo.toml` de ce dépôt, signalé par ailleurs, ou celui du frère qui tire ces
  paquets, trouvé par `cargo tree -i <paquet>`).
- `cargo::lock_sources` rend maintenant, par source, le sélecteur (`query`) et les
  paquets qui la tirent (`packages`) ; deux sources ne se confondent plus que si
  URL, SHA et sélecteur sont les mêmes.
- Essais écrits d'abord (rouges : tag + rev, branch + rev ; un même sélecteur
  répété par deux paquets ne dit rien), 17 mutants pour la crate.
- Guide de l'assemblage mis à jour.

## 0.5.1 — 2026-12-23 · « Relu par ceux qui l'ont adopté »

- **Guide de l'assemblage corrigé** d'après ce que l'assemblage (0.44.0) a
  réellement écrit : il a, en plus de ses sept frères pris par chemin, deux
  dépendances git dans `systeme/xtask/Cargo.toml` (`gres-crc32` et `gres-gpt`,
  épinglées par étiquette, refusées par `verifier`), que le relevé de 0.5.0
  avait oubliées ; le guide porte maintenant l'entrée `gres`, le changement
  `tag` → `rev` et le manifeste réel (8 entrées, lignes `# publication : …`
  de commentaire comprises). Il note aussi ce que l'adoption a appris : une
  seule table par URL (la révision de l'outil lui-même reste dans le script
  de l'assemblage), et ce que l'outil ne couvre pas (copies de `freres/`,
  copies imbriquées, état de publication).
- **Les six autres guides relus** contre les dépôts à leur tête publiée
  (Galet v0.11.0, Ardoise v0.21.1, Tourmaline v0.8.0, Jaspe v0.69.0, Quartz et
  Pyrite à `origin/main`), `verifier` rejoué sur une archive de chaque tête :
  Galet, Tourmaline et Jaspe verts tels quels ; Ardoise (3 écarts), Quartz (1)
  et Pyrite (2) rouges avant le remplacement des étiquettes, verts après. Aucun
  contenu à changer ; seuls les relevés (têtes, versions) sont mis à jour.
- **Nouveau diagnostic de `verifier`** : un `Cargo.lock` qui résout un même
  amont à deux révisions ou plus (le cas des deux copies de `gres-gpt`, l'une
  venue d'une dépendance transitive épinglée ailleurs) est signalé, avec les
  révisions en cause, avant les écarts un à un. Essai écrit avant (rouge),
  mutant ajouté (15 pour la crate).

## 0.5.0 — 2026-12-23 · « Un seul manifeste, un seul outil »

- **Nouvelle brique `gres-dependances`** (brique de l'hôte, `std`, jamais
  embarquée, aucune dépendance hors Grès ; bibliothèque et binaire du même
  nom) : le manifeste unique et l'outil unique des dépendances git de tout
  Silex. Avant, les épinglages étaient éparpillés (`epinglage.toml` de
  l'assemblage, fichiers `*.rev`, `rev` et `tag` des `Cargo.toml`, origines
  de code copié ou porté dans les `NOTICE`) et faits à la main.
- **Format `dependances.toml`** (un par dépôt) : pour chaque dépendance, nom,
  URL https, SHA complet de 40 caractères (jamais une branche, une étiquette
  seule ni un SHA court), version lisible, licence SPDX, nature (`frere`,
  `copie`, `porte`, `programme-separe`, `outil`), chemins concernés et
  dossier de correctifs éventuel. Analyse stricte écrite ici (sous-ensemble
  étroit de TOML, aucune crate tierce) : champ inconnu, doublon, SHA court,
  licence absente ou mal formée, URL avec identifiants, port ou `..`, nom en
  `-`, chemin hors dépôt : refus avec la ligne ; taille, ligne, nombres de
  dépendances (256) et de chemins (64) bornés.
- **`gres-dependances verifier`** : confronte le manifeste à `Cargo.toml`
  (`rev` égale au SHA ; étiquette seule, branche ou absence de `rev`
  refusées), au `Cargo.lock` le plus proche, aux `*.rev`, à l'existence des
  chemins et des correctifs (jamais de lien symbolique suivi) ; refuse une
  dépendance git ou un `*.rev` non déclarés ; refuse une licence GPL, LGPL ou
  AGPL imposée (expression SPDX évaluée : `GPL-2.0 OR BSD-3-Clause` passe)
  dans un dépôt permissif sauf nature `programme-separe`. Tous les écarts
  d'un coup.
- **`etat`** : tête de l'amont, retard en commits (clone local) ou
  tête et dernière version taguée (`git ls-remote`, un dépôt local pour les
  essais), version plus récente que celle déclarée ; sortie texte ou JSON ;
  une dépendance illisible devient une note, jamais un arrêt.
- **`maj NOM [SHA]`** : avance l'épinglage partout où il figure (manifeste,
  `Cargo.toml`, `*.rev`), le SHA devant être prouvé par le clone ou les
  références de l'amont, la version venant de l'étiquette ou de `--version` ;
  `--simuler` n'écrit rien. Ne lance aucune construction, ne touche pas à
  `Cargo.lock`, ne fusionne ni ne commit : affiche les commandes de verrou
  (`cargo update … --precise`) et de porte à lancer ensuite.
- **`ordre DOSSIER [--apres NOM]`** : l'ordre de mise à jour en cascade des
  dépôts frères, par niveaux ; un cycle est refusé et nommé.
- **Sortie de `git` tenue pour hostile** : environnement vidé, protocoles
  `https` et `file` seulement, sortie bornée à 1 Mio, délai de 60 s, lignes
  invalides ignorées, références bornées, aucune valeur passée à `git` sans
  validation (jamais de début en `-`, toujours `--`), un clone doit être la
  racine d'un dépôt.
- **Essais** (écrits avant le code, rouge d'abord) : analyse pure (29 essais,
  Miri compris : manifeste, SPDX, `Cargo.toml`, `Cargo.lock`, sortie de
  `git`, graphe, JSON, campagne de manifestes mutés) ; dépôts et amonts
  jetables créés dans le dossier temporaire du banc (SHA inexistant, URL
  étrange, options injectées, manifeste tronqué à chaque octet, cycle,
  sortie de plus de 1 Mio, références hostiles, délai dépassé, liens
  symboliques), binaire de bout en bout ; fuzzing déterministe
  (`examples/fuzz.rs`) ; 14 mutants dans `mutants.toml`.
- Les manifestes proposés pour Pyrite, Quartz, Ardoise, Tourmaline, Jaspe,
  Galet et l'assemblage ont été essayés par l'outil sur une copie des
  `Cargo.toml`, `Cargo.lock` et `*.rev` de chaque dépôt.
- Documentation : section « Dépendances » du README, un guide de migration
  par dépôt dans `docs/dependances/` (relevé des épinglages, contenu exact de
  chaque `dependances.toml`, changements à faire). Le relevé trouve quatre
  dépôts qui épinglent Grès par étiquette seule, et deux origines sans
  révision notée (le pilote `rtw89` de Linux, `google/fonts`).
- CI : `gres-dependances` dans la matrice. Aucun autre dépôt n'est modifié.

## 0.4.1 — 2026-12-16 · « Une intégration continue qui se lit »

- `.github/workflows/ci.yml` : le nom de l'étape des mutants contenait
  « : » suivi d'une espace sans guillemets, ce que YAML lit comme une
  clé ; GitHub refusait tout le fichier et aucun travail ne partait. Le
  nom est mis entre guillemets ; aucun code ni essai ne change.

## 0.4.0 — 2026-12-16 · « Une porte pour tous »

- `outils/porte.py` : la porte de qualité commune aux dépôts Rust de
  Silex, réglée par un `porte.toml` par dépôt — par brique, seule :
  format, dépendances permises (préfixes, par chemin ; ni tierce, ni
  `build.rs`), `#![forbid(unsafe_code)]` et `#![no_std]` (hors brique de
  l'hôte), clippy `-D warnings` et construction sans `std` sans
  fonctionnalité puis avec chacune isolément, essais, documentation,
  fuzzing sous plafond d'espace d'adressage ; puis Miri un processus par
  essai, chacun mesuré et tué au plafond (`miri_plafond`), avec une marge
  de moitié exigée, les plus lents affichés, en tranches (`--tranche
  i/n`). Une étape n'est verte qu'avec tous ses résultats : chaque essai
  listé a un verdict, et un verdict vert exige un essai qui a tourné.
- `outils/mutants.py` : les mutants écrits à la main d'un `mutants.toml`,
  joués sur une copie des sources, sous plafond d'espace d'adressage et
  délai ; échec sur un survivant, un mutant qui ne compile pas ou un texte
  absent ou ambigu.
- `outils/essai_outils.py` : onze essais des deux outils (configuration,
  dépendances, en-têtes, tranches, verdicts, marge, liste de mutants),
  joués par `check.sh` avant la porte.
- Grès s'en sert lui-même : `check.sh` réduit à l'appel des outils,
  `porte.toml` et `mutants.toml` (les 118 mutants, repris de
  `scripts/mutants.py`, retiré) ; CI : porte par brique, Miri en trois
  tranches, mutants par `outils/mutants.py`.
- Options de `check.sh` en français : `--sans-miri`, `--miri-seul`,
  `--tranche i/n`, `--mutants`.
- README : la porte, les outils communs, et ce que Quartz, Onyx, Ardoise,
  Jaspe, Basalte et Galet retireraient en les adoptant (lignes estimées).

## 0.3.0 — 2026-12-16 · « Un banc pour tous »

- `gres-banc`, nouvelle brique de l'hôte (jamais embarquée) : le banc QEMU
  commun à Basalte, Galet et l'assemblage — OVMF trouvé par variables
  d'environnement ou chemins connus (Arch, Debian et Ubuntu, Fedora) ;
  `Builder` (q35, KVM ou émulation, mémoire, résolution, ESP en dossier ou
  en image, disque NVMe, sortie de débogage, redémarrage) et `Machine`
  (attente d'un motif sur la console série avec délai, attente de la fin,
  moniteur, touches, souris, captures) ; `Picture` (PPM lu comme une
  donnée hostile) ; `FatImage` (ESP FAT16 sans outil extérieur, validée
  par `fsck.fat`) et `read_file` (relecture hostile : chaînes qui
  bouclent ou rompues refusées) ; `GptDisk` (disque d'essai à amorce
  protectrice, table principale et copie, relu par `gres-gpt`). Délais
  partout, erreurs typées.
- Scénario réel : une ESP dont l'application UEFI, assemblée dans l'essai,
  écrit une ligne sur la console série puis éteint la machine — démarrée
  sous KVM et en émulation pure ; une machine sans ESP capturée par le
  moniteur. Exigé en CI (`GRES_BANC_QEMU=1`, QEMU, OVMF et dosfstools
  installés).
- Défaut trouvé par `fsck.fat` et corrigé avant livraison : l'étiquette
  du secteur d'amorçage sans entrée d'étiquette dans la racine ; l'image
  porte désormais « NO NAME ».
- Porte : `miri = false` (raison écrite dans le Cargo.toml de la brique)
  retire une brique de Miri — `gres-banc`, qui lance des processus ;
  mutants : 118, dont 11 pour `gres-banc`.
- README : la brique, et la migration de Basalte, Galet et l'assemblage
  vers elle (fichiers remplacés, lignes estimées).

## 0.2.0 — 2026-12-16 · « Lire sans croire, essayer sans tricher »

- `gres-secu`, nouvelle brique `no_std`, sans allocation, sans `unsafe` :
  lecture sûre de données hostiles — arithmétique de décalages et de
  tailles vérifiée (`add`, `mul`, `sub`, `to_usize`), alignement
  (`aligned`, `align_up`), tranche à une position de 64 bits (`slice`),
  lectures petit- et gros-boutistes à une position (`array_at`,
  `u16_le_at` … `u64_be_at`), curseur borné `Reader` qui n'avance pas sur
  un refus (`sub`, `skip`, `tag`…), intervalles `Span` (`inclusive`,
  `overlaps`, `within`…) et `first_overlap`, UTF-16 et UTF-8 bornés,
  plafonds `Budget` et `Depth` ; erreurs typées, aucune panique sur
  entrée. Aucune cryptographie ni comparaison à temps constant : c'est
  Onyx.
- Preuves de `gres-secu` : essais de chaque refus, trois campagnes de
  propriétés contre un modèle sur 128 bits, Miri, 35 mutants tous tués,
  cible de fuzzing (`examples/fuzz.rs`) jouée par la porte.
- `gres-essai`, nouvelle brique de l'hôte (essais seulement, jamais
  livrée) : `Rng` et `campaign` à graine affichée et rejouable
  (`GRES_GRAINE`, `GRES_CASES`), réduites sous Miri ; données hostiles
  (`hostile`) ; faux disque `MemDisk` qui panique à toute demande hors
  bornes, compte lectures, écritures, vidages et appels, et tombe en panne
  au N-ième appel ou sur un bloc ; comparaison d'images octet par octet.
- `gres-gpt` repose sur `gres-secu` (champs, intervalles et chevauchements,
  noms) et ses essais sur `gres-essai` (disque d'essai, campagnes) ;
  verdicts inchangés, un essai de plus pour la panne au N-ième appel.
- Porte : `check.sh` reconnaît les briques de l'hôte
  (`[package.metadata.gres] hote = true` : ni `#![no_std]` exigé ni
  construction sans `std`) et joue le fuzzing ; CI sur les quatre
  briques ; mutants : 107 (gres-crc32, gres-gpt, gres-secu, gres-essai).
- README : briques, `gres-secu` et `gres-essai`, migration d'Ardoise et de
  Quartz vers elles (essais et outils qu'elles remplacent, lignes
  estimées).

## 0.1.0 — 2026-12-16 · « Le lecteur de partitions unique »

- Dépôt neuf : la boîte des petites briques partagées de Silex. Principes
  écrits en tête du README : une crate par sujet, rien en dessous (aucune
  dépendance tierce, aucune vers un autre projet de Silex, aucun C), chaque
  brique `no_std`, sans allocation par défaut, sans `unsafe`, toute donnée
  lue tenue pour hostile.
- `gres-crc32` : la somme CRC-32 de la norme IEEE 802.3 (celle de la GPT),
  bit à bit, d'un coup (`crc32`) ou par morceaux (`Crc32`).
- `gres-gpt` : le lecteur de tables GPT qui réunit `ardoise-gpt` (Ardoise
  0.13.0) et `quartz-gpt` (Quartz, branche `travail/partition`), sans
  allocation :
  - lecture par un lecteur de secteurs fourni par l'appelant (`SectorRead`,
    `read`) dans un tampon de l'appelant, ou par les octets
    (`Header::parse`, `Header::table`) ; deux lectures au plus, aucune hors
    du disque, rien de relu après vérification ;
  - secteurs de 512 et de 4 096 octets ; entrées de 128, 256 ou 512 octets,
    128 au plus ;
  - en-tête : signature, révision 1.0, taille, somme, propre adresse,
    entrées entre le secteur 2 et la zone utilisable, zone utilisable sur
    le disque, disque dont la taille en octets tient sur 64 bits ;
  - entrées : somme, chaque entrée non vide dans la zone utilisable et à
    l'endroit, puis aucune paire qui se chevauche, quel que soit l'ordre
    des entrées sur le disque (une table mal formée est dite `Entry` avant
    tout chevauchement) ;
  - énumération des partitions dans l'ordre de la table (entrées vides
    sautées, rang gardé), noms UTF-16 ; recherche par type et identifiant
    unique, trouvée une fois exactement ; traduction d'adresse relative
    bornée à la partition, débordement compris ;
  - erreurs typées (`Error`, et `ReadError` qui garde l'erreur du
    périphérique telle quelle).
- Essais : ceux d'`ardoise-gpt` (tables faites par `sfdisk`, en 512 et en
  4 096) et de `quartz-gpt` (tables fabriquées champ par champ), adaptés et
  joués pour les deux tailles de secteur, plus les lectures surveillées
  (disque qui panique à toute lecture hors de lui, pannes, tampons trop
  petits, disque qui ment sur lui-même) et cinq campagnes de cas hostiles
  déterministes ; Miri (jeu à petites tables, `tests/miri.rs` : les sommes
  bit à bit de tables de 16 Kio prennent des minutes sous l'interprète) ;
  liste de mutants (`scripts/mutants.py`, dont les analogues de ceux de
  `quartz-gpt`) sans survivant.
- Taille : un usage minimal ajoute environ 2,9 Kio de code à un binaire
  `x86_64-unknown-none` optimisé pour la taille.
- `check.sh` vérifie chaque brique seule (format, dépendances, en-têtes
  `no_std` et `forbid(unsafe_code)`, clippy et construction pour
  `x86_64-unknown-none` sans fonctionnalité puis avec chacune, essais,
  documentation, Miri, mutants) ; la CI le joue brique par brique.
- README : principes, briques, ajouter une brique, migration d'Ardoise et
  de Quartz vers `gres-gpt`.
