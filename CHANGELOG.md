# Journal des versions de Grès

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
