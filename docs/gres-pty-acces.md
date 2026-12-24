# gres-pty : modèle d'accès

Note de conception (2026-12-24). Elle suit la relecture de Grès 0.6.0
(8e710af) : constats G1 et M1 à M3. Elle fixe qui peut quoi sur un
terminal avant que le code change.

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
  Les numéros vont de 1 à `u32::MAX − 1`, sans réemploi tant qu'un client
  porte le numéro.
- Chaque groupe a un **créateur**, l'étiquette de celui qui l'a demandé.
  Le groupe du meneur a le meneur pour créateur.

## Entrer dans la session

- **Poignée de base** (étiquette hors `CLIENT_TAG`, donnée par le
  terminal au shell) : elle accepte **une seule** inscription, celle du
  meneur, dans un groupe neuf qui devient le premier plan. Après cela elle
  est inerte : `NotAttached` à tout. Le terminal peut aussi révoquer son
  étiquette (`Attached::leader`), après sa réponse au meneur : l'appel
  du meneur passe encore par elle.
- **Inscription d'un enfant** (`Attach(Join)`, venue d'un client inscrit,
  avec la notification de l'enfant) :
  - `Join::Own` : dans le groupe du demandeur ;
  - `Join::New` : dans un groupe neuf, dont le demandeur est le créateur ;
  - `Join::Group(g)` : seulement si `g` est un groupe que le demandeur a
    créé et qui a encore un membre ; sinon `NoGroup`.
  Un petit-enfant entre de la même façon, par une demande de son parent.
- **Personne ne déplace un client** d'un groupe à l'autre : aucune demande
  ne le fait. Seul le meneur change le premier plan (`SetForeground`), et
  seulement vers son groupe ou vers un groupe qui a un membre (`NoGroup`
  sinon).

## Accès hors du premier plan

- `Read` hors du groupe de premier plan : refus `NotForeground`
  (l'équivalent de `SIGTTIN`). La lecture ne met rien en attente.
- `SetAttr` (donc `Flush`) et `SetWinsize` : seulement pour le meneur et
  le groupe de premier plan ; sinon `NotForeground` (l'équivalent de
  `SIGTTOU`).
- `Write`, `GetAttr`, `GetWinsize`, `GetForeground` et `GetGroup` restent
  permis à tous (`TOSTOP` coupé, comme par défaut sous POSIX).

## Table et quotas

- **Aucune éviction.** Table pleine : `TooManyClients`.
- **Comptes.** Chaque enfant direct du meneur ouvre un compte ; tout ce
  qu'il inscrit ensuite, à toute profondeur, est imputé à ce compte. Un
  compte tient au plus `ACCOUNT_MAX` (16) places, lui compris ; au-delà :
  `Quota`. Un travail hostile ne prend donc jamais plus de la moitié de la
  table. Le meneur n'a pas de quota : il est fiable.
- Une place ne se libère que par une demande : `Detach` du client, ou du
  parent qui garde une copie de sa poignée et le retire quand il l'a
  attendu. Il y a aussi `Session::abort_attach`, quand le terminal n'a pas
  pu remettre la poignée. Aucune place n'est donc retirée à un client
  vivant contre son gré, et il n'y a rien à lui notifier. Si un jour une
  révocation est ajoutée, elle lèvera `HUP | READY` sur la place avant de
  la libérer.

## Meneur et clients morts

- **Le meneur part** (`Detach`) : `hang_up()` pour toute la session. Tous
  reçoivent `HUP | READY`, toute lecture rend la fin, et aucune
  inscription n'est plus acceptée. Il n'y a jamais de nouveau meneur.
- **Le meneur meurt sans `Detach`** : le terminal, qui l'a lancé et
  l'attend, appelle `hang_up()` (écrit dans POUR JASPE).
- **Un client meurt sans `Detach`** : sa place reste jusqu'à ce que son
  parent l'attende. La std de Pyrite fait alors `Detach` par la copie
  qu'elle garde. Si le parent meurt aussi sans attendre, la place reste
  jusqu'à la fermeture du terminal, ce qui est borné par le compte du
  travail (16 places) et par la table (32). La limite tient jusqu'à ce
  que Basalte avertisse le terminal de la fin d'un processus (P1).

## Protocole

| Demande | Argument | Réponse |
|---|---|---|
| `Attach` | 0 : `Own` ; `u32::MAX` : `New` ; sinon `Group(g)` | `Group(g)` et la poignée du client |

Refus nouveaux : `NotForeground` (7), `NoGroup` (8), `Quota` (9). Le
protocole reste en version 1, puisque la 0.6.0 n'a jamais été publiée.
