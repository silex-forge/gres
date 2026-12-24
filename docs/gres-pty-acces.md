# gres-pty : modèle d'accès

Note de conception (2026-12-24). Elle suit la relecture de Grès 0.6.0
(8e710af) : constats G1 et M1 à M3, puis la relecture du modèle
(fe38d1b) : N1 et m1 à m6. Elle fixe qui peut quoi sur un terminal.

## Menace

Tout client autre que le meneur est **non fiable**. C'est le cas d'un
travail lancé avec `&`, d'un programme du premier plan ou d'un
petit-enfant. Il tient sa poignée `tty` et sait fabriquer des trames et des
notifications. Il ne doit pas pouvoir :

- lire ce qui est tapé pour un autre groupe (G1) ;
- couper un autre client du terminal (M1) ;
- changer les réglages, la taille ou la saisie du premier plan (M2) ;
- prendre la main sur la session (M3).

Le meneur (le shell) et le terminal sont fiables.

## Identité

- Un client est reconnu par **l'étiquette de la poignée** par laquelle il
  parle (`CLIENT_TAG | génération | place`). Le serveur la pose ; Basalte
  ne la laisse changer par personne d'autre. Rien de ce que le client
  déclare ne sert d'identité.
- **Le serveur attribue les groupes.** Le client ne choisit jamais un
  numéro : il le reçoit en réponse à son inscription (`Reply::Group`).
  Les numéros vont de 1 à `u32::MAX − 1` et montent sans jamais
  reboucler : un numéro n'est jamais donné deux fois (un shell qui
  garderait le numéro d'un travail mort ne trouve personne derrière).
  Un numéro n'est pris qu'à une inscription réussie (un refus, table
  pleine ou compte plein, n'en consomme aucun). Épuisés, après
  2³² − 2 = 4 294 967 294 groupes : refus dédié `GroupsExhausted` ; il
  faut ouvrir un autre terminal. Chaque travail et chaque commande de
  premier plan d'un shell prend un numéro : à cent commandes par seconde
  sans arrêt, il en faut plus d'un an.
- Chaque groupe a un **créateur**, l'étiquette de celui qui l'a demandé.
  Le groupe du meneur a le meneur pour créateur, et **n'a que lui** : un
  enfant du meneur reçoit toujours un groupe neuf (`Own` y vaut `New`) ou
  un groupe de travail créé par le meneur ; `Join::Group` vers le groupe du
  meneur est refusé (`NoGroup`). Un reste de travail ne lit donc jamais
  l'invite du shell quand celui-ci reprend le premier plan.

## Entrer dans la session

- **Poignée de base** (étiquette hors `CLIENT_TAG`, donnée par le
  terminal au shell) : elle accepte **une seule** inscription, celle du
  meneur, dans un groupe neuf qui devient le premier plan. Après cela elle
  est inerte : `NotAttached` à tout. Le terminal peut aussi révoquer son
  étiquette (`Attached::leader`), après sa réponse au meneur : l'appel
  du meneur passe encore par elle.
- **Inscription d'un enfant** (`Attach(Join)`, venue d'un client inscrit,
  avec la notification de l'enfant) :
  - `Join::Own` : dans le groupe du demandeur (pour le meneur : un groupe
    neuf, voir plus haut) ;
  - `Join::New` : dans un groupe neuf, dont le demandeur est le créateur ;
  - `Join::Group(g)` : seulement si `g` est un groupe que le demandeur a
    créé et qui a encore un membre ; sinon `NoGroup`.
  Un petit-enfant entre de la même façon, par une demande de son parent ;
  il n'entre jamais dans un groupe créé par son grand-parent, seulement
  par `Own` dans celui de son parent.
- **Limite acceptée, comme sous POSIX** : un programme du premier plan peut
  inscrire un complice dans son propre groupe (`Own`), qui lira la frappe
  tant que ce groupe est au premier plan. Un parent garde aussi les
  poignées de ses enfants et peut parler en leur nom. Le premier plan est
  un programme que l'utilisateur a choisi de lancer.
- **Personne ne déplace un client** d'un groupe à l'autre : aucune demande
  ne le fait. Seul le meneur change le premier plan (`SetForeground`), et
  seulement vers son groupe ou vers un groupe qui a un membre (`NoGroup`
  sinon).

## Accès hors du premier plan

- `Read` hors du groupe de premier plan : refus `NotForeground`. Ce n'est
  pas `SIGTTIN` : rien n'est suspendu, le client reçoit une erreur
  (`PermissionDenied` dans la std de Pyrite) et continue ; la lecture ne
  met rien en attente.
- `SetAttr` (donc `Flush`) et `SetWinsize` : seulement pour le meneur et
  le groupe de premier plan ; sinon `NotForeground`, là aussi un refus et
  non une suspension (`SIGTTOU`).
- `Write`, `GetAttr`, `GetWinsize`, `GetForeground` et `GetGroup` restent
  permis à tous (`TOSTOP` coupé, comme par défaut sous POSIX).

## Table et quotas

- **Aucune éviction.** Table pleine : `TooManyClients`.
- **Comptes.** Chaque enfant direct du meneur ouvre un compte ; tout ce
  qu'il inscrit ensuite, à toute profondeur, est imputé à ce compte. Un
  compte tient au plus `ACCOUNT_MAX` (16) places, lui compris ; au-delà :
  `Quota`. Un travail hostile ne prend donc jamais plus de la moitié de la
  table. Le meneur n'a pas de quota : il est fiable.
- **Places rendues.**
  - `Detach` du client, ou du parent qui garde une copie de sa poignée et
    le retire quand il l'a attendu ;
  - `Session::abort_attach(slot, tag)`, quand le terminal n'a pas pu
    remettre la poignée ;
  - **la tête d'un compte emporte son compte** : quand la place qui ouvre
    un compte (enfant direct du meneur) part, par `Detach` ou autrement,
    toutes les places du compte partent avec elle, et celles qui vivaient
    encore reçoivent `HUP | READY` (pour le shell, le travail est fini) ;
  - **fin du travail** (`EndJob(g)`, meneur seul, jamais son propre
    groupe) : le shell, quand il récolte un travail (tué compris), rend
    d'une demande ses membres et tous les comptes qu'ils ouvrent ou paient,
    avec `HUP | READY` ;
  - `Session::client_died(slot, tag)` (place **et** étiquette de
    `Attached` : un avis tardif, la place rendue puis redonnée, est sans
    effet sur le nouvel occupant) : le terminal qui apprend la mort d'un
    client rend sa place (et son compte, et ferme la session pour le
    meneur). Aujourd'hui il n'apprend que celle du meneur, son enfant ;
    les autres attendent de Basalte la notification de poignée orpheline
    (P1).
  Les places rendues sortent par `Session::take_released` (place,
  étiquette, bits à notifier avant de fermer la notification), à vider
  après **chaque** `serve`, `key`, `abort_attach` et `client_died`.

## Meneur et clients morts

- **Le meneur part** (`Detach`) : `hang_up()` pour toute la session. Tous
  reçoivent `HUP | READY`, toute lecture rend la fin, et aucune
  inscription n'est plus acceptée. Il n'y a jamais de nouveau meneur.
- **Session fermée** (`hang_up`, par le départ du meneur ou par le
  terminal) : il n'y a plus de meneur, et plus rien n'agit. Seuls `Read`
  (fin de saisie), `GetAttr`, `GetWinsize`, `GetForeground`, `GetGroup` et
  `Detach` sont servis ; `Write`, `SetAttr`, `SetWinsize`,
  `SetForeground`, `EndJob` et `Attach` reçoivent `HungUp`.
- **Le meneur meurt sans `Detach`** : le terminal, qui l'a lancé et
  l'attend, appelle `hang_up()` (écrit dans POUR JASPE).
- **Un client meurt sans `Detach`** : sa place reste jusqu'à ce que son
  parent l'attende (la std de Pyrite fait alors `Detach` par la copie
  qu'elle garde), ou jusqu'au départ de la tête de son compte, ou jusqu'à
  la fin de son travail (`EndJob`, que le shell demande en le récoltant).
  Les fuites ne s'additionnent donc pas d'un travail au suivant : un
  travail récolté ne garde aucune place. Ce qui reste perdu, jusqu'à P1 :
  les places d'un travail **encore vivant** dont des membres sont morts
  sans être attendus, au plus son compte (16).

## Protocole

| Demande | Argument | Réponse |
|---|---|---|
| `Attach` | 0 : `Own` ; `u32::MAX` : `New` ; sinon `Group(g)` | `Group(g)` et la poignée du client |
| `EndJob` (0x0C) | le groupe `g` (non nul) | `Done` |

Refus nouveaux : `NotForeground` (7), `NoGroup` (8), `Quota` (9),
`GroupsExhausted` (10). Le
protocole reste en version 1, puisque la 0.6.0 n'a jamais été publiée.
