# Journal des versions de Grès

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
