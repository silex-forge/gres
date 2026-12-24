# Grès

**Les petites briques partagées de Silex : une crate par sujet, rien en
dessous, chaque octet lu tenu pour hostile.**

Grès est la boîte à briques du système d'exploitation
[Silex](https://github.com/silex-forge/silex), un micro-noyau à capacités
écrit en Rust. Quand deux projets de Silex écrivent chacun leur lecteur du
même format, la brique commune vient ici, une fois, avec l'union de leurs
vérifications et de leurs essais.

Le grès est fait de grains cimentés : de petites pièces, chacune simple,
qui tiennent ensemble.

**État : 0.7.0** — le lecteur de tables GPT et la somme qu'il utilise, la
lecture sûre de données hostiles sur laquelle il repose, le pseudo-terminal
(protocole et discipline de ligne, `gres-pty`), l'effacement non éliminable
de la mémoire sensible (`gres-wipe`), les outils
d'essai communs et le banc QEMU commun (ces deux derniers jamais livrés),
la porte de qualité et les mutants communs à tous les dépôts de Silex
(`outils/`), et le manifeste et l'outil uniques de leurs dépendances git
(`gres-dependances`, jamais livré).

## Principes

Décision de l'utilisateur, à tenir pour toute brique :

- **Le plus modulaire possible : une crate par sujet, jamais de crate
  fourre-tout.** Chaque projet ne prend que les briques dont il a besoin, et
  seules les parties utilisées entrent dans son binaire (le chargeur Galet a
  un plafond de 320 Kio). Le noyau, Basalte, reste autonome : aucune brique
  n'est pensée pour y entrer.
- **Grès est tout en bas** : aucune dépendance vers un autre projet de
  Silex, aucune dépendance tierce, aucun C. Une brique ne dépend que
  d'autres briques de Grès. Seule exception, une brique que `std` tire
  (`gres-pty`, `gres-secu` et `gres-wipe`, pour le terminal de Pyrite) a une
  fonctionnalité `rustc-dep-of-std` : son `core` vient alors de
  `rustc-std-workspace-core`, qui n'est pas du code (`pub use core::*`).
- **Chaque crate est `no_std`, sans allocation par défaut** ; ce qui coûte
  (allocation, journaux…) est derrière une fonctionnalité Cargo désactivée
  par défaut. **`unsafe` est interdit** (`#![forbid(unsafe_code)]`). Une
  seule brique en porte, `gres-wipe` (l'écriture volatile n'existe pas
  autrement) : `porte.toml` la nomme, elle déclare les fichiers qui y ont
  droit, et la porte refuse le mot partout ailleurs dans ses sources.
- **Toute donnée lue (disque, fil, micrologiciel) est hostile** : bornes
  vérifiées, aucune panique sur entrée, erreurs typées.
- **La CI vérifie chaque crate seule** : construction `no_std` pour
  `x86_64-unknown-none`, format, clippy `-D warnings`, essais, Miri, et
  chaque fonctionnalité isolément.

## Les briques

| Brique | Rôle | Fonctionnalités |
|---|---|---|
| `gres-crc32` | Somme CRC-32 de la norme IEEE 802.3 (celle de la GPT, de zlib), bit à bit : pas de table de 1 Kio dans le binaire ; d'un coup (`crc32`) ou par morceaux (`Crc32`). | aucune |
| `gres-gpt` | Table de partitions GPT lue comme une donnée hostile, sans allocation ; énumération, recherche par type et identifiant, traduction d'adresse bornée. Repose sur `gres-crc32` et `gres-secu`. | aucune |
| `gres-pty` | Pseudo-terminal de Silex sans le noyau : protocole d'un terminal et de ses processus (une trame par message de Basalte), lu comme une donnée hostile **dans les deux sens** ; discipline de ligne (mode canonique, écho, effacement UTF-8, d'un mot, de la ligne, fin de saisie, `^C` et `^\`, traductions, mode brut) ; clients, groupes attribués par le serveur, premier plan, meneur, quotas, taille, fermeture (modèle d'accès : `docs/gres-pty-acces.md`) ; saisie effacée après usage (`gres-wipe`) ; sans allocation, bornes écrites. Repose sur `gres-secu` et `gres-wipe`. | aucune |
| `gres-secu` | Lecture sûre de données hostiles : curseur borné sur une tranche, lectures petit- et gros-boutistes à une position, arithmétique de décalages et de tailles vérifiée, alignement, intervalles et chevauchements, UTF-16 et UTF-8 bornés, plafonds de compte et de profondeur. **Aucune cryptographie** : c'est Onyx, seule couche cryptographique de Silex. | aucune |
| `gres-wipe` | Effacement non éliminable de la mémoire sensible (phrases, clés, saisie, contenu déchiffré) : écritures volatiles puis barrière ; tranches d'octets et d'entiers, garde `Wiped` qui efface à la libération, allocateur enveloppe `WipeOnFree` qui efface chaque bloc rendu ; avec `alloc`, capacité entière d'un `Vec` ou d'une `String`. Seule brique qui porte de l'`unsafe` (deux fichiers déclarés). | `alloc` |
| `gres-banc` | Banc d'essai QEMU commun (brique de l'hôte, jamais embarquée) : OVMF, machine q35 sous KVM ou émulée, console série avec délai et motif attendu, moniteur (touches, souris, captures), image FAT de l'ESP, disque GPT d'essai pour NVMe. | aucune |
| `gres-essai` | Outils d'essai (brique de l'hôte, `dev-dependencies` seulement, **jamais** dans un binaire livré) : campagnes déterministes à graine affichée et rejouable, réduites sous Miri ; données hostiles ; faux disque en mémoire qui fait échouer l'essai à toute demande hors bornes, compte lectures, écritures et vidages, et tombe en panne au N-ième appel ; comparaison d'images octet par octet. | aucune |
| `gres-dependances` | Manifeste unique (`dependances.toml`) et outil unique des dépendances git de Silex (brique de l'hôte, binaire du même nom, jamais embarquée) : `verifier`, `etat`, `maj`, `ordre`. Voir « Dépendances » ci-dessous. | aucune |

### `gres-gpt`

Deux façons de lire, la même vérification :

- **par le disque** : l'appelant implémente `SectorRead` (taille de
  secteur, nombre de secteurs, lecture de secteurs entiers) et fournit un
  tampon ; `read(&mut disque, &mut tampon)` y lit le secteur 1, puis les
  entrées. Deux lectures au plus, jamais hors du disque. 16 Kio de tampon
  suffisent aux tables courantes, `TABLE_BYTES_MAX` (64 Kio) à toutes ;
- **par les octets** : `Header::parse(secteur_1, secteurs_du_disque)`, puis
  `header.table(octets_des_entrées)`.

Les deux rendent une `Table` vérifiée **en entier**, qui vit dans les
octets de l'appelant (rien n'est relu du disque, qui ne peut donc pas
changer entre la vérification et l'usage) :
`table.partitions()` les énumère dans l'ordre de la table,
`table.find(type, identifiant)` rend celle qui y est une fois exactement,
`partition.absolute(lba, n)` traduit une adresse relative à la partition
en adresse de disque, ou refuse.

Ce qui est vérifié avant de rendre quoi que ce soit :

| Vérification | Erreur |
|---|---|
| secteurs de 512 ou de 4 096 octets | `SectorSize` |
| tampon, ou octets d'entrées, assez longs | `Short` |
| signature `EFI PART` et révision 1.0 | `Signature` |
| taille d'en-tête entre 92 octets et le secteur, somme de l'en-tête | `Header` |
| en-tête au secteur 1 ; entrées entre le secteur 2 et le début de la zone utilisable ; zone utilisable à l'endroit et sur le disque ; taille du disque en octets sur 64 bits ; disque d'au moins deux secteurs | `Bounds` |
| 1 à 128 entrées, de 128, 256 ou 512 octets | `Layout` |
| somme des entrées | `Table` |
| chaque entrée non vide à l'endroit et dans la zone utilisable | `Entry` |
| aucune paire d'entrées qui se chevauche (vérifié après chaque entrée seule : une table mal formée est dite `Entry` avant tout chevauchement) | `Overlap` |
| la partition cherchée y est, une seule fois | `Absent`, `Ambiguous` |

`read` rend `ReadError::Device(e)` avec l'erreur du périphérique telle
quelle, ou `ReadError::Gpt(erreur)`.

Limites dites : seul l'en-tête principal est lu (un en-tête abîmé est une
erreur, pas une réparation par la copie de fin de disque) ; rien n'est
jamais écrit ; les attributs des entrées ne sont pas rendus.

Taille : un usage minimal (lire la table, chercher une partition, traduire
une adresse) ajoute **environ 2,9 Kio** de code à un binaire
`x86_64-unknown-none` (mesuré : 2 911 octets de `.text` contre 9 sans,
`opt-level = "s"`, LTO, somme CRC-32 et lecteur de secteurs d'essai
compris), aucune donnée constante ; le tampon (16 Kio pour une table
courante) est celui de l'appelant.

Preuves : les essais d'`ardoise-gpt` (tables faites par `sfdisk`, en 512 et
en 4 096) et de `quartz-gpt` (tables fabriquées champ par champ), adaptés
et joués pour les deux tailles de secteur ; les lectures surveillées par un
disque d'essai qui panique à toute lecture hors de lui ; cinq campagnes de
cas hostiles déterministes (`GRES_CASES=n` pour en jouer plus) ; Miri ; une
liste de mutants sans survivant (`mutants.toml`). Depuis 0.2.0, ses
lectures de champs, ses intervalles et ses noms passent par `gres-secu`,
ses essais par `gres-essai`.

### `gres-pty`

Le terminal d'un processus de Silex, sans signaux ni pty dans le noyau :
le Terminal de Jaspe (ou un faux terminal d'essai) sert un point de
terminaison ; chaque processus qui a reçu la poignée `tty` lui parle par ce
protocole, et la discipline de ligne est appliquée **côté serveur**, à un
seul endroit pour tous les processus qui partagent le terminal.

- **`wire`** : une trame par message (au plus 256 octets : en-tête de 8,
  données de 248 au plus). Demandes : `Attach(Own | New | Group(g))` (avec
  une poignée de notification), `Detach`, `Write`, `Read(n)`, `GetAttr`, `SetAttr(quand,
  réglages)`, `GetWinsize`, `SetWinsize`, `GetForeground`,
  `SetForeground(groupe)`, `GetGroup` (le groupe du client, qu'un processus
  inscrit par son parent apprend ainsi). Réponses : `Done`, `Written`,
  `Data`, `Eof`, `Wait`, `Attr`, `Winsize`, `Foreground`, `Group`,
  `Refused(pourquoi)`. Tout écart
  est refusé (code, version, octets réservés, taille du corps, argument,
  drapeau inconnu) ; une trame acceptée se réécrit à l'identique ;
  `Reply::answers` refuse une réponse qui ne correspond pas à sa demande.
- **`Discipline`** : ligne en édition de 4 096 octets (fin comprise),
  8 192 octets et 64 lignes prêtes à lire ; tampon plein, la touche est
  refusée et la cloche sonne (en mode brut, l'octet est perdu et compté).
  `ICRNL`, `INLCR`, `IGNCR` ; `OPOST`, `ONLCR` ; `ISIG`, `ICANON`, `ECHO`,
  `ECHOE`, `ECHOK`, `ECHONL`, `ECHOCTL`, `NOFLSH`, `IEXTEN` ; `VINTR`,
  `VQUIT`, `VERASE`, `VKILL`, `VEOF`, `VWERASE`, `VMIN` (0 ou 1), `VTIME`
  (0). Effacer retire un caractère UTF-8 entier ; une tabulation effacée
  ramène à sa colonne ; effacer un mot ou la ligne coûte un seul parcours,
  quelle que soit la longueur. Ce qui passe au mode brut sans y entrer est
  compté et sonne. Un octet tapé est mis à zéro dès qu'il est lu, effacé ou
  jeté, et `Debug` ne montre aucun tampon. Limite : un caractère large
  compte pour une colonne.
- **`Session`** : au plus 32 clients, modèle d'accès écrit dans
  [`docs/gres-pty-acces.md`](docs/gres-pty-acces.md). Un client est reconnu
  à l'étiquette de sa poignée (`CLIENT_TAG | génération | place`), jamais à
  ce qu'il déclare. La poignée de base n'inscrit qu'une fois, le meneur,
  dans un groupe neuf au premier plan ; tout autre client est inscrit par
  son parent, dans le groupe du parent, un groupe neuf, ou un groupe que le
  parent a créé, et le serveur attribue les numéros, sans jamais en
  redonner un. Le groupe du meneur n'a que lui : ses enfants reçoivent un
  groupe neuf ou un groupe de travail. Hors du premier plan, une lecture
  est refusée (`NotForeground` : une erreur, pas une suspension comme
  `SIGTTIN`) ; réglages et taille sont au premier plan et au meneur. Seul
  le meneur change le premier plan, vers un groupe qui existe. Aucune
  éviction : table pleine, `TooManyClients` ; chaque enfant direct du
  meneur ouvre un compte de 16 places au plus (`Quota`), que sa tête
  emporte en partant ; le meneur rend un travail récolté d'une demande
  (`EndJob`). Le départ du meneur ferme la session, sans nouveau meneur,
  et plus rien n'y agit. Une lecture sans rien de
  prêt répond `Wait` : le client attend le bit `READY` de sa notification
  (le serveur ne diffère jamais une réponse, Basalte n'en garde qu'une).
  `^C` et `^\` lèvent `INT` et `QUIT` au groupe de premier plan, un
  changement de taille `WINCH`, la fermeture `HUP` à tous (puis fin de
  saisie, écritures et inscriptions refusées).
- **Ce que l'hôte fait**, en effets et jamais en appel caché : répondre la
  trame de `Served`, et pour une inscription garder la notification reçue à
  sa place et joindre une poignée de l'étiquette dite (après avoir vidé
  `take_released` : notifier ses bits, fermer la notification de la
  place, révoquer l'étiquette — à vider après chaque appel) ; effacer le
  tampon de réponse après l'avoir envoyé ; si la poignée ne peut pas être
  remise, `abort_attach(slot, tag)` ; après la **réponse** à l'inscription du meneur
  (`Attached::leader`), révoquer l'étiquette de base (révoquée avant,
  l'appel du meneur, encore en cours sous cette étiquette, échoue) ; à la
  mort d'un client qu'il apprend (aujourd'hui le meneur seul),
  `client_died(slot, tag)`, avec la place et l'étiquette de son
  inscription (un avis tardif ne touche pas le nouvel occupant) ; notifier par `take_notifications` ; montrer à l'écran ce
  que `Screen` reçoit.

Preuves : essais de chaque règle de la discipline, de chaque refus du
protocole (trames tronquées, trop longues, codes inconnus, champs hors
bornes), des clients (identité, meneur, premier plan, signaux, taille,
fermeture), du modèle d'accès (un travail d'arrière-plan ne vole pas la
ligne du premier plan, n'évince personne, ne touche pas aux réglages ; le
départ du meneur ferme la session et n'y laisse aucun droit ; mille
travaux lancés et récoltés ne gardent aucune place ; un `make -j8` tué
rend ses compilateurs) ; trois campagnes (touches et lectures, octets au
hasard, clients hostiles) ; Miri ; mutants sans survivant ; une cible de
fuzzing (`cargo run --release -p gres-pty --example fuzz -- <secondes>`)
jouée par la porte.

### `gres-secu`

Ce que fait tout lecteur de format avant de croire un champ, écrit une
fois. Rien n'y panique, quelle que soit l'entrée ; chaque refus est une
`Error` typée (`Short`, `Overflow`, `OutOfRange`, `Misaligned`, `Mismatch`,
`Utf16`, `Utf8`, `Limit`).

- Décalages et tailles : `add`, `mul`, `sub`, `to_usize`, `aligned`,
  `align_up` (débordement = `Overflow`) ; `slice(octets, position,
  longueur)` sur 64 bits.
- Lectures à une position : `array_at`, `u16_le_at` … `u64_be_at`.
- Curseur : `Reader` (`u8`, `u16_le` … `u64_be`, `bytes`, `skip`, `sub`
  pour une sous-tranche, `tag` pour une signature attendue), qui n'avance
  pas sur un refus.
- Intervalles : `Span` (`new`, `inclusive` comme les tables de partitions,
  `contains`, `contains_span`, `overlaps`, `within`) et `first_overlap`
  sur une liste, sans allocation.
- Texte : `utf16_le`, `utf16_until_nul`, `utf16_to_utf8`, `utf8(octets,
  max)`, tous bornés par le tampon de l'appelant.
- Plafonds : `Budget` (entrées, octets, tours) et `Depth` (récursion).

Pas de cryptographie, pas de comparaison à temps constant : c'est le rôle
d'Onyx, seule couche cryptographique de Silex. Preuves : essais unitaires
de chaque refus, trois campagnes de propriétés (contre un modèle naïf sur
128 bits), Miri, mutants sans survivant, et une cible de fuzzing
(`cargo run --release -p gres-secu --example fuzz -- <secondes>`, `0
<graine>` rejoue un cas) jouée par la porte.

### `gres-wipe`

Mettre un secret à zéro quand on n'en a plus besoin, sans que le compilateur
retire l'écriture. Un `fill(0)` sur un tampon qui n'est plus lu est une
écriture morte, que l'optimiseur a le droit d'ôter, et qu'il ôte : l'essai
`elimination` le montre sur une clé de pile. Ici chaque zéro est une
**écriture volatile**, suivie d'une barrière (`compiler_fence`).

- `wipe(&mut [u8])` et `wipe_plain(&mut [T])` (entiers et tableaux
  d'entiers : pixels, mots) effacent sur place ; octet par octet jusqu'à un
  mot aligné, puis mot par mot, puis la fin.
- `Wipe` est le trait de ce qui sait s'effacer ; `Wiped<T>` est la garde
  qui efface à la libération (sortie anticipée et panique déroulée
  comprises), d'une valeur possédée ou d'un emprunt (`Wiped<&mut [u8]>`).
  Ni `Clone` ni `Copy`, et `Debug` ne montre rien.
- `WipeOnFree<A>` enveloppe un allocateur (`GlobalAlloc`) : chaque bloc est
  effacé avant d'être rendu, celui que laisse un agrandissement compris
  (`realloc` n'est jamais délégué).
- Avec `alloc` : `wipe_vec` et `wipe_string` effacent la **capacité**
  entière (ce qu'un retour arrière ou un `truncate` ont laissé derrière la
  longueur, bourrage des éléments compris), `wipe_spare` seulement ce qui
  dépasse la longueur, `reserve` grandit en effaçant l'ancien bloc.

**`unsafe`** : deux fichiers, déclarés (`[package.metadata.gres] unsafe`),
la brique étant nommée par `[porte] unsafe` de `porte.toml` et la porte
refusant le mot dans tous les autres : `src/raw.rs`, l'écriture volatile,
seul code qui écrit ; `src/heap.rs`, parce que `GlobalAlloc` est un trait
`unsafe`. Toute l'interface est sûre.

**Ce qui est prouvé, et comment.**

- *L'écriture n'est pas retirée* : `tests/elimination.rs` compile une sonde
  (`tests/sonde/sonde.rs`, qui inclut `raw.rs` tel quel : l'optimiseur voit
  tout, comme sous LTO) avec le `rustc` figé du dépôt, en `opt-level = 3`,
  et lit le code intermédiaire de LLVM après optimisation. Le `fill(0)` du
  témoin a disparu ; dans les trois découpages de la brique, chaque octet de
  la zone est écrit par une écriture volatile (64, 67 et 66 octets comptés),
  aucune écriture de zéro n'est ordinaire, la barrière suit. Si le témoin
  n'est plus retiré, l'essai échoue : il ne prouverait plus rien. Le témoin
  refuse toute écriture après la lecture de la clé, sous quelque forme que
  LLVM la garde (`store` scalaire, vectoriel, `memset`) : un essai de
  l'essai le tient.
- *La zone couverte est la bonne* : chaque position et chaque longueur
  (`tests/wipe.rs`), la capacité relue octet par octet tant que le bloc vit,
  et, pour un bloc libéré, un allocateur témoin qui note s'il le reçoit nul
  (`tests/liberation.rs`, `tests/heap.rs`).
- *Pas de comportement indéfini* : tous ces essais passent sous Miri, y
  compris l'effacement d'une capacité jamais initialisée (le témoin la relit
  ensuite en entier : un octet non écrit serait une erreur).
- Mutants sans survivant ; ceux qui rendent une écriture ordinaire ou
  retirent la barrière sont tués par l'essai `elimination`.

**Ce qui ne l'est pas.** Le code machine n'est pas lu par un essai (LLVM
s'engage à garder une écriture volatile ; l'assembleur de la sonde a été
relu à la main pour la 0.7.0, x86_64). Rien n'est mesuré pour un autre
compilateur ou une autre cible. Avec rustc 1.96.0, un `fill(0)` juste avant
une libération n'est pas retiré : sur le tas, l'essai montre la couverture,
pas l'élimination.

**Limites.** La brique n'efface que la zone qu'on lui montre : une copie
faite ailleurs (tableau déplacé sur la pile, registre, temporaire du
compilateur, tampon d'un appelé) lui échappe, donc un secret de taille fixe
se garde sur le tas (`Wiped<Box<[u8; N]>>`). Un `Vec` qui grandit par `push`
rend son ancien bloc tel quel (essai `a_plain_push_leaves_the_old_block_as_it_was`) :
passer par `reserve`, ou par `WipeOnFree`. La garde `Wiped` n'efface qu'à
sa libération : `mem::forget`, une fuite, ou une panique sous
`panic = "abort"` ne libèrent rien ; ce qu'on en sort par `mem::take` n'est
plus gardé (essai `what_is_taken_out_of_a_guard_is_no_longer_wiped`) ;
l'original d'une valeur `Copy` donnée à la garde reste chez l'appelant. Un
`Vec` d'éléments non `Copy` (`Vec<String>`) n'a pas d'effacement d'un coup :
chaque élément d'abord, à la main. `WipeOnFree` écrit chaque bloc rendu par
mots de 8 octets, sans vectorisation, et ôte l'agrandissement sur place :
coût à mesurer par qui l'adopte. Rien ne protège de ce qui sort de la
mémoire du processus (pages échangées, image mémoire, canaux auxiliaires).
Comme dépendance de `std` (`rustc-dep-of-std`), la brique se prend sans
`alloc`.

### `gres-essai`

Brique de l'hôte (`[package.metadata.gres] hote = true` : `std`, ni
`#![no_std]` exigé ni construction sans `std`), à ne prendre qu'en
`[dev-dependencies]`.

- `Rng` (xorshift64*), `campaign(nom, n, cas)` : graine de chaque cas
  affichée à l'échec, `GRES_GRAINE=g` rejoue ce seul cas, `GRES_CASES=n`
  en joue plus ; sous Miri, `ceil(n / 200)` cas, 8 au plus.
- `hostile` : valeurs absurdes (zéro, bords, puissances de deux,
  `u64::MAX`…), troncature, bit retourné, champ remplacé par une valeur
  absurde, fausse somme.
- `disk::MemDisk` : disque en mémoire qui **panique** à toute demande hors
  du disque ou qui n'est pas en blocs entiers, garde la liste des lectures
  et des écritures, compte vidages et appels, tombe en panne au N-ième
  appel (`fail_call`) ou sur un bloc (`fail_block`) avec une `Fault`
  typée.
- `assert_same_bytes` / `compare_bytes` : première différence, sa position
  et son voisinage, plutôt que deux tableaux de plusieurs mégaoctets.

`gres-gpt` s'en sert pour tous ses essais (son disque d'essai est un
`MemDisk` vu comme un `SectorRead`).

### `gres-banc`

Les parties vraiment communes des bancs de Basalte, de Galet et de
l'assemblage (`systeme/xtask`), sans rien de propre à l'un d'eux (ni
scénarios, ni construction, ni parallélisme) ; aucune brique de Grès
n'entre pour autant dans le noyau : seuls les outils de l'hôte s'en
servent.

- `Ovmf::locate("GALET")` : `GALET_OVMF_CODE` et `GALET_OVMF_VARS` (les
  deux ou aucune), sinon les chemins connus d'Arch, de Debian et Ubuntu,
  de Fedora ; erreur qui dit ce qui a été cherché.
- `Builder` : `Builder::new(ovmf, dossier).kvm(kvm_wanted("X_NO_KVM"))
  .memory_mib(1024).resolution(2560, 1600).esp(Esp::Dir(..) |
  Esp::Image(..)).nvme(image).debug_exit(true).start()?` ; copie des
  variables d'OVMF par machine, `-no-reboot`, réseau restreint, `args()`
  pour voir la ligne de commande sans rien lancer.
- `Machine` : `wait_for(motif, délai)` sur la console série (journal
  plafonné à 4 Mio, fin du journal dans l'erreur), `wait_exit(délai)`,
  `monitor`, `key`, `mouse_move` (par pas de 100 au plus), `mouse_left`,
  `screenshot(délai)` → `Picture` ; arrêtée quand elle est lâchée.
- `Picture::from_ppm` : capture lue comme une donnée hostile (P6, 255
  niveaux, 16 384 pixels de côté au plus, nombre d'octets exact).
- `fat::FatImage` : ESP FAT16 sans outil extérieur ni droits
  d'administrateur (noms 8.3, dossiers, copie d'un arbre de l'hôte),
  vérifiée par `fsck.fat -n` ; `fat::read_file` relit ce que l'invité a
  écrit en tenant l'image pour hostile (chaînes qui bouclent ou rompues,
  champs absurdes).
- `disk::GptDisk` : disque d'essai avec amorce protectrice, table
  principale et copie de fin de disque, relu par `gres-gpt` dans les
  essais.

Toutes les attentes ont un délai ; toutes les erreurs sont typées
(`Error::Timeout`, `Ended`, `Io`, `Ovmf`, `Picture`, `Fat`, `Disk`).

Preuves : essais sur l'hôte (chemins d'OVMF, ligne de commande, captures
saines et hostiles, images FAT relues et vérifiées par `fsck.fat`,
campagne d'images abîmées, disques GPT relus par `gres-gpt`) ; un
**scénario réel** : une ESP dont l'application UEFI (une cinquantaine
d'octets de code assemblés dans l'essai, sans shell UEFI, que tous les
OVMF n'ont pas) écrit une ligne sur la console série puis éteint la
machine, démarrée sous KVM puis en émulation pure ; une machine sans ESP
qui attend, capturée par le moniteur ; mutants de ses contrôles de
lecture. `GRES_BANC_QEMU=1` exige le scénario (la CI l'exige), sinon il
est sauté là où QEMU ou OVMF manquent ; `GRES_BANC_NO_KVM` le force en
émulation. Hors Miri (`miri = false` : il lance des processus).

## Dépendances

Avant 0.5.0, chaque dépôt de Silex épinglait ses amonts à sa manière : un
`epinglage.toml` lu par un script (l'assemblage), des fichiers `*.rev` lus par
d'autres, `rev = …` ou `tag = …` dans les `Cargo.toml`, du code copié ou porté
dont l'origine ne tenait qu'à une phrase de `NOTICE`. Grès apporte **un
manifeste par dépôt** et **un outil**, `gres-dependances` (la brique du même
nom : outil de l'hôte, `std`, jamais embarqué ; aucune dépendance autre que
Grès, l'analyse du manifeste et la lecture des `Cargo.toml` sont écrites ici).

### Le manifeste `dependances.toml`

À la racine du dépôt. Un sous-ensemble étroit de TOML : une table
`[[dependance]]` par dépendance, des chaînes entre guillemets, une liste de
chaînes sur une seule ligne.

```toml
format = 1                       # version du format de ce fichier
licence_depot = "MIT OR Apache-2.0"

[[dependance]]
nom = "gres"                     # nom du dépôt, pour un frère
url = "https://github.com/silex-forge/gres"   # https, sans « .git » final
sha = "a01418032cce52f65f500a68e2e8333540590ce4"  # 40 chiffres hexa minuscules
version = "0.4.1"                # lisible, à titre d'information
licence = "MIT OR Apache-2.0"    # expression SPDX
nature = "frere"                 # frere | copie | porte | programme-separe | outil
chemins = ["Cargo.toml"]         # où l'épinglage figure (ou ce qui est copié)
correctifs = "toolchain/patches" # facultatif : dossier de correctifs
```

- **`sha`** : toujours le SHA complet du commit, jamais une branche, un tag
  seul ni un SHA court (un tag se déplace, une branche avance).
- **`nature`** : `frere` (dépôt de Silex), `copie` (code copié d'un amont),
  `porte` (code porté ou corrigé d'un amont), `programme-separe` (programme
  qu'on lance mais qu'on ne lie ni ne copie : la seule nature permise pour
  une licence GPL, LGPL ou AGPL dans un dépôt MIT ou Apache), `outil`.
- **`chemins`** : chemins relatifs au dépôt (jamais `..`, jamais absolus, jamais
  un lien symbolique). Un `*.rev` doit contenir exactement le SHA ; un
  `Cargo.toml` doit épingler chaque dépendance git de cette URL à `rev = "<sha>"` ;
  tout autre chemin doit exister.
- **Analyse stricte** : champ inconnu, doublon (nom ou URL), SHA court, licence
  absente ou mal formée, URL avec identifiants, port, requête ou `..`, nom qui
  commencerait par `-` : refus, avec la ligne en cause. Taille, longueur de
  ligne, nombres de dépendances (256) et de chemins (64) sont bornés.

### L'outil

```sh
cargo run -p gres-dependances -- <commande>     # ou le binaire gres-dependances
```

| Commande | Rôle |
|---|---|
| `verifier [--depot D]` | Le manifeste dit-il ce que le dépôt contient ? Compare avec chaque `Cargo.toml` (rev égale au SHA ; étiquette seule, branche ou absence de rev refusées), avec le `Cargo.lock` le plus proche (la source doit être au SHA), avec les `*.rev` ; refuse aussi un `Cargo.toml` qui a une dépendance git non déclarée, un `*.rev` non déclaré, un chemin absent ou lien symbolique, un dossier de correctifs absent, un `Cargo.lock` qui résout un même amont à deux révisions, ou à une même révision par deux sélecteurs (`tag` et `rev`, `branch` et `rev` : pour cargo, deux sources) — dans les deux cas deux copies de ses crates, par exemple deux `gres-gpt` ; le message dit quoi changer (`rev` partout) et comment trouver chez qui (`cargo tree -i`), et une licence GPL/LGPL/AGPL imposée (un `OR` avec une alternative permissive passe, comme `GPL-2.0 OR BSD-3-Clause`) dans un dépôt permissif, sauf nature `programme-separe`. Tous les écarts sont rapportés d'un coup ; code 1 s'il y en a. |
| `etat [--depot D] [--json] [--clone NOM=CHEMIN]… [--amont NOM=URL]…` | Pour chaque dépendance : tête de l'amont, retard (en commits avec un clone local, sinon « inconnu »), dernière version taguée et si elle est plus récente que celle déclarée. Sans option, interroge l'URL du manifeste par `git ls-remote` (réseau) ; `--clone` donne un clone local, `--amont` une autre URL ou un chemin. Sortie texte ou JSON. Ne s'arrête jamais sur une dépendance illisible : la raison va dans `note`. |
| `maj [--depot D] [--clone …] [--amont …] [--version V] [--simuler] NOM [SHA]` | Avance l'épinglage de `NOM` partout où il figure : manifeste (SHA et version), `Cargo.toml` (`rev`), `*.rev`. Sans `SHA`, la tête de l'amont. Le SHA doit être prouvé (présent dans le clone, ou référence annoncée par l'amont) ; la version vient de l'étiquette qui désigne le SHA, sinon `--version` est exigé. Refuse un dépôt qui n'est pas cohérent. **Ne lance aucune construction, ne touche pas à `Cargo.lock`, ne fusionne ni ne commit jamais** : il écrit les fichiers (ou, avec `--simuler`, rien) puis affiche les commandes à lancer ensuite (`cargo update --manifest-path … -p … --precise …` pour chaque crate, la porte du dépôt, `verifier`). |
| `ordre DOSSIER [--apres NOM]` | Lit les `dependances.toml` des dépôts frères sous `DOSSIER` et donne l'ordre de mise à jour en cascade : les dépôts dont d'autres dépendent d'abord, par niveaux (alphabétique dans un niveau). `--apres NOM` ne garde que ceux qui dépendent, de près ou de loin, de `NOM`. Un cycle est refusé et nommé (`a -> b -> a`). |

Codes de sortie : 0 réussi, 1 refus, 2 usage.

### Sûreté

La sortie de `git` est une donnée hostile (un amont, un clone local peuvent mentir) :

- sortie bornée à 1 Mio (lue par un fil qui s'arrête au plafond : la sortie est
  alors refusée), délai de 60 s (l'appel est tué), environnement vidé (ni configuration utilisateur, ni invite, ni
  `ext::`, protocoles limités à `https` et `file`) ;
- lignes lues comme du texte, jamais exécutées ; chaque SHA et chaque nom de
  référence est validé, les lignes invalides sont ignorées, au plus 20 000 références ;
- aucune valeur n'atteint `git` sans validation : jamais un début en `-`
  (`maj -x`, `--clone -x=…` sont refusés), jamais un caractère de contrôle,
  toujours `--` avant un dépôt ; un clone doit être la racine d'un dépôt ;
- aucune panique sur entrée (essais, campagne déterministe, fuzzing, Miri sur
  l'analyse) ; aucune écriture hors des fichiers que le manifeste désigne, chacune
  par fichier temporaire voisin renommé ; aucun jeton, aucun secret n'est lu ni écrit.

Hors périmètre de 0.5.0 : les crates du registre (crates.io), tenues par
`Cargo.lock`.

### Adopter le manifeste

Un guide par dépôt, avec le contenu exact proposé et ce qu'il faut changer dans
le dépôt, est dans [`docs/dependances/`](docs/dependances/README.md) (Pyrite,
Quartz, Ardoise, Tourmaline, Jaspe, Galet, assemblage).

## Ajouter une brique

1. Un sujet, une crate : `crates/gres-<sujet>/`, paquet `gres-<sujet>`,
   ajouté aux `members` du `Cargo.toml` racine, `version.workspace = true`
   et `[lints] workspace = true`.
2. `src/lib.rs` commence par `#![no_std]` et `#![forbid(unsafe_code)]`
   (`check.sh` le vérifie ; seule `gres-wipe` déclare des fichiers qui ont
   droit à `unsafe`, voir sa section). Pas d'`alloc` par défaut : une fonctionnalité
   Cargo désactivée par défaut, si la brique en a vraiment besoin. Une
   brique de l'hôte (outil d'essai ou de banc, jamais livrée) le dit par
   `[package.metadata.gres] hote = true` : `std` permis, `forbid` gardé.
   Lire les données hostiles avec `gres-secu`, essayer avec `gres-essai`.
3. Dépendances : d'autres briques de Grès seulement, par
   `[workspace.dependencies]` (`check.sh` refuse tout le reste, et tout
   `build.rs`), plus, pour une brique que `std` tire, le `core` facultatif
   de `rustc-dep-of-std` (`rustc-std-workspace-core` renommé `core`).
4. Essais d'abord (TDD) : cas nominaux, chaque refus, une campagne de cas
   hostiles déterministe ; ils passent sous Miri (campagnes réduites sous
   `cfg(miri)`).
5. Ses mutants dans `mutants.toml` : chaque contrôle retiré ou faussé
   doit faire échouer un essai.
6. La brique dans la matrice `check` de `.github/workflows/ci.yml` (Miri,
   en tranches, la prend seul), une ligne au tableau ci-dessus, une
   section « Migration » pour les projets qui la prendront, une entrée au
   `CHANGELOG.md`.

## Porte de qualité

```sh
./check.sh                          # toutes les briques, Miri compris
./check.sh --sans-miri gres-gpt     # une brique, sans Miri
./check.sh --miri-seul --tranche 2/3  # Miri seul, une tranche sur trois
./check.sh --mutants gres-gpt       # en plus, ses mutants
python3 -I outils/mutants.py gres-secu  # les mutants seuls
```

`check.sh` essaie d'abord les outils (`outils/essai_outils.py`), puis
lance `outils/porte.py`, réglé par `porte.toml`. Pour chaque brique, seule :
format ; dépendances permises seulement (préfixes de `porte.toml`, par
chemin ; ni tierce, ni `build.rs`, donc aucun C ; seul le `core` facultatif
d'une brique que `std` tire passe) ; `#![forbid(unsafe_code)]`
(ou, pour une brique que `porte.toml` nomme et qui déclare ses fichiers
`unsafe`, `#![deny(unsafe_code)]`, le mot refusé partout ailleurs dans ses
sources, `include!` et attribut `path` refusés)
et, hors brique de l'hôte, `#![no_std]` ; sans fonctionnalité puis avec
chacune isolément, clippy `-D warnings` et construction pour la cible sans
`std` ; essais (sans fonctionnalité, puis avec toutes, pour une brique qui
en a) ; documentation ; fuzzing. Puis Miri : **un processus par
essai**, chacun mesuré et tué au plafond (`miri_plafond`, 300 s), et la
porte exige une **marge de moitié** (un essai vert à plus de 150 s
échoue : la machine de la CI est plus lente) ; les plus lents sont
affichés ; `--tranche i/n` répartit les essais entre des travaux. Une
étape n'est verte que si elle a produit tous ses résultats (chaque essai
listé a un verdict, et un verdict vert exige un essai qui a tourné).

La porte joue aussi la cible de fuzzing d'une brique qui en a une
(`examples/fuzz.rs`, `FUZZ_SECONDS` secondes, 20 par défaut, espace
d'adressage plafonné). QEMU, OVMF et `fsck.fat` (dosfstools) servent aux
essais de `gres-banc`.

Chaîne stable 1.96.0 (`rust-toolchain.toml`) ; Miri sur la chaîne nocturne
figée `nightly-2026-12-06`. La CI joue la porte brique par brique, Miri en
trois tranches et les mutants. `sfdisk` (util-linux) est nécessaire aux
essais de `gres-gpt`.

### Les outils communs (`outils/`)

Écrits pour servir à tout dépôt Rust de Silex, sans dépendance hors de
Python 3.11 (`tomllib`) et de cargo :

- `outils/porte.py` : la porte ci-dessus. Réglages dans `porte.toml` à la
  racine du dépôt : `cible_sans_std`, `chaine_miri`, `miri_plafond`,
  `miri_taches`, `fuzz_secondes`, `fuzz_memoire`, `dependances` ; par
  brique, `[package.metadata.gres]` : `hote = true` (brique de l'hôte),
  `miri = false` (hors Miri, raison écrite à côté), `unsafe = ["raw.rs"]`
  (seuls fichiers des sources où `unsafe` est permis ; la brique doit en
  plus être nommée par `[porte] unsafe` de `porte.toml`, une brique ne
  s'accordant pas ce droit seule). Cette lecture ôte commentaires et
  chaînes avant de chercher le mot, et refuse `include!` et l'attribut
  `path` dans les sources d'une telle brique. **Elle tient contre
  l'erreur** et contre une levée de l'interdit glissée dans un fichier
  ordinaire ; **elle ne tient pas contre l'intention** (un `unsafe` produit
  par la macro d'une autre crate, un fichier déclaré qui grossit, le code
  des essais, qu'elle ne lit pas) : la relecture du diff reste la vraie
  barrière.
- `outils/mutants.py` : les mutants écrits à la main de `mutants.toml`
  (`brique`, `fichier`, `avant`, `apres`), joués sur une copie des sources
  (l'arbre de travail n'est jamais touché), essais joués comme à la porte
  (`--all-features`), crates du registre prises une
  fois en ligne (`cargo fetch --locked`) puis mutants hors ligne, message
  du compilateur montré pour un mutant qui ne compile pas, sous plafond d'espace
  d'adressage et délai (`[mutants]` de `porte.toml`) ; échec si un mutant
  survit, ne compile pas, ou si son texte n'apparaît pas exactement une
  fois.
- `outils/essai_outils.py` : leurs essais (configuration, dépendances,
  en-têtes, tranches, verdicts, marge, mutants), sans cargo.

Un dépôt les adopte en copiant `outils/` à une version de Grès dite dans
son CHANGELOG, en écrivant son `porte.toml` et son `mutants.toml`, et en
réduisant son `check.sh` aux deux lignes de celui de Grès (plus ce qui lui
est propre).

## Migration

Grès ne modifie aucun autre dépôt : chaque projet adopte une brique quand
son écrivain le décide.

### Ardoise → `gres-gpt` (remplace `ardoise-gpt`)

- Dépendance : `gres-gpt` (et `gres-crc32` en dépendance d'essai si les
  essais refont des sommes) à la place d'`ardoise-gpt` ; la crate
  `ardoise-gpt` disparaît.
- Lecture : implémenter `SectorRead` sur le périphérique de blocs (secteurs
  de 512 octets, `sector_count = block_count × 8`, `read_sectors` par
  `read_bytes(dev, lba × 512, buf)`) et passer un tampon (16 Kio, ou
  `TABLE_BYTES_MAX` pour toute table) : `read(&mut disque, &mut tampon)?
  .partitions()` remplace `ardoise_gpt::read(dev)?` ; plus de `Vec` (les
  partitions s'énumèrent, `collect` si besoin).
- Champs : `type_guid` → `kind` (un `Guid`, `.0` pour les octets),
  `guid` → `unique`, `first_byte` → `first × 512`, `bytes` → `sectors ×
  512` (les deux tiennent sur 64 bits, c'est vérifié), `name` reste
  `[u16; 36]` et `name()` le rend coupé au premier zéro.
  `LINUX_FILESYSTEM` devient un `Guid`.
- Erreurs : `Io` → `ReadError::Device` ; `NoTable` → `Signature` ;
  `BadHeader` → `Header`, `Bounds` (propre adresse) ou `SectorSize` ;
  `BadEntries` → `Layout`, `Bounds` ou `Table` ; `BadPartition` → `Entry`
  ou `Overlap`.
- Plus strict qu'avant, à dire aux utilisateurs : révision 1.0 exigée ;
  tailles d'entrée 136, 144… (non conformes) refusées ; au moins une
  entrée ; une partition doit être dans la zone utilisable de l'en-tête
  (plus seulement sur le disque) — une partition qui commence au secteur 2
  ou qui finit au dernier secteur du disque est refusée, comme des entrées
  posées ailleurs qu'entre le secteur 2 et la zone utilisable ; deux
  partitions qui se chevauchent font refuser toute la table.
- Plus large : disques à secteurs de 4 096 octets.
- Essais : ceux de `crates/ardoise-gpt/tests/gpt.rs` sont repris dans
  `gres-gpt` (`tests/sfdisk.rs`) et peuvent être retirés ; Ardoise garde
  un essai de bout en bout de son adaptateur `SectorRead`.
- Lignes retirées, estimées : environ 450 (la crate `ardoise-gpt`, 174
  lignes de code et 283 d'essais) ; environ 30 ajoutées (l'adaptateur
  `SectorRead` et son essai).

### Quartz → `gres-gpt` (remplace `quartz-gpt`, branche `travail/partition`)

- Dépendance : `gres-gpt` à la place de `quartz-gpt` ; la crate disparaît
  avant d'être publiée. `quartz-essai` n'est plus nécessaire à ces essais.
- Lecture par les octets, comme aujourd'hui :
  `Header::parse(secteur_1, secteurs)?.find(&entrées, type, id)?` devient
  `Header::parse(secteur_1, secteurs)?.table(&entrées)?.find(type, id)?` ;
  ou, mieux, `read` avec un `SectorRead` sur le pilote de blocs, qui fait
  les deux lectures et les borne.
- `ENTRIES` → `MAX_ENTRIES` ; `TABLE_BYTES` (16 Kio, entrées de 128
  octets) → `header.table_bytes()` pour la table lue, `TABLE_BYTES_MAX`
  (64 Kio) pour un tampon qui convient à toute table ; `ENTRY_BYTES` n'est
  plus public (les entrées de 256 et 512 octets sont lues).
- `Partition { first, blocks }` → `Partition { first, sectors, … }` (plus
  `index`, `kind`, `unique`, `name`) ; `absolute(lba, n)` inchangé.
  `Guid` et `Guid::from_fields` inchangés.
- Erreurs : mêmes noms, plus `SectorSize` (un secteur qui n'est ni de 512
  ni de 4 096 octets, au lieu de `Short` pour un bloc de moins de 92
  octets).
- Plus large qu'avant : entrées de 256 et 512 octets ; énumération de
  toutes les partitions ; noms. Plus strict : la taille du disque en
  octets doit tenir sur 64 bits.
- Essais : ceux de `crates/quartz-gpt/tests/gpt.rs` (y compris les trois
  campagnes) sont repris dans `gres-gpt` (`tests/table.rs`,
  `tests/hostile.rs`) et peuvent être retirés ; les 37 mutants de
  `quartz-gpt` ont chacun leur analogue dans la liste de Grès
  (`mutants.toml`) et sortent de celle de Quartz.
- Lignes retirées, estimées : environ 730 (la crate `quartz-gpt` : 260
  lignes de code, 454 d'essais, son manifeste) et les 37 lignes de
  mutants ; quelques lignes changées à l'appel.

### Ardoise → `gres-secu` et `gres-essai`

- `gres-secu` : les lectures de champs à une position et les contrôles de
  bornes écrits à la main dans `ardoise-format` et `ardoise-ext4` (lecture
  d'un `u16`/`u32`/`u64` petit-boutiste à un décalage, addition et
  multiplication vérifiées des positions de blocs, chevauchement
  d'extents) peuvent passer par `array_at`, `u32_le_at`, `add`, `mul`,
  `Span::overlaps`/`within` ; le décodage des noms par `utf8` et
  `utf16_to_utf8`. À faire au fil des fichiers, sans changer de verdict :
  les essais existants le prouvent. Estimation : 100 à 200 lignes
  retirées, selon ce que l'écrivain choisit de reprendre.
- `gres-essai` remplacerait : le `Rng` de `ardoise-fuzz/src/rng.rs` (52
  lignes) et les copies de `Rng` dans `ardoise-proto/tests/wire.rs` et
  `ardoise-ext4/tests/ext4.rs` (une trentaine de lignes chacune) par
  `gres_essai::Rng` et `campaign` (graine affichée et rejouable) ; les
  mutations simples de `ardoise-fuzz/src/mutate.rs` (bit retourné,
  troncature, champ absurde) par `gres_essai::hostile`, les mutations
  propres à ext4 restant à Ardoise ; `MemDevice` d'`ardoise-core`, dans
  ses essais seulement, par `MemDisk` (qui refuse en plus toute demande
  hors bornes et tombe en panne à la demande) — `MemDevice` reste s'il
  sert hors des essais. Estimation : 150 à 250 lignes retirées.

### Quartz → `gres-secu` et `gres-essai`

- `gres-secu` : les lectures de champs des pilotes (`quartz-wire`,
  descripteurs USB de `quartz-usb`, rapports de `quartz-hid`, files de
  `quartz-virtio`) peuvent passer par `Reader` (curseur qui n'avance pas
  sur un refus) et `u16_le_at`…, les longueurs annoncées par `slice` et
  `Budget`, les descripteurs imbriqués par `Depth`. Estimation : 100 à 300
  lignes retirées selon les pilotes repris.
- `gres-essai` remplacerait la partie générique de `quartz-essai`
  (509 lignes) : `XorShift` → `Rng`, `seeds`/`campaign`/`DEFAULT_CASES`
  → `campaign` (même réduction sous Miri, graine rejouable par
  `GRES_GRAINE`) ; la partie guidée (`Marks`, `Guided`, `guided`), propre
  à Quartz, reste dans `quartz-essai` ou devient une brique de Grès si un
  autre projet en a besoin. Les essais de `quartz-gpt` (campagnes
  comprises) sont déjà repris par `gres-gpt` sur `gres-essai`.
  Estimation : 150 lignes retirées de `quartz-essai`.

### Basalte, Galet et l'assemblage → `gres-banc`

Chacun garde ses scénarios, sa construction, son parallélisme et son
écran propre ; seules les parties communes passent au banc.

- Basalte (`xtask`) : `ovmf.rs` (251 lignes) → `gres_banc::Ovmf`
  (`Ovmf::locate("BASALTE")`) ; dans `qemu.rs` (314) et `runner.rs` (686),
  la ligne de commande, le lancement, l'attente sur la console série, le
  moniteur et l'arrêt → `Builder` et `Machine` ; dans `screen.rs` (501),
  la lecture PPM et la comparaison de pixels → `Picture`. Ce qui reste :
  l'image de démarrage et la lecture de ses écrans propres. Estimation :
  550 à 750 lignes retirées.
- Galet (`xtask`) : `ovmf.rs` (248) → `Ovmf` ; `fatimg.rs` (134) →
  `FatImage` ; `qemu.rs` (366) et `runner.rs` (686) → `Builder` et
  `Machine` ; la lecture PPM de `screen.rs` (494) → `Picture`.
  Estimation : 650 à 850 lignes retirées.
- Assemblage (`systeme/xtask`) : `qemu.rs` (560) → `Builder`, `Machine`
  (son `nvme`, son `debug_exit`) ; `picture.rs` (237) → `Picture` ; dans
  `disque.rs` (282), la table GPT écrite à la main → `GptDisk` (la
  partition ext4 faite par `mke2fs -d` reste). Estimation : 500 à 650
  lignes retirées.
- Différences à vérifier à l'adoption : le banc ne force pas de `-smp`
  (`arg("-smp")` pour le garder), écrit la console série dans
  `serie.log` du dossier de la machine, et attend toujours avec un délai
  (aucune attente sans fin).

### Jaspe, Ardoise, Onyx → `gres-wipe`

- **Ardoise** : `gres_wipe::wipe` et `WipeOnFree` sont le code de
  `ardoise-proto/src/wipe.rs` ; le fichier disparaît, `ardoise-proto`
  réexporte les deux noms et n'a plus d'`unsafe`. Sa fonctionnalité
  `rustc-dep-of-std` entraîne celle de `gres-wipe`.
- **Jaspe** : `jaspe-wipe` reste (il porte le témoin d'essai, propre à
  Jaspe) et devient une façade : `zero`, `zero_words`, `zero_spare` et
  `wipe_pod` passent à `wipe`, `wipe_plain`, `wipe_spare` et `wipe_vec` ;
  plus aucun `unsafe` dans le code livré.
- **Onyx** : il n'a pas de code d'effacement à lui, il emploie `zeroize`,
  que ses primitives tirent de toute façon. Rien à factoriser aujourd'hui ;
  s'il exporte un jour un effacement, que ce soit celui-ci.
- **`gres-pty`** l'a adoptée dans la 0.7.0 : sa saisie est effacée par
  écritures volatiles (elle l'était par `fill(0)` et `black_box`, faute
  d'`unsafe`).

### Tous les dépôts → `dependances.toml` (`gres-dependances`)

Chaque dépôt qui épingle un amont écrit son `dependances.toml` (contenu exact
proposé par dépôt dans [`docs/dependances/`](docs/dependances/README.md)), remplace
ses étiquettes seules par des `rev`, et ajoute `gres-dependances verifier` à
sa porte. Basalte, Onyx et Grès n'ont rien à déclarer.

### Tous les dépôts → `outils/` (porte et mutants communs)

Ce que chacun retire en adoptant `outils/porte.py` et `outils/mutants.py`
(lignes estimées ; chaque projet garde ce qui lui est propre) :

- Quartz : `check.sh` (215 lignes) réduit à l'appel de la porte et à ses
  étapes propres ; `scripts/mutants.py` (437) → `outils/mutants.py` et sa
  liste passe dans `mutants.toml`. Estimation : 450 à 550 lignes retirées.
- Onyx : `check.sh` (209), `scripts/porte.sh` (220) et
  `scripts/essai-porte.sh` (354) → `outils/porte.py` et
  `outils/essai_outils.py` (ses cibles de fuzzing multiples restent à
  appeler par son `check.sh`, la porte n'en joue qu'une par brique) ;
  `scripts/mutants.py` (338) → `outils/mutants.py` et `mutants.toml`.
  Estimation : 800 à 950 lignes retirées.
- Ardoise : `check.sh` (327) réduit à l'appel de la porte et à ses
  scénarios propres. Estimation : 200 à 250 lignes retirées.
- Jaspe : `check.sh` (320), de même. Estimation : 200 à 250 lignes
  retirées.
- Basalte et Galet : leur porte vit dans `xtask` (`check.rs`), avec la
  construction de leurs images et leurs scénarios ; rien d'obligé. Ils
  peuvent prendre `outils/mutants.py` pour leurs listes de mutants.
- À régler à l'adoption : `dependances` (préfixes du projet, plus
  `gres-`), `miri_plafond` mesuré sur leurs essais les plus lents (la
  porte affiche les huit plus lents), et Miri par essai au lieu de Miri
  par brique.

## Licence

Au choix, [MIT](LICENSE-MIT) ou [Apache-2.0](LICENSE-APACHE).
