# Ardoise — cahier des charges

> « Ardoise » (*slate* en anglais) est le nom de l'application, gardé pour la publication (décision de l'utilisateur, 2026-11-12).
> Ce document décrit **quoi** construire. L'ordre de construction et les critères de fin de chaque étape sont dans [ROADMAP.md](ROADMAP.md).
> Les documents de recherche qui justifient les choix techniques sont dans [docs/research/](docs/research/).

## 1. Objectif

Remplacer complètement Wacom Inkspace par une application **portable** pour Windows, qui :

- récupère en Bluetooth les pages écrites sur une **Wacom Bamboo Slate** (modèle testé : Slate Large, A4) ;
- fait de même avec une **Xiaomi Mijia « petit tableau noir », version mémoire** (13,5 pouces, Bluetooth) : pages enregistrées et mode direct (ajout demandé par l'utilisateur le 2026-11-12, `docs/questions.md` Q14) ;
- permet d'écrire **en direct** à l'écran avec la tablette, y compris au vidéoprojecteur en classe ;
- range les notes dans un **dossier choisi par l'utilisateur** (en pratique un dossier synchronisé par Nextcloud), pour les retrouver sur tous ses ordinateurs ;
- permet de modifier, découper, assembler, tourner, rejouer, exporter les notes (images, PDF, SVG, vidéos) ;
- reprend toutes les fonctions utiles d'Inkspace et en ajoute d'autres (voir §4).

## 2. Contraintes

| Sujet | Contrainte |
|---|---|
| Système | Windows 11 x64 (Windows 10 si ça ne coûte rien de plus). |
| Droits | **Aucun droit administrateur** : pas d'installateur, pas de pilote, pas de service, rien dans `Program Files` ni dans `HKLM`. |
| Portabilité | Un seul `.exe` à copier. Il doit pouvoir être lancé depuis n'importe quel dossier, y compris le dossier Nextcloud. |
| Bluetooth | Bluetooth LE intégré ou dongle USB (Bluetooth 4.0 ou plus). Aucun appairage Windows préalable ne doit être requis (à confirmer par les tests). |
| Code non signé | L'exécutable n'est pas signé : un avertissement SmartScreen au premier lancement est acceptable, il doit être documenté. |
| Langues | Interface en **français et en anglais**, langue choisie automatiquement d'après Windows, modifiable dans les réglages. |
| Technologie | Cœur en **Rust**, interface **Tauri 2** (page web affichée par WebView2, présent dans Windows 11). |
| Tablettes | Bamboo Slate (A4 et A5) visées et testées sur la Slate Large. Spark, Folio et Intuos Pro Paper : prises en charge si le protocole le permet sans effort particulier, marquées « non testées ». Xiaomi Mijia « petit tableau noir », version mémoire, 13,5 pouces (米家液晶小黑板 存储版, modèle Mi Home `jiqid.sxb.v1`) : visée et testée sur celle de l'utilisateur ; les tableaux LCD sans mémoire ni Bluetooth ne sont pas concernés. |
| Licence | Compatible avec les sources utilisées (Tuhi est sous GPL) : voir §9. |
| Publication | Sur GitHub, seulement quand l'application est testée et finalisée, et avec l'accord de l'utilisateur. |

## 3. Données et synchronisation

### 3.1 Réglages portables

- Fichier `ardoise.toml` **à côté de l'exécutable**. Si ce dossier n'est pas accessible en écriture, repli sur `%APPDATA%\Ardoise\ardoise.toml`.
- Les réglages qui dépendent de l'ordinateur sont rangés par nom de machine, car le chemin du dossier Nextcloud diffère d'un PC à l'autre :
  ```toml
  [machines."PC-MAISON"]
  library = 'C:\Users\prof\Nextcloud\Ardoise'
  [machines."PC-BOULOT"]
  library = 'D:\Nextcloud\Ardoise'
  ```
- Au premier lancement sur un PC inconnu : assistant qui demande le dossier de bibliothèque (ou en détecte une existante).
- Les caches (miniatures, index de recherche, données WebView2) restent **locaux à chaque PC** et ne sont jamais écrits dans la bibliothèque.

### 3.2 Bibliothèque

- Un dossier ordinaire, lisible sans l'application. **Une note = un fichier `.ardoise`**, rangé dans des sous-dossiers qui servent de classeurs.
- Nom de fichier lisible : `2026-10-24 Titre de la note.ardoise`. Renommer une note renomme le fichier.
- Dossier `_ardoise/` à la racine de la bibliothèque, volontairement **non caché** : avec ses réglages par défaut, le client Nextcloud ne synchronise pas les dossiers cachés (nom commençant par un point). Une bibliothèque qui a encore l'ancien dossier `.ardoise/` est migrée automatiquement à l'ouverture. Contenu :
  - `device.json` : identifiant d'enregistrement de la tablette, **partagé par tous les PC** (enregistrer la tablette une seule fois suffit) ; la tablette Xiaomi a son propre fichier à côté, partagé de la même façon, et une version d'Ardoise qui ne la connaît pas continue de fonctionner avec la Bamboo ;
  - `diagnostics/` : journaux Bluetooth détaillés (§4.8) ;
  - `trash/` : corbeille (notes supprimées, vidée après 30 jours ou à la demande).
- Exports automatiques optionnels (PDF ou PNG) dans un sous-dossier configurable, pour consulter les notes depuis le téléphone via l'appli Nextcloud.

### 3.3 Format de fichier `.ardoise`

- Archive ZIP contenant :
  - `note.json` : version du format, identifiant unique, titre, dates, taille et orientation de la page, fond (couleur, texture, modèle), étiquettes, liste des calques ;
  - `strokes.bin` : traits en binaire compact (x, y, pression, horodatage par point ; outil, couleur, épaisseur, calque par trait) — format décrit dans `docs/file-format.md` ;
  - `original.bin` : copie intacte des traits reçus de la tablette, pour « revenir à l'original » ;
  - `thumb.png` : miniature ;
  - optionnel : `audio.opus` (narration), `background.*` (image ou PDF de fond), `text.json` (texte reconnu).
- Le format est **versionné** ; une version plus récente de l'application sait lire toutes les versions précédentes.

### 3.4 Sûreté face à Nextcloud

- Écriture **atomique** : fichier temporaire dans le même dossier, puis renommage. Jamais de fichier à moitié écrit.
- Aucun fichier verrou ni base de données partagée dans la bibliothèque (source classique de conflits de synchro).
- Surveillance du dossier : une note modifiée sur un autre PC se met à jour à l'écran.
- Les copies en conflit créées par Nextcloud (`… (conflicted copy …)`) sont repérées et proposées à la comparaison.
- Une note ouverte en modification sur deux PC à la fois : la dernière sauvegarde ne doit pas écraser l'autre sans prévenir (comparaison de la date de modification avant écriture).

## 4. Fonctionnalités

Priorités : **P1** = indispensable pour remplacer Inkspace, **P2** = proposé et accepté, **P3** = si le temps le permet.

### 4.1 Tablette (P1)

- Recherche des tablettes à proximité et **enregistrement** guidé (appui long sur le bouton, animation explicative). L'enregistrement rend la tablette inutilisable par l'appli du téléphone et par Inkspace : l'assistant le dit avant.
- Connexion automatique quand la tablette enregistrée est à portée.
- **Synchronisation** des pages stockées : à la connexion (automatique, désactivable) ou à la demande ; chaque page devient une note ; option « effacer de la tablette après import réussi » (activée par défaut, l'effacement n'a lieu qu'après écriture vérifiée du fichier). Une page de la Bamboo Slate qui ne peut pas être lue jusqu'au bout devient une note avec ce qui a pu être lu, un avertissement et toutes les données de la tablette ; elle ne bloque pas les suivantes (`docs/questions.md` Q27). Une page dont la tablette interrompt l'envoi, et qui est illisible, reste sur la tablette.
- Informations : nom, batterie et charge, version du firmware, nombre de pages en mémoire, modèle et taille.
- Réglages : renommer la tablette, mettre à l'heure, orientation (droitier / gaucher), oublier la tablette.
- **Tablette Xiaomi** (ajout demandé par l'utilisateur le 2026-11-12, `docs/questions.md` Q14 ; protocole dans `docs/research/xiaomi-blackboard.md`) :
  - « Ajouter une tablette » la trouve quand elle est allumée et que Mi Home ne l'occupe pas. Il n'y a ni appui long ni enregistrement : elle reste liée à Mi Home, et Ardoise n'utilise ni le compte ni le service Xiaomi.
  - Ardoise retient les deux tablettes (la Bamboo et la Xiaomi) et se connecte à celle qui est allumée ; chacune s'oublie séparément.
  - Synchronisation comme pour la Bamboo : à la connexion ou à la demande, chaque page devient une note, datée du moment où elle a été enregistrée sur la tablette. Cette tablette ne donne que sa page la plus ancienne : la suivante ne se lit qu'une fois celle-ci effacée. Ardoise efface donc chaque page après l'écriture vérifiée de sa note (comme le fait Mi Home). Si l'option « effacer de la tablette après import réussi » est désactivée, Ardoise n'importe les pages de cette tablette qu'à la demande, après avoir dit qu'elles seront effacées. Cette demande ne compte que si elle est confirmée pendant que la tablette Xiaomi est connectée : une synchronisation demandée alors qu'elle ne l'est pas n'importe pas ses pages plus tard (`docs/questions.md` Q15).
  - Quand on enregistre de nouveau un écran sans l'avoir effacé, la tablette donne une page qui contient tout l'écran. Ardoise met alors à jour la note de la version précédente au lieu d'en ajouter une seconde, à deux conditions : cette note n'a pas été modifiée depuis son import (son titre, ses mots-clés et son classeur ne comptent pas), et la nouvelle page la contient en entier. Sinon elle ajoute une nouvelle note, comme pour toute autre page (décision de l'utilisateur du 2026-11-13, `docs/questions.md` Q16).
  - Informations : batterie, mémoire libre, nombre de pages en mémoire, modèle. La tablette est mise à l'heure à chaque connexion. Elle n'a ni nom à changer ni version de firmware lisible. Comme la Bamboo, elle se tient dans quatre positions (boutons en bas, en haut, à droite ou à gauche), au choix dans ses réglages ou, pendant le direct, par quatre boutons de la barre du haut : Ardoise redresse l'écriture, pour les pages importées comme pour le direct, et un changement pendant le direct tourne la page en cours avec ce qui y est déjà écrit (demandes de l'utilisateur du 2026-11-13, `docs/questions.md` Q17 et Q19). Exception : ce qui a été écrit avec le stylet de l'ordinateur avant que la tablette se connecte reste à l'endroit, et la page prend la forme de celle de la tablette (2026-12-23, Q29).
  - Limites, dites dans le guide : la tablette ne parle qu'à une application à la fois (fermer Mi Home ou couper le Bluetooth du téléphone) ; les pages vont à l'application qui les importe la première (Mi Home les efface aussi après import) ; la tablette ne donne pas l'heure de chaque point, donc la relecture et la vidéo d'une page récupérée rejouent les traits à vitesse régulière ; la page fait environ 20 × 27 cm, en hauteur ou en largeur selon la position.
  - Ardoise n'envoie à cette tablette que des commandes observées dans les échanges de Mi Home ; ce qu'elle ne comprend pas est ignoré et consigné dans le journal de diagnostic.

### 4.2 Mode direct (P1)

- La tablette envoie le tracé en temps réel ; il s'affiche avec l'outil, la couleur et la texture choisis.
- Latence cible : affichage moins de 30 ms après réception du point.
- Chaque session directe est enregistrée comme une note. Le bouton de la tablette crée une nouvelle page (ou un nouveau calque, au choix).
- Avec la tablette Xiaomi (§4.1), le mode direct fonctionne de la même façon : outil, couleur, texture, pression, pointeur laser au survol, autre écran, partage, retouches. Avant de commencer, Ardoise récupère les pages enregistrées dans la tablette : effacer l'écran pendant le direct peut faire perdre la page de l'écran en cours si elle n'a pas été récupérée. Si la synchronisation automatique ou l'effacement après import est désactivé, Ardoise demande d'abord de les importer et ne lance le direct qu'ensuite (décision de l'utilisateur du 2026-11-13, `docs/questions.md` Q16). Enregistrer la page avec le bouton de la tablette n'interrompt pas le direct. Quand on efface l'écran de la tablette avec son bouton, le direct passe à une nouvelle page si la tablette le signale ; sinon on change de page depuis l'ordinateur. Un direct reste sur la tablette avec laquelle il a commencé : si la liaison se perd, Ardoise attend cette tablette et ignore l'autre ; pour changer de tablette, on termine le direct et on en lance un autre (`docs/questions.md` Q15).
- **Classe et vidéoprojecteur** (bureau étendu) :
  - fenêtre de présentation **plein écran sur l'écran choisi** (le projecteur), sans aucun élément d'interface ;
  - fenêtre de commande sur l'écran de l'ordinateur : outils, couleurs, pages, aperçu de ce qui est projeté ;
  - zoom et déplacement de la zone projetée ; « tableau noir » (fond ardoise, craie) ;
  - pointeur laser (le stylet en survol montre un point lumineux sans écrire) ;
  - effacement rapide de la page, page suivante / précédente au clavier ou par le bouton de la tablette.
- **Reprendre le direct sur une feuille** (ajout demandé par l'utilisateur le 2026-11-04, `docs/questions.md` Q9) : depuis le menu d'une note ou l'éditeur, le mode direct repart sur cette note. La nouvelle écriture s'ajoute à la note elle-même, qui garde son fond, ses calques et sa narration, et son état d'origine reste récupérable (« Revenir à l'original »). Si elle a changé ailleurs entre-temps, rien n'est écrasé : une nouvelle note est créée à côté, et Ardoise le dit. La page suivante crée une note neuve. Une feuille se reprend avec la tablette faite pour elle : une page de la Xiaomi (environ 20 × 27 cm, en hauteur ou en largeur) avec la Xiaomi, toute autre feuille avec la Bamboo Slate. Avec l'autre tablette, Ardoise refuse et n'écrit rien sur la note. Une page de la Xiaomi doit aussi être dans le même sens que la position réglée pour la tablette (page en largeur : boutons à droite ou à gauche ; page en hauteur : boutons en bas ou en haut) ; sinon Ardoise refuse de même, et dit de choisir la position qui correspond (accord de l'utilisateur du 2026-11-13, `docs/questions.md` Q15 et Q18). Pendant ce direct, la feuille garde sa forme : seules les deux positions de son sens sont proposées (Q19).
- **Retoucher pendant le direct** (même ajout ; déplacer et redimensionner ajoutés à la demande de l'utilisateur le 2026-11-12) : dans la fenêtre de commande, un outil Sélection (rectangle, lasso ou clic ; un nouveau clic sur le bouton ou la touche V change de façon, la dernière façon utilisée étant retenue et commune avec l'éditeur ; on quitte l'outil en choisissant Stylo ; 2026-11-15, Q22) permet de supprimer des traits, de changer leur couleur, de les déplacer ou de les redimensionner (on saisit le cadre de la sélection ou l'un de ses coins, au stylet, au doigt ou à la souris), sans passer par l'éditeur et pendant que la tablette continue d'écrire. Le vidéoprojecteur et les écrans du partage montrent aussitôt le résultat, jamais la sélection. Ctrl+Z annule ces actions et l'effacement de la page, pas l'écriture de la tablette.
- **Corriger pendant le direct** (ajout demandé par l'utilisateur le 2026-11-11, `docs/questions.md` Q11) : pendant qu'un élève écrit avec la tablette, l'enseignant écrit en même temps dans la fenêtre de commande avec le stylet de l'ordinateur (outil Stylo, à côté de Sélection), avec son propre style (rouge par défaut). Une zone Calques dans la fenêtre de commande montre le calque où écrit la tablette et celui où agit l'ordinateur : l'ordinateur (stylo, bout gomme du stylet, sélection) n'agit que sur le calque choisi d'un clic, la tablette toujours sur le sien, qu'on peut changer. Ce que l'ordinateur écrit est enregistré dans la note à son heure, apparaît aussitôt au vidéoprojecteur et sur les écrans du partage, et Ctrl+Z l'annule.
- **Papier et fond pendant le direct** (ajout demandé par l'utilisateur le 2026-11-11, `docs/questions.md` Q13) : dans la fenêtre de commande, changer le papier (couleur, modèle, texture) et mettre une image ou une page de PDF sous la page en cours, au vidéoprojecteur et sur le partage aussi.

### 4.3 Bibliothèque (P1)

- Grille de miniatures, tri par date ou titre, classeurs (sous-dossiers), déplacement par glisser-déposer.
- **Annuler un déplacement** (ajout du 2026-11-15) : tout déplacement de notes vers un autre classeur, et tout dépôt de notes sur Favoris ou sur une étiquette, peut être annulé par Ctrl+Z ou par le bouton Annuler du message ; l'annulation remet chaque note dans son classeur et à sa place d'origine, sans jamais écraser une note modifiée entre-temps.
- Étiquettes de couleur, favoris, recherche par titre et étiquettes (P1), par texte manuscrit reconnu (P2, §4.7).
- Sélection multiple : exporter, imprimer, déplacer, étiqueter, mettre en favoris, tourner, dupliquer, assembler, supprimer. Toutes les actions sur les notes sont dans le menu contextuel d'une carte (clic droit, bouton ⋯, touche Menu, appui long) : sur une carte de la sélection il agit sur toute la sélection, sur une autre carte sur cette note seule. Aucune barre de boutons au-dessus des cartes ; seul le nombre de notes sélectionnées s'affiche (2026-11-15, Q23).
- **Dupliquer une note** (ajout du 2026-11-13, Q20) : par le clic droit sur une carte ou pour la sélection ; la copie est dans le même classeur, à la même date, son titre suivi de « (copie) », avec son son et l'original de la tablette, sans le favori. **Changer la date** d'une note au clic droit : aujourd'hui, ou une date choisie.
- **Ordre du classeur** (ajout du 2026-11-13, Q20) : un tri de plus, où l'on range les notes d'un classeur par glisser-déposer entre les cartes. L'ordre est enregistré dans le classeur (il suit la synchronisation) ; chaque classeur a le sien, et un classeur parent montre ses notes puis celles de ses sous-classeurs ; une note qui arrive se place à la fin. Les boutons note précédente et note suivante de l'éditeur et l'export de plusieurs notes suivent l'ordre affiché.
- **Sommaire du classeur** (ajout du 2026-11-13, Q20) : la liste des signets (§4.4) de ses notes, dans l'ordre du classeur ; un clic ouvre la note à cet endroit. La recherche trouve aussi les signets.
- Corbeille avec restauration.
- **Import des notes Inkspace** existantes sur l'ordinateur (P1, cet ordinateur en a 22) : détection automatique de l'installation d'Inkspace, import sans rien modifier côté Inkspace (détails et limites en §6.3).

### 4.4 Édition d'une note (P1 sauf mention)

- **Outils d'encre** sensibles à la pression : stylo à bille, stylo plume, feutre, crayon (texture granuleuse), pinceau, surligneur (P2), craie (P2).
- **Couleurs** : palette (dont les couleurs d'Inkspace) + couleurs personnalisées mémorisées ; **épaisseur** réglable.
- **Fonds** : blanc, crème, kraft, ardoise noire ; modèles ligné, Seyès, quadrillé 5 mm, millimétré, pointillé, partition (P3) ; texture de papier.
- Le style peut s'appliquer à toute la note ou à une sélection de traits.
- **Calques** : la tablette peut en créer (bouton), l'utilisateur peut les afficher/masquer, fusionner, réordonner. Dans la zone Calques (ajout du 2026-11-11, Q11), un clic sur un calque le choisit, et le stylet, la gomme et la sélection n'agissent que sur lui ; un œil, barré quand le calque est masqué, l'affiche ou le masque ; un crayon après son nom le renomme.
- **Sélection au rectangle ou au lasso** (un clic sur le bouton de l'outil pendant qu'il est actif, ou la touche V, passe de l'un à l'autre ; revenir à l'outil depuis un autre redonne la dernière façon utilisée, la même dans l'éditeur et dans le mode direct, retenue sur l'ordinateur ; le bouton du stylet trace toujours un lasso) : déplacer, redimensionner, recolorer, changer d'outil, supprimer, copier (rectangle et mémoire de la façon ajoutés les 2026-11-14 et 2026-11-15, Q22).
- **Gomme** : trait entier ou partielle.
- **Annuler / rétablir** sans limite pendant la session.
- **Rotation** de la page par quart de tour ; **recadrage** (manuel ou automatique autour du contenu).
- **Découper une page** : à un instant choisi sur la ligne du temps (tout ce qui a été écrit après passe dans une nouvelle note), ou selon une zone tracée.
- **Assembler des pages** : superposer plusieurs notes sur une seule page, ou les mettre bout à bout (page longue).
- **Redresser les formes** : transformer un tracé à main levée en droite, cercle, rectangle, flèche (P2). Un réglage à côté du bouton (ajout du 2026-11-11, Q12) choisit la tolérance, de stricte à souple, la taille minimale des formes et l'alignement automatique (rendre horizontal ou vertical, faire un cercle ou un carré) ; tant qu'il est ouvert, la page montre ce qui serait redressé. Les valeurs sont retenues pour toutes les notes, et l'assistant redresse avec les mêmes.
- **Fond image ou PDF** importé, à annoter (P2).
- **Texte tapé au clavier** (décidé le 2026-11-13, Q20 ; était P3) : un outil Texte pose un cadre où l'on tape ; deux polices fournies avec l'application, Latin Modern (celle de LaTeX) et Andika ; trois tailles, la couleur de l'outil, gras ou non, sans mise en forme à l'intérieur d'un cadre. Le texte se déplace, se redimensionne et se sélectionne avec les traits ; il figure dans tous les exports et apparaît d'un coup dans la relecture.
- **Équation** (ajout du 2026-11-13, Q20) : un outil où l'on tape du code LaTeX en mode mathématique (chimie `\ce{...}` comprise), avec l'aperçu en direct ; l'équation est posée sur la page comme un dessin vectoriel, la note garde son code, et un double-clic le rouvre. Ce n'est pas un LaTeX complet. Changer d'outil, annuler, ou toute autre action qui fermerait le panneau alors que son code n'est pas posé demande d'abord confirmation (poser, abandonner, continuer l'écriture) (2026-11-14, Q21).
- **Outils de tracé** (ajout du 2026-11-13, Q20) : ligne, rectangle, ellipse, avec trois boutons à bascule utilisables sans clavier : forme régulière (carré, cercle, ligne calée sur l'horizontale, la verticale ou une diagonale ; Maj le temps d'un tracé), depuis le centre (Alt), aimanter au modèle de la page (intersections du quadrillé, du millimétré et du pointillé ; lignes du ligné ; lignes et grands carreaux du Seyès). Rien n'est redressé sans qu'on le demande. Les formes sont des traits ordinaires. Dans l'éditeur seulement, pas pendant le direct.
- **Signets** (ajout du 2026-11-13, Q20) : un mot ou une courte phrase tapés à un endroit de la page ; visibles dans l'éditeur, absents des exports image et vidéo ; ils font le sommaire du classeur (§4.3) et les signets du PDF d'un classeur (§4.6).
- **Échap dans l'éditeur** (ajout du 2026-11-13, Q20) : annule l'action en cours ; sinon ferme le panneau ou l'outil ouvert ; sinon désélectionne ; sinon revient à la bibliothèque comme le bouton « Bibliothèque » : avec des modifications non enregistrées, il pose la même question (enregistrer et revenir, revenir sans enregistrer, rester), sans modification il revient aussitôt ; rien pendant un enregistrement sonore (dernière étape modifiée le 2026-11-14, Q21).
- **Revenir à l'original** de la tablette (P2).
- **Projeter la note de l'éditeur** (ajout du 2026-11-11, Q13) : la page de l'éditeur en plein écran sur le vidéoprojecteur, mise à jour à chaque trait, avec le zoom de la zone projetée.

### 4.5 Relecture et vidéo

- Lecture animée du tracé avec ligne du temps, pause, vitesse de 0,25× à 16× (P1).
- Option « supprimer les temps morts » (raccourcit les pauses longues) (P1).
- **Exports animés** (P1) : MP4 (H.264), GIF animé, WebP animé, WebM. Réglages : résolution (720p, 1080p, 4K, ou taille de la page), images par seconde, durée cible ou vitesse, fond inclus ou transparent (GIF/WebP), image finale figée pendant N secondes.
- Le MP4 utilise l'encodeur intégré à Windows (Media Foundation : vidéo H.264, son AAC). S'il manque (éditions « N » de Windows sans le Media Feature Pack), l'application propose de télécharger OpenH264 chez Cisco, en affichant sa licence, et le range dans son dossier local.
- **Narration au micro** (P1) : choix du micro parmi ceux connectés, niveau d'entrée visible, enregistrement pendant une relecture, pendant le mode direct, ou pendant qu'on écrit dans l'éditeur (ajout du 2026-11-11, Q13 : les traits écrits pendant l'enregistrement prennent l'heure du son) ; le son est intégré aux exports MP4 et WebM.

### 4.6 Export, import, partage

- **Images** : PNG (fond transparent possible), JPG ; résolution au choix (P1).
- **SVG** vectoriel, épaisseur variable fidèle à la pression, ouvrable dans Inkscape (P1).
- **PDF** vectoriel, une ou plusieurs notes, format A4 ou taille réelle de la page (P1).
- **Exporter un classeur en PDF** (ajout du 2026-11-13, Q20) : par le clic droit sur un classeur, toutes ses notes dans son ordre, avec ses signets comme signets du PDF ; les sous-classeurs en option. **Impression** : 1, 2 ou 4 pages par feuille, les sous-classeurs en option.
- **Calques à l'export** (ajout du 2026-11-11, Q11) : pour le SVG et le PDF, au choix séparés (un calque du fichier par calque de la note, à afficher ou masquer dans Inkscape, Acrobat Reader ou Firefox) ou fusionnés ; une image (PNG, JPG, WebP) les fusionne toujours. Un calque masqué n'est jamais exporté.
- **Copier** dans le presse-papiers pour coller directement dans Word ou OneNote (P1).
- PSD avec un calque par calque de la note (P3, Inkspace le proposait).
- Formats d'encre Wacom WILL / Universal Ink Model en lecture et écriture (P3).
- Glisser une note de l'application vers l'Explorateur ou un autre logiciel (P2).

### 4.7 Fonctions supplémentaires (P2)

- **Reconnaissance d'écriture** hors ligne en français et en anglais : recherche dans les notes manuscrites, export en texte brut.
- Thème clair / sombre / système, raccourcis clavier.

La tablette comme stylet Windows (écrire dans n'importe quel logiciel en mode direct) a été abandonnée à la demande de l'utilisateur le 2026-10-25.

### 4.8 Diagnostics et tests à distance (P1)

La tablette est au travail alors que le développement se fait à la maison. L'application doit donc pouvoir produire elle-même tout ce qu'il faut pour diagnostiquer un problème :

- journal détaillé de chaque échange Bluetooth (horodatage, sens, octets bruts, interprétation) dans `<bibliothèque>/_ardoise/diagnostics/AAAA-MM-JJ_HHMMSS.jsonl` — donc récupéré automatiquement à la maison par Nextcloud ;
- **outil de test guidé** : une suite d'étapes (rechercher, enregistrer, lire les infos, télécharger les pages, mode direct pendant 30 s, dessins de référence à reproduire) qui produit un rapport ;
- ces captures servent ensuite de **données de test** rejouées par le simulateur de tablette.

Le journal détaillé couvre aussi la tablette Xiaomi, qui a sa tablette simulée. L'outil de test guidé reste propre à la Bamboo : la Xiaomi est sur le poste de développement.

### 4.9 Pilotage par un assistant (MCP)

Ajouté à la demande de l'utilisateur le 2026-10-28. Ardoise peut être commandée par un assistant comme Claude Code ou Claude Desktop, grâce au protocole MCP (Model Context Protocol). Ardoise ne contient aucune IA et reste utilisable hors ligne : c'est l'assistant de l'utilisateur qui analyse les notes, par exemple pour reconnaître les schémas et mettre une note au propre.

- `ardoise.exe --mcp` : serveur MCP local (entrée et sortie standard, aucun port réseau), déclaré une fois dans l'assistant. Il lit et écrit la bibliothèque avec le même code que l'application (écritures atomiques, contrôle des modifications concurrentes), même quand l'application est fermée.
- **Outils de lecture** : lister et chercher les notes (titre, étiquettes, classeur, dates, texte reconnu) ; lire une note (informations, traits) ; son texte reconnu avec la position des lignes ; son rendu en image, page entière ou zone, pour que l'assistant voie les schémas.
- **Outils d'écriture** : créer une note, renommer, étiqueter, ranger, assembler, découper, redresser les formes, exporter dans tous les formats, enregistrer un texte corrigé qui améliore la recherche d'Ardoise. Aucune suppression définitive : une note supprimée va à la corbeille.
- **Retoucher une note sur une copie** (ajouté à la demande de l'utilisateur le 2026-11-06, après un essai concluant sur quatre vraies notes ; `docs/questions.md` Q10) : l'assistant améliore une note sans jamais toucher à l'encre de l'original. Il crée une **copie** à côté de l'original, et le code lui interdit de modifier les traits d'une note qui n'est pas une telle copie.
  - **Ce qu'il peut faire** : redessiner les tracés (lignes, cercles, ellipses, rectangles, flèches, pointillés, courbes), en tenant compte du sens du schéma (forces égales, axes alignés) ; mettre des parties en couleur, encadrer, surligner ; déplacer, agrandir, supprimer ; ranger l'écriture (lignes droites, taille et espacement réguliers, tremblements lissés, écriture posée sur les lignes du papier), tout en gardant l'écriture de la note ; corriger une faute d'orthographe dans l'encre.
  - **Aperçu d'abord** : l'assistant envoie une liste d'ordres et reçoit l'image du résultat, sans que rien ne soit écrit. Il recommence autant qu'il faut, toujours à partir de la note telle qu'elle est, et ne crée la copie qu'à la fin. C'est lui qui décide, Ardoise qui exécute : il ne recopie jamais tous les points d'une page.
  - **Fautes d'orthographe** : l'assistant en donne d'abord la liste, l'utilisateur valide, et seules les fautes validées sont corrigées. Ordre des solutions : recopier la lettre depuis **la même écriture dans la même note** ; sinon la fabriquer avec des morceaux de cette écriture (un « g » avec le rond d'un « q » et la queue d'un « j », un « W » avec un « w » agrandi) ; sinon marquer le mot en couleur et le signaler. **Jamais de lettre prise dans une autre note**, car l'utilisateur confie parfois son calepin à un élève. Une même note pouvant contenir deux écritures, l'assistant compare les lettres avant d'en recopier une.
  - **Relecture** : une lettre recopiée, ou un mot déplacé dans sa phrase, prend sa place dans le temps ; les traits suivants se décalent si nécessaire. Si la note a une narration, rien ne se décale (l'écriture et la voix resteraient désynchronisées) : la lettre est tracée plus vite, dans le temps disponible.
  - **Compte rendu** : l'assistant dit tout ce qu'il a changé, dont chaque lettre fabriquée. Ce compte rendu reste avec la copie.
  - **Dans l'éditeur**, une copie retouchée le dit, avec **Ouvrir l'original**, **Ce qui a changé** et **Comparer** (l'original et la copie côte à côte).
  - **Redresser les formes** et **découper** passent aussi par des copies : l'original n'est plus modifié par l'assistant. (Dans l'éditeur, découper une note reste une action de l'utilisateur et ne change pas.)
- **Invites prêtes à l'emploi** : mettre une note au propre (Markdown, Word ou LaTeX), titrer et étiqueter les notes sans titre, résumer une séance pour le cahier de textes, améliorer une note sur une copie.
- **Passerelle vers l'application ouverte** : ouvrir une note, lancer la présentation, changer de page, proposer une version propre à la fin du mode direct.
- **Vie privée** : ce que l'assistant lit part chez son fournisseur, selon les réglages du compte de l'utilisateur ; le guide le rappelle (noms d'élèves). Les outils d'écriture sont séparés des outils de lecture, pour qu'on puisse limiter l'assistant à la lecture.

### 4.10 Partage de la feuille sur le réseau local (P1)

Ajouté à la demande de l'utilisateur le 2026-11-02. Un autre ordinateur du même réseau, par exemple le PC du bureau relié au vidéoprojecteur, affiche dans un simple navigateur, sans rien installer, ce que le PC d'Ardoise choisit de montrer. Ce PC est un ordinateur personnel dont l'utilisateur est administrateur.

- **C'est toujours le PC d'Ardoise qui choisit.** Le partage montre la feuille du mode direct pendant le mode direct, avec la vue de la présentation (zoom, déplacement, tableau noir, pointeur laser) et les annotations écrites par-dessus la présentation (ajout demandé par l'utilisateur le 2026-11-02). Sinon, il montre la page de la note ouverte, pendant qu'on la consulte ou la modifie, mise à jour à chaque modification. Sans l'un ni l'autre, il montre un écran d'attente. Une pause fige l'image partagée.
- **Rien d'autre n'est accessible** : ni la bibliothèque, ni la liste des notes, ni une autre note ou page. L'autre ordinateur ne peut ni modifier ni choisir le contenu. Il peut passer en plein écran et régler son propre affichage, sans effet sur le PC d'Ardoise : page entière, pleine largeur, zoom et déplacement dans la page ; un bouton le ramène à la vue choisie par le PC (ajout demandé par l'utilisateur le 2026-11-03, `docs/questions.md` Q8).
- **Lancé à la main** : un bouton « Partager sur le réseau » dans la fenêtre de commande du mode direct et dans l'éditeur. Ardoise affiche l'adresse à taper (`http://<adresse>:<port>`), un QR code, un code de 6 caractères demandé par la page (nouveau code à chaque partage, tentatives limitées) et le nombre d'écrans connectés. « Arrêter le partage » déconnecte tout le monde ; fermer Ardoise aussi.
- **Réseau** : le port n'est ouvert que pendant un partage. Il est réglable dans les réglages d'Ardoise (8765 par défaut). S'il est déjà pris par un autre programme, Ardoise prend de lui-même le premier port libre qui suit, le dit dans le panneau du partage et le retient pour ce PC, pour que l'adresse reste la même d'un partage à l'autre (décision de l'utilisateur du 2026-11-02, `docs/questions.md` Q7). L'autorisation du pare-feu suit le programme, pas le port : changer de port ne la redemande pas. Il n'y a rien sur internet ni aucun relais. La première fois, Windows demande l'autorisation du pare-feu, et le guide explique quoi répondre (« réseau privé »). Plusieurs écrans peuvent se connecter à la fois.
- **Fluidité** : sur le réseau local, un trait apparaît sur l'autre écran moins de 150 ms après avoir été tracé, et le mode direct y reste fluide. La page se reconnecte d'elle-même après une coupure.

### 4.11 Hors périmètre de la version 1

- Le cloud Wacom et la collaboration en temps réel d'Inkspace.
- Le compte, le cloud et l'identification Xiaomi (Mi Home) : Ardoise ne s'y connecte pas.
- macOS et Linux (l'architecture ne doit pas les empêcher plus tard).
- Applications mobiles.

## 5. Interface

- Fenêtre principale : barre latérale (classeurs, étiquettes, tablette avec état de connexion et batterie), grille de notes, éditeur plein espace à l'ouverture d'une note.
- Barre d'outils de l'éditeur : outils, couleurs, épaisseur, fond, calques, relecture, export.
- **Panneau de côté à onglets** (ajout demandé par l'utilisateur le 2026-11-11, `docs/questions.md` Q13) : dans l'éditeur et dans la fenêtre de commande du direct, le même rail d'icônes à droite — Calques, Page, Fond, Son, Projection, Aide —, dont le contenu s'adapte à la fenêtre. Un clic sur l'onglet ouvert replie le panneau et la page prend toute la largeur. Des pastilles disent le nombre de calques, un calque masqué, un enregistrement, une projection ou un partage en cours. La sélection s'affiche au-dessus de l'onglet ouvert. Onglet Caractères (éditeur seulement, ajouté le 2026-11-15) : l'alphabet grec, ses variantes, des symboles, exposants et indices, à insérer au curseur du texte tapé ; le bouton « αβγ » de l'outil Texte l'ouvre et revient à l'onglet d'avant.
- Tout est faisable à la souris ; les actions fréquentes ont un raccourci clavier.
- Retour visuel pour toute opération longue (synchro, export vidéo) avec annulation possible.
- Messages d'erreur compréhensibles et actionnables (« Bluetooth désactivé : l'activer dans les paramètres Windows »), jamais un code brut seul.

## 6. Architecture technique

Sources : [protocol.md](docs/research/protocol.md), [xiaomi-blackboard.md](docs/research/xiaomi-blackboard.md), [windows-platform.md](docs/research/windows-platform.md), [media-stack.md](docs/research/media-stack.md), [inkspace-format.md](docs/research/inkspace-format.md), [inkspace-features.md](docs/research/inkspace-features.md).

### 6.1 Découpage du code

```
crates/
  ardoise-proto     protocole des tablettes Wacom et de la tablette Xiaomi, sans aucune entrée/sortie :
                    messages, enregistrement, décodage des pages stockées et des paquets du mode direct
  ardoise-device    gestion de la tablette : connexion, synchro, mode direct, journal de diagnostic ;
                    dépend d'un « transport » abstrait
  ardoise-ble       transport Bluetooth LE Windows
  ardoise-sim       tablette simulée + rejeu de captures (même interface que ardoise-ble)
  ardoise-ink       modèle de trait et géométrie (contour à épaisseur variable selon la pression) ;
                    compilé aussi en WebAssembly pour l'interface
  ardoise-core      notes, format .ardoise, bibliothèque, réglages, opérations (découpe, assemblage,
                    rotation, annuler/rétablir)
  ardoise-render    rendu image (tiny-skia), fonds, modèles, textures ; export PNG/JPG/SVG/PDF
  ardoise-media     relecture image par image, MP4/GIF/WebP/WebM, capture micro, encodage audio
  ardoise-inkspace  import des notes Inkspace
  ardoise-hwr       reconnaissance d'écriture (P2)
  ardoise-mcp       serveur MCP : outils et invites pour un assistant (§4.9)
  ardoise-share     partage de la feuille sur le réseau local : petit serveur HTTP en lecture seule
                    (code, flux d'évènements) (§4.10)
  ardoise-revise    ordres de retouche appliqués aux traits d'une note, sans aucune entrée/sortie ;
                    repérage des lignes écrites (§4.9)
app/
  src-tauri/        ardoise.exe : commandes, fenêtres, options en ligne de commande
                    (--self-test, --diagnostic, --import-inkspace, --mcp…)
  ui/               interface Svelte 5 + TypeScript + Vite
xtask/              cargo xtask check | release | golden
testdata/           données de test publiables (synthétiques ou anonymisées)
testdata/private/   copies de notes personnelles pour les tests locaux — ignoré par git, jamais publié
```

### 6.2 Choix techniques

| Sujet | Choix | Raison |
|---|---|---|
| Protocole | Réécriture « en salle blanche » à partir de `protocol.md` et de nos propres captures, pas une traduction ligne à ligne du code de Tuhi. | Code propre en Rust et licence maîtrisée. Tuhi reste cité comme source. |
| Bluetooth | `btleplug`, caché derrière notre propre interface de transport. Plan B : appels WinRT directs (crate `windows`, `GattSession.MaintainConnection`) si la connexion ne tient pas pendant l'appui sur le bouton. | Pas d'appairage Windows ni de droits admin nécessaires ; btleplug ne règle pas `MaintainConnection`. |
| Unités internes | Unité de la tablette : 10 µm. Slate Large : 29 700 × 21 600 ; Slate A5 : 21 600 × 14 800. Pression normalisée de 0 à 1 (tablette : 0 à 2047). Temps en ms par point. | Aucune perte de précision ; conversions seulement à l'affichage et à l'export. |
| Un seul dessin des traits | Le contour de chaque trait est calculé par `ardoise-ink`, en natif pour les exports et en WebAssembly pour l'écran. | L'écran, le PNG, le SVG, le PDF et la vidéo montrent exactement la même chose. |
| Rust → interface | `Channel` Tauri avec envoi groupé à chaque image (pas un évènement par point). | Débit du mode direct (un point toutes les 5 ms). |
| Fenêtres | Écrans listés par `available_monitors` (coordonnées physiques) ; fenêtres créées depuis des commandes asynchrones. | Projecteur en bureau étendu ; évite un blocage connu de Tauri sous Windows. |
| Exécutable | CRT lié statiquement ; interface embarquée dans l'exe ; dossier de données WebView2 fixé explicitement dans `%LOCALAPPDATA%\Ardoise\webview`. | Fonctionne sur un PC vierge ; aucun cache dans Nextcloud. |
| Réseau | Aucun port en écoute, sauf pendant un partage sur le réseau local lancé à la main (§4.10) : serveur HTTP en lecture seule, arrêté avec le partage. Seule connexion sortante : téléchargement d'OpenH264 sur demande. | Une alerte du pare-feu demande des droits admin : seul le partage en a besoin, sur un PC personnel dont l'utilisateur est administrateur (décision de l'utilisateur, 2026-11-02). |
| Vidéo MP4 | Par défaut : Media Foundation de Windows (`IMFSinkWriter` via la crate `windows`) qui produit à la fois le H.264, l'AAC et le fichier MP4, avec accélération matérielle si disponible. Secours si Media Foundation manque : H.264 par OpenH264 2.6.0 chargé à l'exécution (`openh264` + `libloading`), téléchargé chez Cisco (empreinte SHA-256 vérifiée), multiplexé par `shiguredo_mp4`, son en Opus (lisible dans les navigateurs et VLC, pas dans le Lecteur multimédia de Windows). | Rien à télécharger dans le cas courant. Pour le secours, conditions de Cisco : téléchargement par l'utilisateur, désactivable et supprimable, mention « OpenH264 Video Codec provided by Cisco Systems, Inc. », licence affichée. |
| Vidéo WebM | AV1 par `rav1e` + `webm` (son Opus). | libvpx impossible à compiler ici. AV1 est lent sans assembleur : `nasm` portable sera nécessaire sur la machine de compilation (pas chez l'utilisateur). |
| GIF / WebP | `gif` + quantification des couleurs ; `webp-animation`. | `gifski` exclu (licence AGPL). |
| Micro | `cpal` (WASAPI, liste et choix du micro) + `rubato` (rééchantillonnage) ; Opus par `ropus` (Rust pur). | Pas de droits admin. Si Windows bloque le micro pour les applications de bureau, on reçoit du silence : le détecter et expliquer le réglage à changer. |
| Écriture (P2) | `InkRecognizerContainer` de Windows (fonctionne hors application du Store). | Français présent sur ce PC ; anglais seulement si le module d'écriture anglais est installé dans Windows. |

### 6.3 Import Inkspace

- Les notes sont dans la base LevelDB `LocalState\WacomCloudDb\_` ; les traits sont en protobuf de style WILL 2.0 ; 1 unité de page Inkspace = 25 unités tablette (0,25 mm).
- **Ne jamais lire la clé `profile` de `LocalState\db`** : elle contient un jeton d'accès et l'adresse e-mail. Aucune donnée de `db\` n'est nécessaire.
- Inkspace ne garde pas la pression mais l'épaisseur tracée : la pression est **estimée** à partir de l'épaisseur. Le minutage est reconstruit (début du trait + fréquence d'échantillonnage) ; pour les notes qui n'en ont pas, il est **synthétisé**, et la note est marquée comme telle.
- L'import ne modifie rien chez Inkspace ; il travaille sur une copie du dossier.

### 6.4 Risques identifiés

| Risque | Parade |
|---|---|
| Aucune capture réelle de Slate dans Tuhi : le décodage des pages n'est vérifié que sur des données Intuos Pro. | Point de contrôle H1 le plus tôt possible ; outil de diagnostic qui enregistre tout. |
| Le PC du travail peut bloquer un exe non signé (Smart App Control, AppLocker) sans possibilité de passer outre. | À vérifier dès H1 avec un exe minimal. |
| Stratégie d'entreprise bloquant le Bluetooth ou le dongle. | Idem. |
| Exe lancé depuis Nextcloud : verrouillé pendant l'exécution, la mise à jour par synchro échoue. | Documenter : mettre à jour l'exe quand il est fermé sur tous les PC. |
| Protocole de la Xiaomi appris par des captures de Mi Home, sans documentation : une mise à jour de son micrologiciel peut le changer. | Journal de diagnostic ; trames inconnues ignorées et consignées ; jamais de commande non observée ; tablette simulée et captures rejouées. |
| Bibliothèques vidéo jeunes (`shiguredo_mp4`, `webm`, `ropus`). | Isolées dans `ardoise-media` ; solutions de repli listées dans media-stack.md. |

## 7. Qualité et tests

- Chaque module a des tests unitaires ; `cargo test --workspace` et `cargo clippy --workspace -- -D warnings` doivent passer à la fin de chaque étape.
- **Simulateur de tablette** : implémente le protocole côté tablette, rejoue des captures réelles, permet de tester synchro et mode direct sans le matériel.
- **Images de référence** : le rendu de notes de test est comparé à des images de référence (tolérance chiffrée).
- Import Inkspace vérifié en comparant le rendu de chaque note importée à l'aperçu PNG enregistré par Inkspace.
- Tests de bout en bout de l'interface pour les parcours principaux.
- Tests sur matériel réel : listés dans `docs/hardware-tests.md`, exécutés par l'utilisateur avec l'outil de test guidé (§4.8).

## 8. Performances

- Démarrage en moins de 2 s ; bibliothèque de 1 000 notes fluide (miniatures en cache local).
- Mode direct sans saccade à 60 images/s ou plus.
- Export MP4 1080p d'une relecture de 2 min en moins de 2 min sur un portable récent. Le WebM (AV1) peut être nettement plus lent : la durée estimée est affichée avant de lancer l'export.
- Exécutable de moins de 40 Mo (hors encodeur OpenH264 téléchargé). La limite était de 30 Mo ; l'utilisateur l'a portée à 40 Mo le 2026-11-13 pour les polices du texte et les équations (`docs/questions.md` Q20).

## 9. Licence et vie privée

- Licence du projet : **GPL-3.0-or-later**. Elle est compatible avec Tuhi (GPL-2.0-or-later), avec `cpal` (Apache-2.0, incompatible avec la GPL v2 seule), avec `webm` (MPL-2.0) et avec `imagequant` (GPL-3.0+).
- Interdit : toute dépendance AGPL ou incompatible avec la GPL v3 (ex. `gifski`, `fdk-aac`). Vérification automatique des licences avant la publication.
- OpenH264 n'est jamais distribué avec l'application : chaque utilisateur le télécharge chez Cisco.
- Fichier `THIRD-PARTY-NOTICES` et écran « À propos » listant les composants et leurs licences ; Tuhi y est crédité.
- **Vie privée** : les notes personnelles (y compris celles d'Inkspace) ne sont jamais ajoutées au dépôt git ni publiées ; les tests qui en ont besoin les lisent dans `testdata/private/`, ignoré par git.
