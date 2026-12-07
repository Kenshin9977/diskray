<img src="assets/diskray-256.png" width="96" alt="">

# diskray

Analyseur d'espace disque pour Windows avec treemap, en Rust + egui, pensé pour
consommer peu de RAM. Interface inspirée de rustyfiles. Aucun droit admin requis.

## Utilisation

```
cargo build --release
target\release\diskray.exe            # choisir un lecteur à gauche
target\release\diskray.exe C:         # analyser directement un lecteur ou un dossier
target\release\diskray.exe ::all      # tous les lecteurs locaux (ni amovibles, ni réseau)
```

- **Tous les lecteurs** (barre latérale, sous les lecteurs) : les lecteurs locaux sont analysés en
  même temps, un fil par disque, et réunis sous une seule racine. Les lecteurs déjà analysés
  (gardés en mémoire ou enregistrés) sont repris tels quels puis vérifiés par le journal NTFS :
  seuls les autres sont analysés (C: et K: déjà connus : 17 s au lieu de 42 s). Rescanner
  analyse de nouveau tous les lecteurs.
- **Glisser-déposer** un dossier ou un lecteur sur la fenêtre pour l'analyser (un fichier : son
  dossier). Un diskray lancé en admin ne reçoit pas ce qu'on dépose depuis un Explorateur normal
  (règle de Windows).
- **Clic droit dans l'Explorateur** (installeur, case cochée par défaut) : « Analyser avec diskray »
  sur un dossier, le fond d'un dossier ouvert ou un lecteur. Sous Windows 11, l'entrée est dans
  « Afficher d'autres options ».
- **Barre des tâches** : avancement du scan sur l'icône (part de l'espace occupé déjà lue pour un
  lecteur entier, barre qui défile pour un dossier).

- Treemap à relief discret (coussins à la van Wijk atténués), calculée une fois dans une
  texture : huit teintes de même intensité (une par dossier du premier niveau), un pixel de
  vide entre fichiers, petits fichiers hachurés, nom et taille lisibles (texte noir ou blanc
  selon le fond). Un dossier qui pèse 90 % ou plus de son parent rejoint l'en-tête de celui-ci
  (`Program Files (x86) › Steam › steamapps`). Au survol, la branche reste nette et le reste
  s'efface.
- **Vue** : carte, anneaux (un anneau par niveau, quatre niveaux) ou bandes (une rangée par
  niveau). **Couleur** : par dossier, ou **par âge** (dernière modification, du gris pour le
  récent à l'ambre vif au-delà de cinq ans) pour repérer ce qui dort depuis longtemps
- Clic : sélectionner · double-clic : entrer dans le dossier (zoom animé de 0,18 s, coupé si
  Windows a désactivé les animations ; instantané au clavier)
- Clic droit : zoomer, ouvrir dans l'Explorateur (ou le gestionnaire de fichiers choisi par défaut),
  afficher dans l'Explorateur, copier le chemin, aperçu, rafraîchir ce dossier, sélection, supprimer
- **Filtrer ou chercher** (Ctrl+F, barre au-dessus de la carte) : ce qui ne correspond pas s'efface
  sans que la carte bouge, et la liste des éléments trouvés mène à chacun (↑ ↓ Entrée, contour
  clignotant). Termes combinés : `steam` (nom qui contient), `"Temp"` (nom exact), `*.mp4|*.mkv`
  (motifs), `>1Go` / `<500Mo` (taille), `>2ans` / `<3mois` (âge). Un dossier correspond par son
  nom, un fichier par son nom ou celui d'un dossier parent ; les petits fichiers d'un dossier
  (« [fichiers] ») par leur extension majoritaire (`src/filter.rs`).
  Mots-clés : `:vides` (dossiers sans aucun fichier, sauf ceux qu'on n'a pas pu lire) et
  `:doublons` (fichiers de 256 Mo et plus de même nom et même taille ; le plus ancien est
  l'original, les autres sont comptés et listés comme copies en trop). Seuls les fichiers de
  256 Mo et plus existent un par un dans l'arbre : c'est là qu'est la place à gagner.
  **Tout sélectionner** met les résultats dans la sélection (200 au plus ; pour les doublons, les copies
  seulement).
- **Pistes de ménage** (barre latérale) : node_modules, caches, Temp, Windows.old, Corbeille,
  fichiers de 1 Go et plus, rien de modifié depuis 2 ans, archives et images disque, gros
  fichiers en double ; un clic filtre la carte.
- **Types de fichiers** : extensions classées par taille sur toute l'analyse (tous les fichiers,
  petits compris) ; un clic les montre sur la carte. Mémoire : un octet par dossier (extension
  majoritaire de ses petits fichiers), logé dans le remplissage du nœud (48 octets inchangés).
  Dans un sous-dossier, la liste porte sur ce dossier : estimation, car les fichiers de 256 Mo
  et plus y sont comptés exactement mais les petits fichiers d'un dossier comptent tous pour
  son extension majoritaire.
- **F2** : renommer (nom sélectionné sans l'extension, comme dans l'Explorateur) ·
  **Ctrl+molette** (ou Ctrl+plus, Ctrl+moins, Ctrl+0) : taille du texte, gardée dans
  `%APPDATA%\diskray\zoom.txt`
- **Espace** : aperçu de l'élément survolé (tailles, fichiers, date, contenu le plus lourd)
- **Sélection** (M, Ctrl+clic ou Maj+clic ; dans l'arborescence, Maj+clic prend toute la plage de
  lignes) : on marque plusieurs éléments, la barre latérale donne le total, puis une seule
  confirmation pour tout envoyer à la Corbeille ou tout supprimer définitivement. Suppr et
  Maj+Suppr sur un élément marqué agissent sur toute la sélection
- **Suppr** : envoyer à la Corbeille · **Maj+Suppr** : supprimer définitivement (avec confirmation) ;
  l'arbre et la treemap se mettent à jour sans rescanner. Après la Corbeille, **Annuler** (ou
  Ctrl+Z) pendant 10 s remet en place, comme « Restaurer » dans l'Explorateur (lecture de
  `$Recycle.Bin\<SID>\$I…`)
- **Suppression impossible** : une fenêtre dit pourquoi et ce qu'on risque. Elle donne le
  programme qui garde le fichier ouvert (Restart Manager, sans admin). Elle distingue aussi
  pagefile.sys, swapfile.sys et hiberfil.sys utilisés par ce Windows de ceux laissés par une
  autre installation : un ancien disque système, par exemple, sans risque à supprimer. De même
  pour `X:\Windows` ou `X:\Program Files` d'un ancien Windows (fichiers de TrustedInstaller). Enfin,
  elle signale les droits admin et les fichiers de Windows à ne pas forcer. Selon le cas :
  **Réessayer**, **Relancer en admin**, ouvrir les réglages de mémoire virtuelle, ou copier la
  commande (`powercfg /hibernate off`, `takeown` + `icacls`). En admin, **Supprimer en forçant**
  fait tout en un seul passage, avec le pourcentage : le droit de restauration de l'admin
  ouvre et supprime chaque élément quel que soit son propriétaire, sans changer les droits
  (définitif ; jonctions supprimées sans descendre dedans). Pour ces fichiers de Windows, la
  confirmation avertit avant la suppression.
- **F5** : rescanne seulement le dossier affiché et greffe le résultat dans l'arbre (la racine :
  scan complet). Les totaux par type ne sont pas mis à jour par un rafraîchissement partiel.
- **Retour sur un lecteur déjà analysé** : instantané. diskray garde l'arbre des 6 derniers
  lecteurs ou dossiers (avec la vue, la sélection et les dossiers dépliés) et le vérifie par le
  journal des modifications NTFS (USN), lisible sans admin : si rien n'a changé, l'arbre est
  exact ; sinon seuls les dossiers modifiés sont relus (et les dossiers créés analysés). Journal
  dépassé, ou lecteur sans journal (FAT, exFAT, réseau, images) : l'arbre reste affiché pendant
  une nouvelle analyse en arrière-plan. Les arbres gardés sont compressés (C: entier : 53 Mo
  → 12 Mo, décompressé en 0,1 s au retour). Ils sont aussi enregistrés dans le profil
  (`%LOCALAPPDATA%\diskray\scans`) pour rouvrir un lecteur sans attendre au lancement suivant :
  réglage « Garder entre deux lancements » (activé par défaut) et bouton pour les effacer. Les
  analyses faites en admin ne sont ni enregistrées ni rechargées ; un fichier abîmé est ignoré.
  Ce qui prend du temps (décompression, lecture sur le disque, pistes de ménage, compression)
  se fait en arrière-plan : passer vite d'un lecteur à l'autre ne fige pas l'interface. Un arbre
  rouvert n'est vérifié qu'après 0,4 s d'affichage, et au plus une fois toutes les 5 s.
- **Flèches** : case voisine sur la carte (frère, parent, enfant dans les anneaux et bandes) ·
  **Entrée** : entrer · **?** : liste des raccourcis
- En mode **Par âge**, l'âge est aussi écrit dans les grandes cases (pas seulement la couleur)
- Retour arrière : dossier parent · Alt+← / Alt+→ ou boutons de souris : historique
- Arborescence à droite, repliable, synchronisée avec la treemap ; les dossiers parents de
  ce qui est affiché restent épinglés en haut (clic : remonter jusqu'à eux)
- **Taille des fichiers / taille sur le disque** : bascule instantanée (compression NTFS,
  fichiers creux, fichiers OneDrive en ligne uniquement)
- **Français, English, Español, Deutsch** : langue de Windows par défaut, choix dans la barre
  latérale (gardé dans `%APPDATA%\diskray\langue.txt`) ; unités et séparateurs suivent la langue.
  Traductions dans `src/i18n.rs` (clé = texte français). Le CLI et le serveur MCP suivent le même
  réglage (l'aide du CLI et les descriptions des outils MCP restent en français).
- **Dossiers inaccessibles** : lien dans la barre d'état → liste avec la raison donnée par
  Windows (« Accès refusé »…), regroupée par cause, copiable

## Ligne de commande et serveur MCP

`diskray-cli.exe` (console) partage le même moteur :

```
diskray-cli C:\tmp --depth 2 --min 1G --files 10   # arbre indenté + plus gros fichiers
diskray-cli C:\tmp --depth 1 --json                # même chose en JSON
diskray-cli mcp                                    # serveur MCP (stdio)
```

Le serveur MCP expose `scan`, `children`, `largest_files` et `inaccessible`. Il garde les
scans en mémoire pour la session : seul le premier appel sur un lecteur coûte un scan, les
suivants (sur ce chemin ou en dessous) sont instantanés ; `refresh: true` force un rescan.
Enregistré dans Claude Code avec :

```
claude mcp add diskray --scope user -- C:\...\diskray\target\release\diskray-cli.exe mcp
```

Une session Claude ouverte garde l'exe verrouillé : pour recompiler, renommer d'abord
`diskray-cli.exe` (Windows autorise à renommer un exe en cours d'exécution).

## Mises à jour et réseau

La seule connexion de diskray est la vérification des mises à jour. Au démarrage, il demande en
arrière-plan la dernière release de [Kenshin9977/diskray](https://github.com/Kenshin9977/diskray/releases).
Si elle est plus récente, un bandeau l'annonce sous la barre du haut :

- **Installer** télécharge `diskray.exe` et `diskray-cli.exe` (seulement ceux présents à côté de
  l'exe) et les vérifie : leur empreinte SHA-256 doit correspondre à `SHA256SUMS.txt`, et leur
  signature Authenticode doit être valide et venir du même éditeur que l'exe en cours. Une copie
  non signée (compilée soi-même) ne se met donc pas à jour toute seule.
- Rien n'est touché avant la fin des vérifications. Les anciens exes sont alors renommés en
  `*.old` (Windows le permet même s'ils tournent) et les nouveaux prennent leur place. Les
  fenêtres diskray et les serveurs MCP déjà ouverts continuent sur l'ancienne version jusqu'à leur
  redémarrage, et les `*.old` sont effacés au lancement suivant.
- **Redémarrer maintenant** relance diskray sur le même dossier, sinon la nouvelle version démarre
  la fois suivante. Pour une copie installée, la version affichée dans « Applications
  installées » suit.
- En ligne de commande : `diskray-cli update` installe, `diskray-cli update --check` vérifie
  seulement.

Pour couper la vérification : décocher **Mises à jour > Vérifier au démarrage** dans la barre
latérale (enregistré dans `%APPDATA%\diskray\mises-a-jour.txt`), ou définir la variable
d'environnement `DISKRAY_NO_UPDATE=1`.

## Comment c'est rapide et léger

- Lecture des dossiers par blocs de 64 Ko (`GetFileInformationByHandleEx`,
  `FileFullDirectoryInfo`) : des centaines d'entrées par appel système, taille sur disque
  fournie gratuitement, seuls les noms de dossiers et de gros fichiers convertis en UTF-8.
- L'arbre final est construit pendant le parcours (pas d'arbre intermédiaire), dans des
  blocs de taille fixe : rien n'est recopié en grandissant.
- On ne garde **pas** chaque fichier : seulement les cumuls par dossier, plus les fichiers
  de 256 Mo et plus. Les petits fichiers d'un dossier forment un enfant virtuel « [fichiers] »
  calculé à la volée (taille du dossier − enfants).
- Seuls les noms des sous-dossiers en attente sont gardés pendant le parcours, pas leur chemin.
- 12 threads par défaut sur SSD (moitié des cœurs logiques, entre 4 et 16) : au-delà, la
  contention coûte plus qu'elle ne rapporte. 24 sur disque dur, qui réordonne lui-même les
  lectures en attente. Réglable avec `DISKRAY_THREADS`.
- Sous-dossiers parcourus dans l'ordre de leur numéro de fiche MFT (NTFS, ReFS) : la tête du
  disque dur balaie la MFT au lieu de sauter.
- Rendu OpenGL (glow) : bien plus sobre que wgpu sur une carte NVIDIA
  (78 Mo à vide contre 386 Mo en DX12). Icônes dessinées, pas de police d'emoji.

## Mesures (C:, 3,5 To, 733 993 dossiers, 5,4 M fichiers, sans admin)

| | Durée | RAM max | RAM ensuite |
|---|---|---|---|
| WizTree (CLI, sans admin) | 405 s | 2,6 Go | — |
| WizTree (admin, MFT) | 42 s | — | — |
| diskray v1 | 27 s | 210 Mo privés | 164 Mo privés |
| diskray actuel, 1er scan (cache froid) | 22–23 s | 162 Mo privés | 145 Mo privés avec la treemap affichée (arbre : 47,5 Mo) |
| diskray actuel, scans suivants (cache chaud) | 13 s | idem | idem |

Le premier scan lit les métadonnées NTFS sur le disque ; ensuite, Windows les garde en
cache dans la RAM tant qu'elle n'est pas réclamée, d'où les 13 s des scans répétés.

Banc d'essai : `DISKRAY_BENCH=mesures.txt diskray.exe C:` ajoute une ligne de mesures au
fichier et ferme l'appli à la fin du scan.

Sur disque dur, le parcours coûte un déplacement de tête par dossier (~4-6 ms) : E: (WD Green,
94 000 dossiers) prend 424 s, F: (9 500 dossiers) 59 s. D'où la première piste.

### Parcours sans admin : ce qui a été essayé (2026-11-29, à froid, `examples/walkbench.rs`)

| E: disque dur, moyenne de 2 passages | Durée |
|---|---|
| Avant (12 threads, ordre du répertoire) | 389 s |
| Tri par numéro MFT, 12 threads | 320 s |
| **Tri + 24 threads (retenu)** | **280 s (−28 %)** |
| Tri + 4 / 48 / 64 threads | 469 / 339 / 349 s |
| Tri + ouverture relative au parent | 321 s (aucun gain) |

Sur C: (SSD, cache chaud, 4 passages) toutes les variantes font 14,7 s : ni le tri, ni un
tampon de 1 Mo, ni l'ouverture relative (`NtCreateFile` + `RootDirectory`) ne changent rien,
et 24 threads y est plus lent (18,9 s). À froid, C: varie de 25 à 61 s d'un passage à l'autre
(Windows recharge son cache juste après la purge) : inexploitable pour comparer.
Pistes écartées après recherche : requêtes de dossier asynchrones (peu prises en charge par
NTFS), IoRing (pas d'opération de lecture de dossier), service installé en admin (refusé).

`walkbench <cible> <étiquette>` (à lancer en admin) vide le cache de Windows puis parcourt la
cible ; `WALKBENCH_WARM=1` garde le cache.

### Prototype MFT (admin), mesuré à froid après purge du cache

| | Parcours actuel (froid / chaud) | Lecture MFT (froid / chaud) |
|---|---|---|
| C: NVMe, 6,6 Go de MFT | 45,7 s / 14,1 s | **6,4 s / 3,3 s** (2 Go/s) |
| E: disque dur, 1,4 Go de MFT | 331 s | **11,3 s** (124 Mo/s) |

Mesuré à froid après purge du cache (aujourd'hui : `examples/walkbench.rs`). Comptes cohérents
(E: 1 082 005 fichiers contre 1 083 159). Sur C:, la MFT trouve 5,23 M fichiers contre 5,46 M
au parcours : les liens physiques (WinSxS…) n'y sont comptés qu'une fois.

### Mode MFT intégré (`src/mft.rs`)

Lecteur NTFS entier + droits admin → lecture de la MFT ; sinon (dossier, FAT/exFAT, pas admin)
parcours des dossiers. Sans admin, l'appli l'explique pendant le scan (« ~7× plus rapide en
admin », ~30× sur disque dur, selon le type de disque détecté) avec un bouton « Relancer en
admin » ; la barre d'état et le CLI/MCP le rappellent aussi. `DISKRAY_NO_MFT=1` force le parcours.

Dans l'appli : C: 5,6 s (0 dossier inaccessible, 177 Mo de RAM au pic). Seules différences avec
le parcours : les liens physiques (WinSxS, objets git partagés entre clones…) sont comptés une
fois, dans le dossier de leur premier nom.

### Linux : WSL et images .vhdx (`src/linux.rs`)

Les distributions WSL (lues dans le registre) apparaissent dans la barre latérale ; un
.vhdx se scanne aussi par son chemin ou par clic droit « Analyser le contenu (ext4) ».

- Lecture directe de l'image : conteneur VHDX par [`vhdx-core`](https://crates.io/crates/vhdx-core),
  ext4 par [`ext4-view`](https://crates.io/crates/ext4-view) (lecture seule, sans `unsafe`).
  Disque entier ou première partition ext4 (MBR/GPT). Ubuntu (5 900 dossiers, 9,4 Go) : 1,1 s.
- WSL récent laisse lire son .vhdx même en marche : dernières écritures possiblement absentes,
  signalé dans la barre d'état.
- Si le .vhdx est verrouillé, ou si on scanne `\\wsl.localhost\<distro>` : parcours du partage
  réseau (1,7 s ici), en ignorant `/proc`, `/sys`, `/dev`, `/run`, `/mnt` à la racine. Message
  « mode lent » : plus lent, dossiers de root illisibles, pilotes Windows montés par WSL comptés.
- Image : lecture seule, suppression désactivée.

## Pistes

- Lire la MFT et l'analyser en parallèle (lecture et décodage se chevauchent).
- En admin, scanner un dossier via la MFT du volume (aujourd'hui : parcours).

- Liens physiques (hard links) comptés une seule fois.
- Mémoriser le dernier scan sur disque pour une réouverture instantanée.
- Mise à jour en direct (`ReadDirectoryChangesW`, ou journal USN en admin).
- Rendu logiciel pour descendre sous ~70 Mo à vide.
- Comparer deux scans : carte colorée selon ce qui a grossi ou maigri (piste UX n° 12, non faite).
  L'arbre s'écrit tel quel sur le disque (48 octets par nœud) : c'est l'affichage des écarts
  qui demande du travail.

## Licence

MIT, voir [LICENSE](LICENSE).
