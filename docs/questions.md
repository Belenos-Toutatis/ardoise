# Questions ouvertes

Points à trancher avec l'utilisateur. Chaque question indique ce qui est fait en attendant.

## Q1 — Installer la cible WebAssembly de Rust ? (jalon M2, pour M3) — **tranchée**

SPEC §6.2 prévoit que le calcul du contour des traits (`ardoise-ink`) soit compilé en WebAssembly pour l'affichage à l'écran, ce qui demande la cible `wasm32-unknown-unknown` sur le PC de développement (rien chez l'utilisateur final).

**Décision de l'utilisateur (2026-10-24)** : installation autorisée pour M3. La cible est installée et `cargo build -p ardoise-ink --target wasm32-unknown-unknown` réussit sans modification du code. La commande `note_outlines` (contours calculés par l'application) reste disponible ; M3 choisira l'usage à l'écran.

## Q2 — Le dossier caché `.ardoise/` est-il synchronisé par Nextcloud ? (relecture de M2) — **tranchée**

Le client Nextcloud ne synchronise pas les dossiers cachés (nom commençant par un point) avec ses réglages par défaut ; or ce dossier contient l'enregistrement de la tablette partagé par les PC, les journaux de diagnostic et la corbeille.

**Décision de l'utilisateur (2026-10-24)** : le dossier s'appelle désormais `_ardoise/` (non caché, synchronisé sans réglage). SPEC §3.2 et §4.8 sont mis à jour. Une bibliothèque qui a encore `.ardoise/` est migrée automatiquement au démarrage d'Ardoise et à l'ouverture de la bibliothèque (renommage, ou fusion sans rien écraser si `_ardoise/` existe déjà).

## Q3 — Multiplexeur MP4 du secours OpenH264 : `shiguredo_mp4` au lieu de `muxide` ? (jalon M6) — **tranchée**

SPEC §6.2 (ligne « Vidéo MP4 ») prévoit que le MP4 du secours OpenH264 soit « multiplexé par `muxide` ». À l'essai, `muxide` 0.5.0 ne convient pas :
- le délai de démarrage du son Opus y est figé à 312 échantillons ;
- il n'écrit pas la liste d'édition qui fait finir le son exactement avec la narration ;
- la dernière image reprend la durée de l'image précédente ;
- il garde toutes les données en mémoire jusqu'à la fin.

`shiguredo_mp4` 2026.5.0 (Apache-2.0, sans dépendance) fait tout cela et écrit les données au fil de l'eau.

**En attendant** : le secours utilise `shiguredo_mp4`. Le test de fin de M6 relit le fichier produit avec un lecteur indépendant (`mp4parse`, celui de Firefox), et Media Foundation le lit aussi.

**Décision de l'utilisateur (2026-10-24)** : `shiguredo_mp4` est retenu ; SPEC §6.2 est mis à jour (ligne « Vidéo MP4 » et risque des bibliothèques vidéo jeunes).

## Q4 — Afficher la feuille sur un autre ordinateur du réseau local ? (2026-11-02) — **tranchée**

L'utilisateur demande qu'un autre ordinateur du même réseau puisse afficher la feuille en direct, ou la feuille consultée. SPEC §6.2 interdisait tout port en écoute, parce que l'alerte du pare-feu de Windows demande des droits d'administrateur.

**Décision de l'utilisateur (2026-11-02)** : c'est autorisé.
- Le partage tourne sur un ordinateur personnel dont l'utilisateur est administrateur.
- Le réseau de son établissement laisse déjà un appareil afficher son écran sur le PC du bureau.
- L'autre ordinateur n'affiche jamais la bibliothèque, seulement la feuille du mode direct ou la feuille consultée ou modifiée ; c'est toujours le PC d'Ardoise qui choisit.
- Les protections proposées sont retenues : partage lancé à la main, lecture seule, code d'accès, arrêt à la fermeture.

SPEC §4.10 est ajouté, la ligne « Réseau » du §6.2 est mise à jour, et le jalon M11 est ajouté à ROADMAP.md.

## Q5 — Ajouter `ardoise-share` à la liste des crates de SPEC §6.1 ? (jalon M11) — **tranchée**

Le serveur du partage sur le réseau local (§4.10) est une nouvelle bibliothèque, `crates/ardoise-share`, indépendante de Tauri pour être testée sous Linux avec un vrai client TCP (`docs/design/lan-share.md`). SPEC §6.1 ne la cite pas, et SPEC.md ne se modifie pas sans l'accord de l'utilisateur.

**En attendant** : la crate existe, son rôle est écrit en tête de son `lib.rs` et dans `docs/design/lan-share.md`. Ligne proposée pour §6.1 : `ardoise-share     partage de la feuille sur le réseau local : petit serveur HTTP en lecture seule (code, flux d'évènements)`.

**Décision de l'utilisateur (2026-11-02)** : accord ; la ligne proposée est ajoutée à SPEC §6.1.

## Q6 — Montrer sur l'autre écran les annotations écrites par-dessus la présentation ? (jalon M11, 2026-11-02) — **tranchée**

La relecture de M11 a relevé que les annotations écrites au stylet, au doigt ou à la souris sur la fenêtre de présentation (rouges, jaunes sur le tableau noir, temporaires, jamais enregistrées dans la note) restaient sur le PC : le partage ne montrait que l'écriture de la tablette et la vue (zoom, déplacement, tableau noir, pointeur laser).

**Décision de l'utilisateur (2026-11-02)** : les montrer aussi sur l'autre écran, pour qu'il affiche exactement ce que montre le vidéoprojecteur. SPEC §4.10 et ROADMAP M11 sont mis à jour.

## Q7 — Que faire quand le port du partage est déjà pris ? (jalon M11, 2026-11-02) — **tranchée**

Sur le PC de l'utilisateur, le port 8765 était pris par un autre programme (l'aide Python d'un serveur MCP pour
LibreOffice, qui démarre avec Claude Desktop) : le partage refusait de démarrer et renvoyait vers `ardoise.toml`.

**Décision de l'utilisateur (2026-11-02)** : les deux propositions.
- Si le port est pris, Ardoise essaie les ports suivants et prend le premier libre ; le panneau du partage le dit, et le
  port trouvé est retenu pour ce PC (section de la machine dans `ardoise.toml`), pour que l'adresse reste la même.
- Un réglage « Port du partage » dans les réglages d'Ardoise, pour choisir un port sans modifier `ardoise.toml` à la main.

SPEC §4.10 (ligne « Réseau ») est mis à jour.

## Q8 — Laisser l'autre écran régler son affichage ? (jalon M11, 2026-11-03) — **tranchée**

Premier essai du partage par l'utilisateur, sur deux ordinateurs de son réseau à la maison (2026-11-03) : il fonctionne.
Mais sur l'ordinateur qui reçoit l'image, on ne peut rien faire, alors qu'il serait utile de mieux voir la page.

**Décision de l'utilisateur (2026-11-03)** : l'autre écran a des options d'affichage pour lui seul :
- page entière et pleine largeur ;
- zoom sur un endroit, et déplacement dans la page quand elle n'est pas affichée en entier.

Ces réglages ne changent rien sur le PC d'Ardoise, ni le contenu partagé : c'est toujours le PC qui choisit ce qui est
montré. Pendant le mode direct, l'autre écran suit la vue de la présentation tant qu'on n'y touche pas, et un bouton l'y
ramène. SPEC §4.10 est mis à jour.

## Q9 — Reprendre le direct sur une feuille, et retoucher pendant le direct (jalon M12, 2026-11-04) — **tranchée**

L'utilisateur demande de pouvoir reprendre le mode direct sur une feuille existante après une interruption, et de sélectionner quelque chose pendant le direct pour le supprimer ou changer sa couleur, sans passer par l'éditeur.

**Décisions de l'utilisateur (2026-11-04)** :
- On sélectionne dans la **fenêtre de commande seulement** : rien de la sélection n'apparaît au vidéoprojecteur, seul le résultat.
- La reprise écrit dans la **même note**, dont l'état d'origine reste récupérable.
- On reprend **une feuille** (depuis le menu d'une note ou l'éditeur), pas un cours entier.
- **Ctrl+Z** annule la suppression, le changement de couleur et l'effacement de la page, pas l'écriture de la tablette.

**Choix par défaut, à contester si besoin** (ils ne changent pas la demande) :
- La page suivante, après une feuille reprise, crée une note neuve.
- Si la feuille n'est pas tenue comme la tablette (portrait ou paysage), le direct suit la feuille pour cette session : la note n'est jamais tournée, et le bouton pour tourner est désactivé sur cette page.
- Si la feuille n'a pas le format de la tablette, l'écriture est mise à l'échelle pour tenir entière dans la feuille, centrée et sans déformation.
- Si la feuille a changé ailleurs pendant le direct, une nouvelle note est créée dans le même classeur, et Ardoise le dit.
- Le vidéoprojecteur et les écrans du partage montrent le fond de la feuille reprise (modèle, texture, image ou page de PDF), et jamais ses calques masqués.
- Déplacer une sélection reste réservé à l'éditeur.
- Une pastille de couleur, quand une sélection existe, ne change que la sélection : la couleur du stylet ne change pas (dans l'éditeur, elle change aussi).
- Une note reprise qui n'a pas encore d'original garde son état d'avant la reprise, même vierge.

SPEC §4.2 est mis à jour et le jalon M12 est ajouté à ROADMAP.md. Conception : `docs/design/tablet-live-classroom.md`, « M12 ».

## Q10 — L'assistant retouche une copie d'une note (jalon M13, 2026-11-06) — **tranchée**

L'utilisateur demande que l'IA puisse récupérer les documents et les améliorer sur une copie, sans perdre l'original : améliorer les tracés, mettre des parties en couleur, améliorer l'écriture, corriger les fautes. Le pilotage du mode direct ne l'intéresse pas davantage. Un essai sur quatre de ses notes (`p.95 n°21`, `p.99 n°32`, `p.114 n°14`, `fiche incident`) l'a convaincu.

**Décisions de l'utilisateur :**
- Écriture : niveau 1 (l'écriture de la note, mieux rangée). Pas de police de remplacement, pas d'écriture recomposée.
- Une lettre recopiée prend sa place dans le temps, ou les traits suivants se décalent.
- S'il n'y a pas de lettre à recopier, la fabriquer à partir de formes semblables dans les lettres existantes.
- Jamais de lettre prise dans une autre note : il confie parfois son calepin à un élève.

**Choix par défaut, à contester si besoin :**
- Avec une narration, rien ne se décale dans le temps (l'écriture et la voix se décaleraient) : la lettre est tracée plus vite.
- Les fautes sont listées et validées avant d'être corrigées ; ce qui ne peut pas être corrigé proprement est marqué en couleur.
- La copie s'appelle « Titre (propre) », dans le même classeur, avec la même date de création : elle se range à côté de l'original.
- Un aperçu ne demande aucune écriture ; `preview_revision` n'est pourtant proposé qu'avec les outils d'écriture (absent en `--read-only`).
- `straighten_shapes` crée désormais une copie au lieu de modifier la note et d'en mettre l'ancienne version à la corbeille.
- La copie garde la narration de l'original.
- `split_note` ne réécrit plus la note d'origine : découper une note ordinaire donne deux notes neuves, et l'original reste entier. Sinon, une IA pouvait retirer un mot de l'original en le découpant, puis en jetant le morceau. Découper dans l'éditeur, à la main, ne change pas.
- Les ordres de retouche portent la version de la note qu'ils visent : si la note a changé depuis l'aperçu, ils sont refusés.

SPEC §4.9 et §6.1 sont mis à jour et le jalon M13 est ajouté à ROADMAP.md. Conception : `docs/design/revision.md`.

## Q11 — Corriger pendant le direct, sur son propre calque (jalon M14, 2026-11-11) — **tranchée**

En classe, l'utilisateur confie la tablette à un élève qui écrit son exercice, projeté en direct par le partage sur le réseau. Il demande de pouvoir corriger en même temps sur son ordinateur (Surface Pro 9), avec son stylet et dans une autre couleur. Aujourd'hui la fenêtre de commande sait seulement sélectionner, supprimer et recolorer, et la sélection prend les traits de tous les calques.

**Décisions de l'utilisateur (2026-11-11)**, à partir d'une maquette qu'il a validée :
- Ce que l'enseignant écrit est enregistré dans la note, sur un calque à part (par exemple « Correction »), pas mêlé à l'écriture de l'élève ni temporaire.
- L'ordinateur agit sur le **calque choisi** : écrire, modifier, gommer, sélectionner. La tablette écrit toujours sur **son** calque. Pour modifier ce qu'a fait l'élève, on choisit son calque.
- Zone Calques : un clic sur la ligne choisit le calque (plus de bouton rond) ; un œil, barré quand le calque est masqué, remplace la case « Afficher » ; une icône crayon après le nom le renomme ; une icône de tablette marque le calque où écrit la tablette.
- Export : pour les formats qui le permettent, choisir entre calques séparés et fusionnés.
- Confirmé ensuite (2026-11-11), sur trois propositions : la sélection ne prend que le calque choisi, dans l'éditeur aussi, pour que la règle soit la même partout ; au début du mode direct, l'ordinateur est sur le calque de la tablette, et l'enseignant ajoute son calque quand il en a besoin ; à l'export, le SVG garde les calques séparés par défaut et le PDF fusionnés, comme aujourd'hui.

**Choix par défaut, à contester si besoin** (proposés avec la maquette, sans objection) :
- « Ajouter un calque » crée un calque en haut et le choisit pour l'ordinateur ; la tablette reste sur le sien. On envoie la tablette sur un autre calque avec l'icône de tablette pâle qui apparaît au survol de sa ligne. Le bouton de la tablette, réglé sur « nouveau calque », crée un calque et y envoie la tablette, l'ordinateur restant où il est. Le bouton « Nouveau calque » de la barre d'outils du direct est remplacé par la zone.
- Monter, descendre et fusionner avec le calque du dessous restent, sur la ligne choisie seulement.
- Un avertissement apparaît si la tablette écrit sur un calque masqué (rien ne serait projeté ni partagé), ou si le calque choisi est masqué.
- Le style de l'ordinateur est séparé de celui de la tablette : rouge par défaut, encre et épaisseur au choix, retenus d'une séance à l'autre.
- Le bout gomme du stylet efface des traits entiers du calque choisi. Ctrl+Z annule les actions de l'ordinateur (traits, gomme, retouches, effacement de la page), jamais l'écriture de la tablette.
- Avec l'outil Stylo, le stylet et la souris écrivent, le doigt déplace et zoome la zone projetée, comme aujourd'hui.
- À la relecture, les traits de l'ordinateur apparaissent à l'heure où ils ont été écrits, mêlés à ceux de l'élève.
- Les annotations temporaires de la fenêtre de présentation ne changent pas.
- Export : le dernier choix est retenu. Les calques PDF de même nom ne font qu'un seul interrupteur pour toutes les pages d'un export de plusieurs notes. Un calque masqué n'est jamais exporté, même en séparé : il peut contenir les réponses. L'export par l'assistant (`export_note`) ne change pas.

SPEC §4.2, §4.4 et §4.6 sont mis à jour et le jalon M14 est ajouté à ROADMAP.md.

## Q12 — Régler « Redresser les formes » (jalon M15, 2026-11-11) — **tranchée**

L'utilisateur demande un réglage de la sensibilité de la détection des formes. Aujourd'hui les seuils sont fixes (`crates/ardoise-ink/src/shapes.rs`) : une droite ou une flèche d'au moins 1 cm, une forme fermée d'au moins 1,3 cm, un écart limité à la forme idéale, et un alignement automatique à 4° de l'horizontale ou de la verticale, et à 10 % d'un cercle ou d'un carré.

**Décisions de l'utilisateur (2026-11-11)**, à partir d'une maquette qu'il a validée (`target/maquettes/maquette-redresser.html`, hors de git) :
- Trois réglages : la tolérance, la taille minimale et l'alignement automatique.
- Le réglage est à côté du bouton « Redresser les formes » : un petit bouton à droite du bouton (icône de réglage) ouvre un panneau.
- Le panneau doit pouvoir se voir en entier : s'il manque de place, il défile à la molette ou au doigt.

**Choix par défaut, proposés avec le texte du SPEC et acceptés** (« Oui, lance-le ») :
- Tolérance sur cinq crans, de « stricte » à « souple » ; le cran du milieu, « normale », est le réglage d'aujourd'hui. Taille minimale de 5 à 25 mm (10 mm aujourd'hui) pour une droite ou une flèche, une forme fermée demandant 3 mm de plus ; un avertissement sous 10 mm, car des lettres peuvent alors être redressées. Alignement : une case pour rendre horizontal ou vertical ce qui l'est presque, jusqu'à 1 à 10° (4°), une case pour faire un cercle ou un carré de ce qui est presque rond ou carré, à moins de 2 à 20 % (10 %).
- « Valeurs par défaut » remet exactement les réglages d'aujourd'hui, et le redressement donne alors les mêmes résultats qu'avant.
- Pendant que le panneau est ouvert et qu'il y a une sélection, la page montre en pointillés ce qui serait redressé, et le panneau dit combien de formes sont reconnues. « Redresser » applique ; Ctrl+Z annule comme aujourd'hui. Échap ferme le panneau sans redresser ; les valeurs choisies restent.
- Le panneau ne dépasse jamais le bas de la fenêtre : s'il manque de place, il défile, et ses boutons restent visibles en bas.
- Les valeurs sont retenues dans les réglages d'Ardoise (`ardoise.toml`, section `[shapes]`) : les mêmes pour toutes les notes, et sur chaque PC qui utilise cette copie. Une valeur hors des limites est ramenée dans les limites.
- Le bouton « Redresser les formes » du bloc Sélection et la touche F redressent avec les mêmes valeurs.
- L'assistant (`straighten_shapes`) redresse avec les mêmes valeurs ; on peut lui en donner d'autres pour un appel, et sa réponse dit les valeurs utilisées.
- Les protections de l'écriture restent, quel que soit le réglage : un petit ovale debout (un O, un 0) de moins de 2,5 cm n'est jamais redressé.

SPEC §4.4 est mis à jour et le jalon M15 est ajouté à ROADMAP.md.

## Q13 — Le panneau de côté à onglets, et trois fonctions qu'il fait apparaître (jalons M16 et M17, 2026-11-11) — **tranchée**

L'utilisateur trouve que la barre latérale droite pourrait être modernisée, « avec des petits onglets comme dans Photoshop ». Une première maquette (`target/maquettes/maquette-barre-laterale.html`, hors de git) proposait un rail d'icônes différent pour l'éditeur et pour la fenêtre de commande du direct.

**Décisions de l'utilisateur (2026-11-11)** :
- Des changements à la première maquette : les deux fenêtres doivent partager les mêmes onglets. Aide, Son et Projection aussi dans l'éditeur, Page aussi en mode direct ; « je ne vois pas ce qui empêche les boutons d'être dans les deux modes ».
- Enregistrer le son aussi pendant qu'il dessine sur l'écran tactile de sa Surface, pas seulement avec la tablette Wacom.
- La maquette mise à jour (le même rail dans les deux fenêtres : Calques, Page, Fond, Son, Projection, Aide) lui convient.

**Découpage et choix par défaut, proposés avec le texte du SPEC et acceptés** (« Oui, lance-le ») :
- Deux jalons : M16 range dans le rail tout ce qui existe déjà ; M17 ajoute les trois fonctions nouvelles (papier et fond pendant le direct, projection de l'éditeur, son pendant qu'on écrit dans l'éditeur). Jusqu'à M17, ce qui n'existe pas encore n'apparaît pas.
- L'onglet ouvert et l'état replié sont retenus pour chaque fenêtre, sur chaque PC. Le direct s'ouvre sur Calques.
- Le partage sur le réseau passe dans l'onglet Projection, dans les deux fenêtres ; le bouton « Partager sur le réseau » de la barre d'outils de l'éditeur disparaît, un point bleu sur l'icône Projection dit qu'un partage (ou une projection) est en cours.
- « Revenir à l'original » passe dans l'onglet Page de l'éditeur.
- L'onglet Aide montre les vrais raccourcis de la fenêtre, tirés de l'application elle-même (une seule liste pour l'aide et pour les touches), en français et en anglais.
- Papier et fond en direct : le changement vaut pour la page en cours ; une nouvelle page garde le papier de la précédente, pas l'image de fond ; tout est enregistré dans la note ; on revient en arrière en rechoisissant l'ancien réglage, pas avec Ctrl+Z (réservé à l'écriture de l'ordinateur).
- Projection de l'éditeur : la page telle qu'elle est dans l'éditeur (papier, fond, calques visibles), mise à jour à chaque trait, avec le zoom et « Page entière » / « Largeur » ; le tableau noir et le pointeur laser restent propres au direct ; elle s'arrête avec son bouton ou quand on quitte l'éditeur.
- Son pendant qu'on écrit dans l'éditeur : pendant l'enregistrement, les traits écrits dans l'éditeur (stylet, souris ou doigt) prennent l'heure du son et se rejouent avec lui, après les traits déjà présents. Une note n'a qu'un seul son, comme aujourd'hui : en enregistrer un autre demande d'abord si l'on remplace le premier.

SPEC §4.2, §4.4, §4.5 et §5 sont mis à jour ; les jalons M16 et M17 sont ajoutés à ROADMAP.md.

## Q14 — Une seconde tablette : la Xiaomi Mijia « petit tableau noir, version mémoire » (2026-11-12) — **tranchée**

L'utilisateur possède aussi une tablette Xiaomi 13,5 pouces Bluetooth (米家液晶小黑板 存储版, modèle Mi Home `jiqid.sxb.v1`) et voudrait qu'Ardoise récupère ses pages et fasse du direct avec elle. SPEC.md ne prévoit que la Bamboo Slate, et le protocole de cette tablette n'est documenté nulle part.

**En attendant** : une étude de faisabilité, acceptée par l'utilisateur le 2026-11-12 (« Oui, lance-la »), sans rien changer à l'application ni à SPEC.md. Ses résultats sont dans `docs/research/xiaomi-blackboard.md` ; l'outil de relevé est `cargo run -p ardoise-ble --example survey`. Premiers relevés sur la vraie tablette : elle se laisse connecter depuis le PC sans identification Mi Home et envoie des messages en clair sur un canal à part ; ses commandes restent à apprendre, par une capture de ce que Mi Home lui envoie depuis le téléphone Android de l'utilisateur. Aucune commande devinée n'est écrite sur la tablette.

**Résultat de l'étude (2026-11-12)** : c'est faisable, pour les deux demandes.
- La tablette obéit à ses propres commandes, en clair, sans identification auprès de Xiaomi : elle reste liée à Mi Home, et Ardoise n'a besoin ni du compte Xiaomi ni d'un enregistrement.
- Le mode direct a été démarré depuis le PC : 3 176 points reçus pendant que l'utilisateur écrivait, et le tracé reconstitué correspond à ce qu'il a écrit (confirmé par lui).
- Les pages enregistrées se téléchargent une par une, de la plus ancienne à la plus récente, puis s'effacent une par une ; une page a le même format que le direct. Vu dans une capture de Mi Home ; pas encore rejoué depuis le PC.
- Les neuf pages que la tablette contenait ont été importées par Mi Home pendant la capture (qui les a effacées de la tablette, comme il le fait toujours) ; leurs données brutes sont gardées dans `testdata/private/xiaomi/pages/`.

**Proposition, acceptée par l'utilisateur le 2026-11-12** (« Oui, ajoute-la ») ; SPEC §1, §2, §3.2, §4.1, §4.2, §4.8, §4.11 et §6 sont mis à jour et le jalon M18 est ajouté à ROADMAP.md :
- *Ajouter la tablette* : « Ajouter une tablette » trouve aussi la Xiaomi quand elle est allumée et que Mi Home est fermé. Pas d'appui long ni d'enregistrement. Ardoise retient les deux tablettes et se connecte à celle qui est allumée.
- *Récupérer les pages* : comme pour la Bamboo, à la connexion ou à la demande ; chaque page devient une note datée du moment où elle a été enregistrée sur la tablette ; même option « effacer de la tablette après import réussi ».
- *Mode direct* : comme pour la Bamboo (outil, couleur, texture, pression, autre écran, partage, retouches).
- *Informations* : batterie, mémoire libre, nombre de pages ; mise à l'heure à chaque connexion.
- *Les neuf pages déjà récupérées* deviennent des notes de la bibliothèque, par un import fait une fois.
- *Limites à écrire dans le guide* : la tablette ne parle qu'à une application à la fois (fermer Mi Home, ou couper le Bluetooth du téléphone) ; les pages vont à l'application qui les importe la première ; la tablette ne donne pas l'heure de chaque point, donc la relecture et la vidéo d'une page rejouent les traits à vitesse régulière ; la page fait environ 20 × 27 cm, en hauteur.
- *Tests* : une tablette Xiaomi simulée dans `ardoise-sim` et les captures rejouées, comme pour la Bamboo ; essais réels dans `docs/hardware-tests.md`.

**Précision ajoutée en écrivant le SPEC, confirmée par l'utilisateur le 2026-11-12** (« Oui, d'accord ») : la tablette ne donne que sa page la plus ancienne, donc lire la suivante oblige à effacer la première. Ardoise efface chaque page après l'écriture vérifiée de sa note, comme Mi Home ; si l'option « effacer de la tablette après import réussi » est désactivée, les pages de cette tablette ne sont importées qu'à la demande, après l'avoir dit.

**Reste à mesurer avant ou pendant M18** : le téléchargement et l'effacement d'une page d'essai depuis le PC ; ce qu'envoie le bouton d'effacement de l'écran (pour savoir si le direct doit passer à une nouvelle page) ; l'unité exacte des coordonnées, à la règle.

## Q15 — Trois choix faits en construisant la tablette Xiaomi (jalon M18, 2026-11-13) — **tranchée le 2026-11-13**

En construisant M18, trois comportements ont dû être fixés que le SPEC ne dit pas. Ils sont dans le code, les guides et les tests ; le SPEC n'est pas modifié tant que l'utilisateur ne les a pas confirmés.

1. **Reprendre une feuille en direct** (SPEC §4.2) : une feuille de la Bamboo Slate se reprend avec la Bamboo Slate, une page de la Xiaomi avec la Xiaomi. Dans l'autre sens Ardoise refuse (« Cette feuille ne peut pas être continuée avec cette tablette… ») et n'écrit rien sur la note. Raison : les deux tablettes n'ont pas la même surface (29,7 × 21,6 cm et 20,5 × 27,2 cm) ; avant ce choix, l'écriture de l'autre tablette était rétrécie (à environ 80 % ou 92 %) et parfois tournée d'un quart de tour pour tenir dans la feuille. Autre possibilité, non retenue : placer l'écriture à sa taille réelle depuis le coin de la feuille et refuser seulement quand elle déborderait.
2. **Un direct reste sur sa tablette** : si la liaison se perd, Ardoise attend la tablette avec laquelle le direct a commencé et ignore l'autre ; pour continuer avec l'autre, on termine le direct et on le relance. Pendant un direct, on ne peut pas ajouter la Xiaomi ; pendant un direct qui attend la Xiaomi, on ne peut pas enregistrer la Bamboo Slate. Raison : une page du direct a les dimensions de sa tablette.
3. **Synchroniser avec « effacer de la tablette après import réussi » désactivé** (SPEC §4.1 : « Ardoise n'importe les pages de cette tablette qu'à la demande, après avoir dit qu'elles seront effacées ») : la demande ne vaut que si elle est confirmée pendant que la Xiaomi est la tablette connectée. « Synchroniser maintenant » cliqué alors qu'elle n'est pas connectée n'importe donc pas ses pages plus tard, quand elle se connecte : le panneau dit alors combien de pages attendent, et le bouton passe par la confirmation. Raison : sans cela, un clic destiné à la Bamboo Slate pouvait effacer les pages de la Xiaomi sans avertissement.

**Décision (2026-11-13)** : l'utilisateur confirme les trois choix, après une seconde explication avec des exemples (la première n'était pas claire). SPEC §4.2 (points 1 et 2) et §4.1 (point 3) mis à jour avec son accord.

## Q16 — Xiaomi : ce que les premiers essais sur la vraie tablette ont montré (2026-11-13) — **ouverte**

Premiers essais de l'utilisateur avec la vraie tablette, puis mesures faites avec lui devant la tablette (`docs/research/xiaomi-blackboard.md` §6). Le téléchargement et l'effacement depuis le PC fonctionnent. Trois comportements de la tablette, absents des captures de Mi Home, changent ce qu'Ardoise doit faire.

**Mesuré.**

1. La page d'un écran **pas encore effacé** est décrite en 12 octets au lieu de 8 (Ardoise la refusait : « échec d'importation » à chaque fois ; corrigé). Le troisième nombre est l'heure du précédent enregistrement du même écran.
2. **La tablette retire d'elle-même une telle page dès qu'elle est téléchargée**, sans attendre l'ordre d'effacement. C'est le cas courant : on écrit, on enregistre, on synchronise sans avoir effacé l'écran.
3. Enregistrer de nouveau un écran non effacé remplace sa page par une page qui contient tout l'écran.
4. Le bouton d'effacement, pendant le direct, envoie `11 01 0c` (Ardoise passe à une nouvelle page ; corrigé). Il peut aussi faire **envoyer toute la page** par la tablette sur le canal du tracé, ou la faire **disparaître** : une page enregistrée avant le direct et pas encore récupérée a été perdue quand l'écran a été effacé pendant le direct (deux fois).
5. La tablette ne reste pas en mode direct après une coupure de la liaison.

**À faire dans Ardoise** (dans le sens du SPEC, sans le modifier).

- a. Ne jamais laisser tomber les octets d'une page que la tablette a retirée : si la note ne peut pas être écrite ou vérifiée, ou si le transfert est douteux, garder une copie de secours et la reprendre à la synchronisation suivante. Aujourd'hui ces cas supposent que la page est restée dans la tablette, ce qui est faux pour ces pages.
- b. Pendant le direct, ne pas tracer une page que la tablette renvoie à l'effacement (elle arrive par gros paquets, que le stylet ne produit jamais).
- c. Avant de lancer un direct, récupérer les pages de la tablette quand la synchronisation automatique et l'effacement après import sont activés.

**À décider par l'utilisateur.**

- d. **Tranché le 2026-11-13 : demander d'abord de les importer.** Quand « Synchroniser automatiquement » ou « Effacer de la tablette après import » est désactivé et que la tablette contient des pages, Ardoise ne lance pas le direct : elle demande d'abord de les importer (elles seront effacées de la tablette), puis lance le direct. SPEC §4.2 mis à jour avec l'accord de l'utilisateur.
- e. **Tranché le 2026-11-13 : mettre à jour la première note.** Quand un écran est enregistré une seconde fois sans avoir été effacé, la nouvelle page contient l'ancienne, et la tablette donne l'heure de la version précédente. Ardoise met à jour la note de cette version si elle n'a pas été modifiée depuis son import (titre, mots-clés et classeur mis à part) et si la nouvelle page la contient en entier ; sinon elle ajoute une note. SPEC §4.1 mis à jour avec l'accord de l'utilisateur.

**Pas encore mesuré** : une page dont le téléchargement est coupé en route est-elle retirée quand même ; un transfert s'arrête-t-il quand la liaison se ferme ; un appui sur le bouton d'enregistrement avec un écran vide ; ce que devient la page d'un écran non effacé quand on éteint la tablette ; l'unité (une règle).

**Fait le 2026-11-13, à vérifier sur la vraie tablette (H8, « C quater »)** : a (copies de secours dans `_ardoise\rescued-pages`, ou sur le PC ; transferts douteux gardés à part, jamais transformés en note), b (ce que la tablette pousse pendant le direct est mis de côté), c et d (le direct récupère les pages d'abord, ou ne démarre pas : code `blackboardPagesFirst` ; la fenêtre qui pose la question reste à faire dans l'interface, `docs/design/blackboard.md` §9.5 dit quoi appeler), e (mise à jour de la note). Pour ce qui n'est pas mesuré, Ardoise prend le parti qui ne peut pas perdre de page : une page au transfert coupé est copiée à part, et le simulateur suppose le cas défavorable (une page enregistrée avant le direct et pas récupérée est perdue à l'effacement). Conception : `docs/design/blackboard.md` §9.

## Q17 — Panneau « Tablette » à onglets et positions de la Xiaomi (2026-11-13) — **tranchée le 2026-11-13**

Retour de l'utilisateur après ses premiers essais : le panneau de la tablette est trop long, il faut le faire défiler pour trouver une fonction ou une information ; et, la Xiaomi connectée, les dessins de « Position de la tablette » sont ceux de la Bamboo.

**Décision** (maquette `target/maquettes/maquette-panneau-tablette.html`, validée par « Oui, construis-la ») :

1. Le panneau devient étroit, avec trois onglets en icônes sur un rail, comme le panneau de côté de l'éditeur : **Utiliser** (la tablette connectée, son état, « Mode direct », « Synchroniser », les messages importants), **Réglages** (ceux de la tablette choisie dans une liste, la tablette connectée par défaut), **Tablettes** (les tablettes connues, leurs informations, « Oublier », « Ajouter une tablette »). Une pastille sur l'icône « Utiliser » dit combien de pages attendent.
2. Les réglages sont ceux de la tablette choisie : pour la Bamboo, ses quatre positions avec ses dessins, le rôle de son bouton en direct, son nom, sa mise à l'heure ; pour la Xiaomi, ses quatre positions avec ses propres dessins (corbeille et disquette).
3. **La Xiaomi se tient dans quatre positions** (boutons en bas, en haut, à droite, à gauche), l'utilisateur pouvant la tenir dans n'importe quel sens. Ardoise redresse l'écriture, pour les pages importées comme pour le direct. SPEC §4.1 mis à jour (il disait que cette tablette n'avait pas d'orientation).

## Q18 — SPEC §4.2 : une page de la Xiaomi peut être en largeur (2026-11-13) — **tranchée le 2026-11-13**

Avec les quatre positions (Q17), une page de la Xiaomi est en largeur quand la tablette est tenue boutons à droite ou à gauche. SPEC §4.2 (« Reprendre le direct sur une feuille ») dit encore « une page de la Xiaomi (environ 20 × 27 cm, en hauteur) » : il fallait « en hauteur ou en largeur ». **Décision** : l'utilisateur accepte (« Oui, écris-le ») ; SPEC §4.2 dit maintenant « en hauteur ou en largeur » et que la page doit être dans le même sens que la position réglée, sinon Ardoise refuse.

**Fait le 2026-11-13** (`docs/design/blackboard.md`, « Positions, the Rust side », resuming a sheet) : une page de la Xiaomi, en hauteur ou en largeur, se reprend avec la Xiaomi seulement (jamais avec la Bamboo Slate). L'écriture ajoutée est redressée pour la position choisie au début du direct, comme une page neuve, et non pour celle avec laquelle la page a été faite (sinon, la tablette tenue dans l'autre sens, l'écriture ajoutée serait à l'envers). Si la page n'est pas dans le sens où la tablette est tenue (page en largeur, tablette tenue en hauteur, ou l'inverse), Ardoise refuse, sans rien écrire sur la note, et dit de choisir une position dans le sens de la page (code `sheetBoardPosition`).

## Q19 — Changer la position de la Xiaomi pendant le direct (2026-11-13) — **tranchée le 2026-11-13**

Question de l'utilisateur : « Lorsque j'utilise la tablette Wacom en mode direct, j'ai dans la barre du haut quatre boutons qui me permettent de choisir l'orientation. Ce qui me permet d'ajuster si je me suis trompé si j'ai oublié de régler au départ. Pourquoi je peux pas faire ça avec la Xiaomi ? »

**Décision** (« Oui, construis-les ») : les mêmes quatre boutons dans la barre du haut du direct avec la Xiaomi, avec ses propres dessins (corbeille et disquette) ; un clic tourne la page et tout ce qui y est déjà écrit, et le choix est gardé dans les réglages, comme pour la Bamboo. Deux cas particuliers, traités comme pour la Bamboo : passer d'une position en hauteur à une position en largeur change la forme de la page en même temps que l'encre tourne ; quand le direct a repris une feuille existante, la feuille garde sa forme, donc seules les deux positions de son sens sont proposées (feuille en largeur : boutons à droite ou à gauche, pas en bas ni en haut).

Cela revient sur le choix fait en construisant Q17 : un direct gardait la position de son début, et un changement pendant le direct ne valait que pour le direct suivant (« pas de bascule rapide »).

**Fait le 2026-11-13** (`docs/design/blackboard.md` §10 et §11, « Positions: live mode ») : commande `tablet_set_board_position` (comme `tablet_set_orientation` de la Bamboo : elle n'écrit que `[tablet] board_position`), le direct en cours prend la nouvelle position aussitôt (la page en cours tourne avec son encre, les points qui arrivent ensuite sont redressés pour elle, chacun une seule fois) ; une page déjà terminée garde son sens tant qu'on n'y revient pas, comme avec la Bamboo. Tant que le direct garde une page qui ne tourne pas (une feuille reprise, ou une page écrite sur une image), seules les deux positions de son sens sont proposées, les deux autres sont grisées avec la raison, et refusées (code `boardPositionFixed`) si on les demande quand même, y compris depuis les réglages. La feuille reprise elle-même ne tourne jamais : un demi-tour change seulement le sens de ce qui s'écrit ensuite. À vérifier sur la vraie tablette : `docs/hardware-tests.md`, H8, « C quinquies » 3 et 6.

**SPEC à relire, avec l'accord de l'utilisateur** (SPEC.md n'a pas été modifié) :

- §4.1, tablette Xiaomi : « Comme la Bamboo, elle se tient dans quatre positions, au choix dans ses réglages (boutons en bas, en haut, à droite ou à gauche) : Ardoise redresse l'écriture, pour les pages importées comme pour le direct (demande de l'utilisateur du 2026-11-13, `docs/questions.md` Q17). » Proposition : « Comme la Bamboo, elle se tient dans quatre positions (boutons en bas, en haut, à droite ou à gauche), au choix dans ses réglages ou, pendant le direct, par quatre boutons de la barre du haut : Ardoise redresse l'écriture, pour les pages importées comme pour le direct, et un changement pendant le direct tourne la page en cours avec ce qui y est déjà écrit (demandes de l'utilisateur du 2026-11-13, `docs/questions.md` Q17 et Q19). »
- §4.2, reprendre une feuille : la phrase « Une page de la Xiaomi doit aussi être dans le même sens que la position réglée pour la tablette (…) ; sinon Ardoise refuse de même, et dit de choisir la position qui correspond » reste vraie au départ. Proposition d'ajout juste après : « Pendant ce direct, la feuille garde sa forme : seules les deux positions de son sens sont proposées (Q19). »
- §4.1, limites de la Xiaomi : « la page fait environ 20 × 27 cm, en hauteur » (ancien, d'avant Q17). Proposition : « la page fait environ 20 × 27 cm, en hauteur ou en largeur selon la position ».

**SPEC mis à jour le 2026-11-13** avec l'accord de l'utilisateur (« Oui, écris-les ») : §4.1 (les quatre boutons du direct, la page en hauteur ou en largeur) et §4.2 (la feuille reprise garde sa forme).

## Q20 — Fonctions d'un logiciel de prise de notes, décidées une par une (2026-11-13) — **tranchée le 2026-11-13**

L'utilisateur a demandé ce qu'on pourrait ajouter à Ardoise, puis a tranché chaque proposition. SPEC §4.3, §4.4, §4.6 et §8 mis à jour avec son accord.

**Retenu**

1. **Dupliquer une note** : clic droit sur une carte et barre de sélection ; même classeur, **même date** que l'originale (son choix), titre suivi de « (copie) », pas en favori ; le son (Opus, environ 0,5 Mo par minute) et l'original de la tablette sont copiés. **« Changer la date… »** au clic droit : aujourd'hui, ou une date réglée.
2. **Échap dans l'éditeur**, par étapes : action en cours, puis panneau ou outil ouvert, puis sélection, puis enregistrer et revenir à la bibliothèque ; pas pendant un enregistrement sonore.
3. **Classeur à ordre libre** (à la place des notes de plusieurs pages, son idée) : tri « Ordre du classeur », glisser-déposer entre les cartes ; ordre rangé dans un fichier du classeur ; note qui arrive à la fin ; déposée sur un classeur elle change de classeur, entre deux cartes elle change de place ; chaque classeur a son ordre.
4. **Outils de tracé** : ligne, rectangle, ellipse ; trois boutons à bascule (forme régulière, depuis le centre, aimanter), Maj et Alt au clavier ; **pas de redressement automatique** (« des fois on n'a pas envie que ce soit dressé ») ; la ligne régulière se cale sur l'horizontale, la verticale ou une diagonale ; aimantation selon le modèle de la page ; dans l'éditeur seulement.
5. **Signets**, sous la forme d'un **sommaire du classeur** (« Ce serait utile si ça permettait de chercher dans un classeur entier ») : posés sur la page, trouvés par la recherche, signets du PDF du classeur, absents des exports image et vidéo.
6. **Outil Texte** : deux polices fournies, **Latin Modern** (la police de LaTeX) et **Andika** (sa demande) ; accord donné pour télécharger leurs fichiers sur leurs sites officiels (GUST, SIL) et les inclure.
7. **Outil Équation** en code LaTeX (son idée), rendu en dessin vectoriel gardé dans la note avec son code ; accord donné pour ajouter **MathJax** (Apache 2.0) au projet.
8. **Exporter un classeur en PDF** au clic droit, et **impression** en 1, 2 ou 4 pages par feuille ; les sous-classeurs sont **une option** dans les deux cas (sa précision).
9. **Limite de taille de l'exécutable : 40 Mo** au lieu de 30 (« On passe la limite à 40 mégaoctets »).

**Écarté** : modèles de page (« Les modèles me conviennent très bien comme c'était maintenant »), liens entre notes, recherche dans le texte des PDF de fond, historique des versions, notes de plusieurs pages.

**Corrigé au passage** (défauts qu'il a signalés) : Ctrl+A et Échap dans la bibliothèque où que soit le focus, Maj+clic sur les cases, et le glisser-déposer d'une note vers un classeur, refusé par la fenêtre.

**Points laissés au développeur pour les points 1, 3 et 8 (bibliothèque), à confirmer** (conception : `docs/design/library-order.md`) :

- *Copie d'une note sans titre* : son titre devient « (copie) » (et non « sans titre »), parce que le nom du fichier est fait de la date et du titre et qu'un titre est la seule marque visible qui distingue deux cartes de la même minute. Une copie de copie devient « (copie 2) ».
- *Copie d'une copie retouchée par un assistant* : elle reste une copie retouchée de la même note (le compte rendu des changements décrit son tracé, qui est le même).
- *Annuler après « Dupliquer »* : les copies vont à la corbeille (restaurables), elles ne sont pas détruites.
- *« Aujourd'hui »* dans « Changer la date… » remplit le champ avec la date et l'heure de maintenant ; la date n'est changée qu'au clic sur « Changer la date ».
- *Ordre du classeur* : proposé seulement quand un classeur est affiché ; ailleurs, tri par date (la plus récente d'abord) ; pendant une recherche, l'ordre est montré mais les cartes ne se déplacent pas. Une carte ne se déplace qu'entre les notes de son propre classeur (dans la vue d'un classeur parent, déposer une note d'un sous-classeur à côté d'une note du classeur parent est refusé : pour changer de classeur, on la dépose sur la barre latérale). Fichier `_ardoise-order.json` dans le dossier du classeur.
- *Exporter ou imprimer un classeur avec ses sous-classeurs* : case décochée au départ (le choix « option » de l'utilisateur), absente d'un classeur sans sous-classeur.
- *Impression, notes par feuille* : la découpe en cases est faite par Ardoise (le pilote de l'imprimante ne peut pas le faire pour un travail dessiné par Ardoise) ; la fenêtre de Windows compte les feuilles.

**Points laissés au développeur pour le point 6 (outil Texte), à confirmer** (conception : `docs/design/page-objects.md` §5) :

- *Pas de retour à la ligne automatique* : seule la touche Entrée commence une ligne, le cadre s'élargit avec le texte. Ainsi le texte se place à l'identique sur tous les ordinateurs et dans tous les exports, et redimensionner un cadre l'agrandit ou le rapetisse, comme les traits.
- *Ni crénage ni ligatures* (« fi » reste deux lettres) : c'est ce qui permet au curseur de la saisie de tomber exactement entre les lettres dessinées.
- *Tailles* : Petit 4 mm, Moyen 6 mm (au départ), Grand 9 mm (hauteur du corps de la police). Un texte redimensionné avec la sélection prend une taille quelconque ; un clic sur une taille la lui rend.
- *Polices complètes, non réduites* : les fichiers officiels (1,7 Mo en tout) ; les réduire aux lettres utiles obligerait à les renommer (licences GUST et SIL). Les lettres grecques absentes de Latin Modern viennent d'Andika, qui n'a que celles de la linguistique (α, β, γ, δ, θ, λ, μ, π, ρ, σ, φ, χ, ω, Δ, Ω… mais ni ε, η, ν, τ ni Σ).
- *La gomme n'efface pas un texte* (on le sélectionne et on le supprime) ; après la saisie, le cadre reste sélectionné, pour que les couleurs et les options s'y appliquent tout de suite.
- *« Revenir à l'original » d'une page de la tablette* enlève les textes tapés depuis (la page de la tablette n'en a pas).
- *Recherche* : les textes des calques masqués ne sont pas cherchés, comme l'écriture manuscrite des calques masqués.
- *Partage sur le réseau* : seuls les textes des calques affichés sont envoyés aux écrans.
- *« Effacer la page » pendant le direct sur une feuille reprise* : les textes restent (ils font partie de la feuille, comme son papier et son image).
- *PDF* : le texte est dessiné en contours (identique partout) et doublé d'un texte invisible pour la recherche et le copier-coller ; les caractères hors de l'alphabet latin d'Europe de l'Ouest (grec, symboles) sont dessinés mais pas cherchables.

**Points laissés au développeur pour le point 5 (signets et sommaire du classeur), à confirmer** (conception : `docs/design/page-objects.md` §7, `docs/design/library-order.md` §6) :

- *Un outil, pas une commande* : « Signet » est un outil de la barre (touche `B`), comme « Texte » : on touche la page, on tape. Une commande « Ajouter un signet » qui demanderait ensuite un toucher aurait été le même geste en deux temps.
- *Aucun calque ne masque un signet* : il est posé sur le calque choisi, mais masquer ce calque ne le cache pas, ne le rend pas insélectionnable et ne le retire pas du sommaire (un sommaire qui perd des entrées quand on masque un calque serait faux). Exemple : un signet « Corrigé » posé sur un calque « Corrigé » masqué pour les élèves reste dans le sommaire ; il n'est de toute façon jamais dans les exports.
- *Taille* : le signet a la taille d'un petit texte (lettres de 5 mm) sur la page, pas celle de l'écran : sur une page très réduite il est petit, comme un texte. Il se redimensionne avec la sélection et tourne avec la page.
- *Libellé* : une ligne, 60 caractères au plus (les retours à la ligne deviennent des espaces) ; un libellé vide supprime le signet. Exemple : « Théorème de Pythagore et sa réciproque » tient ; une phrase de deux lignes est coupée à 60 caractères.
- *« Revenir à l'original »* garde les signets de la note (ce n'est pas du tracé), et poser un signet ne crée pas la « première version » ; la page revenue à l'original peut être plus petite : un signet hors de la page n'est plus dessiné mais reste dans le sommaire.
- *Sommaire* : bouton « Sommaire » de la barre du haut quand un classeur est affiché, et entrée de son menu ; l'ordre est celui de l'export du classeur (ordre rangé, sinon la date la plus ancienne d'abord ; sous-classeurs après), quel que soit le tri affiché ; on ne revient pas au sommaire en quittant la note.
- *PDF* : le signet d'un PDF mène à la page, un peu au-dessus de l'endroit du signet (5 mm) ; le PDF d'une seule note a ses signets pour plan, sans signet de note. L'export de plusieurs notes qui n'est pas un classeur (la sélection) n'a pas de plan, comme avant.
- *Mise à jour d'une page de l'ardoise Xiaomi* : un signet posé sur une note de l'ardoise n'empêche plus sa mise à jour (la note reste « non retouchée » : le signet n'est pas du tracé) et est gardé.
- *Panneau de sélection* : un signet sélectionné est compté dans « textes, équations et signets » (un seul compte pour tous les objets de la page, depuis l'arrivée des équations).

**Points laissés au développeur pour le point 7 (outil Équation), à confirmer** (conception : `docs/design/equations.md`) :

- *Échap termine l'équation comme Entrée* (demande de l'utilisateur du 2026-11-14, à la place de « Échap abandonne ») : comme pour un texte, ce qui est écrit est gardé ; un code correct est posé (ou met à jour l'équation rouverte) et reste sélectionné, l'appui suivant désélectionne. Champ vide : rien n'est posé (une équation rouverte puis vidée reste comme elle était, elle n'est pas supprimée). Code incorrect : le panneau reste ouvert avec le code et l'erreur, à chaque appui (l'indication du panneau le dit) ; seul « Annuler » abandonne. Restent à confirmer : *un autre outil abandonne toujours l'équation* (exemple : taper `\vec{F}` puis cliquer sur Stylo perd le code, alors que le cadre de texte est gardé dans ce cas) ; *SPEC §4.4 « Échap dans l'éditeur » dit « annule l'action en cours »*, que le texte et maintenant l'équation lisent « termine la saisie en la gardant » (SPEC non modifiée).
- *Entrée pose l'équation, Maj + Entrée commence une ligne* dans le code (une équation se tape le plus souvent sur une ligne).
- *Couleur* : les pastilles (et « Choisir une autre couleur ») colorent toute l'équation : sélectionnée (seule ou avec des traits et des textes, un pas d'annulation par couleur), ou pendant que son panneau est ouvert (l'aperçu prend la couleur, le curseur reste dans le code ; une équation rouverte change de couleur aussitôt sur la page, un pas d'annulation à part de « Mettre à jour »). Exemple : rouvrir `F = ma`, cliquer Rouge puis Mettre à jour donne deux `Ctrl + Z` (le code, puis la couleur).
- *Taille* : les trois tailles du texte (4, 6 et 9 mm, la hauteur d'une lettre comme pour un texte de cette taille), Moyen au départ ; redimensionner avec la sélection donne une taille quelconque, un clic sur une taille la rend.
- *Style « display » toujours* : fractions en grand, limites au-dessus et en dessous ; pas de style « en ligne ».
- *Paquets TeX* : amsmath, mhchem (`\ce`, `\pu`), textmacros, gensymb (`\celsius`, `\ohm`, `\micro`), cancel, boldsymbol, upgreek, newcommand. Pas de couleur dans une équation (`\color` n'existe pas : l'équation a une seule couleur, celle des pastilles, confirmé par l'utilisateur le 2026-11-14 : « pouvoir sélectionner la couleur de toute l'équation sur la note »), pas de numéros d'équation (`\tag` refusé, avec un message), pas de liens ni de caractères Unicode arbitraires.
- *Caractères* : lettres latines (accents compris, en droit, gras et italique), grec, symboles et flèches mathématiques ; les autres écritures (cyrillique, hébreu, arabe, grec accentué…) ne sont pas fournies, le panneau dit quel caractère manque. Les ajouter grossirait l'exécutable (de l'ordre de 0,1 à 0,4 Mo compressés par écriture, supposé d'après la taille des fichiers).
- *Messages d'erreur* : ceux de MathJax, en anglais (« Missing close brace »), précédés de « Code LaTeX incorrect : ».
- *PDF* : l'équation est dessinée en contours, sans texte invisible (son code LaTeX n'est pas cherchable dans le PDF) ; dans le SVG, le code est le titre du tracé.
- *Recherche* : le code LaTeX d'une équation est cherché comme un texte tapé (« H2O » trouve `\ce{2H2 + O2 -> 2H2O}`), calques affichés seulement ; l'assistant le lit.
- *Panneau* : posé à côté de l'endroit touché (en dessous s'il y a la place, sinon au-dessus) ; l'aperçu est dessiné sur la couleur du papier de la note.
- *Raccourci* : la touche `M` (« maths »).

## Q21 — Trois confirmations et un Ctrl+Z (2026-11-14) — **tranchée le 2026-11-14**

L'utilisateur a demandé, en utilisant l'éditeur et la bibliothèque, trois choses. SPEC §4.4 (Échap dans l'éditeur ; Équation) a été mis à jour le 2026-11-14 avec son accord (« Tu as mon accord pour le cahier des charges ») ; les deux autres sont des précisions de comportement.

1. **Équation en cours d'écriture** : « Changer d'outil abandonne une équation en cours d'écriture : fais un message demandant confirmation. » Décision du développeur, à confirmer : le message est posé chaque fois qu'une action fermerait le panneau alors que son champ contient un code qui n'est pas sur la page (nouvelle équation avec du code, ou équation de la page dont le code a changé) : un autre outil, annuler/rétablir, la relecture, la découpe, une autre page, **Bibliothèque**, `Ctrl + W`, la fenêtre, l'export, l'impression, la vidéo et la copie de l'image. Il dit « L'équation en cours n'est pas posée. » et propose **Poser** (seulement pour un code correct), **Abandonner** et **Continuer l'écriture** (`Échap`). Rien n'est demandé pour un champ vide ou inchangé. `Entrée`, `Échap` et **Annuler** dans le panneau ne changent pas (`Échap` pose un code correct, comme pour un texte). Conception : `docs/design/equations.md` §4.
2. **Échap dans l'éditeur** : « Échap dans l'éditeur enregistre sans poser la question : pose la question. » Le dernier pas d'`Échap` fait désormais ce que fait le bouton **Bibliothèque** : la même fenêtre (**Enregistrer et revenir** / **Revenir sans enregistrer** / **Rester**) quand il y a des modifications, un retour immédiat sinon ; pendant la question, `Échap` répond **Rester** ; rien pendant un enregistrement sonore. **SPEC §4.4** dit « sinon enregistre et revient à la bibliothèque, sauf pendant un enregistrement sonore » : phrase de remplacement proposée dans le compte rendu de la session (« sinon revient à la bibliothèque comme le bouton « Bibliothèque » : avec des modifications non enregistrées il pose la même question (enregistrer et revenir, revenir sans enregistrer, rester), sans modification il revient aussitôt ; rien pendant un enregistrement sonore »). Conception : `docs/design/interface.md`, « Escape in the editor, in steps ».
3. **Annuler un rangement de cartes** : « Pas d'« Annuler » après un rangement de cartes dans un classeur : instaure le Ctrl Z avec un message infobulle d'information du type le truc bidule a été annulé. » `Ctrl + Z` et le bouton **Annuler** remettent l'ordre précédent et disent ce qui a été annulé ; **toute** annulation de la bibliothèque (corbeille, copie, date, rotation, suppression d'un classeur) dit désormais de la même façon ce qu'elle a annulé. Choix du développeur, à confirmer : plusieurs rangements s'annulent un par un (50 au plus), les répétitions d'une touche maintenue n'en font qu'un, la liste est vidée quand on quitte le classeur ou change le tri, et l'annulation est **refusée** (avec une phrase) quand l'ordre du classeur a changé depuis : jamais d'écrasement d'un ordre plus récent. Pas de « rétablir » (la bibliothèque n'en a pas). Conception : `docs/design/interface.md`, « Undoing in the library », et `docs/design/library-order.md` §2.

## Q22 — L'outil Sélection : rectangle, puis lasso (2026-11-14) — **tranchée le 2026-11-14, SPEC mise à jour le 2026-11-15**

**SPEC mise à jour avec l'accord de l'utilisateur (2026-11-15, « Oui, écris-les »)** : §4.4 (Sélection au rectangle ou au lasso, dernière façon retenue, commune à l'éditeur et au direct) et §4.2 (même outil dans le direct, on le quitte par Stylo). Le même accord couvre deux autres phrases, sans question ouverte : §5, l'onglet **Caractères** du panneau de côté (la palette grecque, d'abord en surimpression, y est passée à la demande de l'utilisateur le 2026-11-15) ; §4.3, l'**annulation d'un déplacement** vers un autre classeur ou d'un dépôt sur Favoris ou sur une étiquette (demande du 2026-11-15).

Demande de l'utilisateur : « Lorsqu'on clique sur le bouton sélection, cela fait l'outil de sélection rectangulaire, et si on reclique dessus, cela fait l'outil actuel de sélection au lasso. Et cela forme un cycle. » **SPEC §4.4** parle du lasso de l'outil Sélection : la phrase à adapter est donnée dans le compte rendu (la SPEC n'est pas modifiée sans l'accord de l'utilisateur).

Décisions du développeur, à confirmer :

- *Le cycle* : un clic sur **Sélection** depuis un autre outil donne la façon retenue (le **rectangle** la première fois ; glisser d'un coin à l'autre ; cadre en pointillés comme le lasso) ; un clic pendant que c'est l'outil passe au **lasso**, le suivant revient au rectangle, et ainsi de suite. La touche `V` fait de même, **un tour par appui** (une touche maintenue ne fait pas tourner). Le bouton dit laquelle des deux est active : libellé et infobulle « Sélection : rectangle » / « Sélection : lasso » (nom accessible compris ; `aria-pressed` veut toujours dire « cet outil est actif »), icône dessinée différente, et la ligne d'aide de l'outil (« Rectangle : … Un nouveau clic sur le bouton (ou V) : lasso »).
- *Revenir à Sélection depuis un autre outil* : d'abord le **rectangle** (premier avis du développeur, pour suivre les mots de l'utilisateur), puis, **réponse de l'utilisateur du 2026-11-15** : « Si je reviens à la sélection depuis un autre outil, il faudrait que ça redonne le dernier mode de sélection utilisé. » La façon est donc **retenue** : le rectangle la toute première fois, ensuite la dernière utilisée. Décision du développeur, à confirmer : **un seul réglage pour l'éditeur et le mode direct** (« la même manière »), gardé **sur cet ordinateur** dans le stockage du navigateur (clé `ardoise.select.way`, comme « Dessiner au doigt » et l'onglet du panneau de côté), donc d'une ouverture d'Ardoise à l'autre, jamais dans la note ; les deux fenêtres se suivent. Le bouton montre, tant qu'un autre outil est actif, la façon qu'un clic donnera.
- *« Dans le rectangle »* : la **règle du lasso**, à l'identique (c'est la même fonction, appelée sur les quatre coins) : un trait quand la moitié au moins de ses échantillons est dedans, un texte, une équation ou un signet quand le milieu de sa boîte est dedans, sur le calque choisi ; les deux façons prennent donc les mêmes éléments pour la même zone. `Maj` ajoute, `Ctrl` retire (même sur le cadre de la sélection), un clic prend le texte ou le trait dessous, un clic sur la page vide désélectionne, un glissement commencé dans le cadre de la sélection la déplace ou la redimensionne comme avant.
- *Le bouton du stylet* : trace toujours un **lasso**, quel que soit le réglage de l'outil (c'est documenté ainsi, il marche avec n'importe quel outil, et un contour à main levée est le geste naturel du stylet).
- *Ce qui ne change pas* : le clic droit qui sélectionne, `Ctrl + A`, la zone de découpe (volet « Découper ») et le recadrage à la main ; rien de ce choix n'est projeté, rejoué ni exporté, et l'annulation n'y touche pas.
- *Mode direct* (**réponse de l'utilisateur du 2026-11-15** : « En mode direct, je veux la même manière de sélectionner que pour le mode normal. Donc passage de la sélection rectangle au lasso. Si je reviens à partir d'un autre outil, que ce soit le mode de sélection précédent. ») : l'outil **Sélection** de la fenêtre de commande fait le même cycle (clic sur le bouton pendant qu'il est actif, ou `V`), avec la même règle pour ce qui est pris (`pickStrokes`, donc `selectInLasso`), `Maj` et `Ctrl` comme avant, et la façon retenue. **Conséquence, voulue par la demande** : un second appui sur Sélection ne quitte plus l'outil. On le quitte en **choisissant Stylo** (bouton ou `P`, qui bascule toujours) ; `Échap` enlève la sélection sans quitter l'outil et, sans sélection, demande de terminer le direct (inchangé). Le rectangle suit le chemin du lasso (le contour fermé de ses quatre coins passe par le même dessin de `LiveRenderer`) : il n'est jamais dans la présentation, le partage ni le flux, et le rendu du direct n'a pas changé. Le bouton du stylet n'a pas de rôle particulier dans le direct (rien à conserver). *Bouton plus court* (même réponse, point 3) : le libellé visible reste « Sélection » (« Select »), l'icône dit la façon, le nom complet (« Sélection : rectangle » / « Sélection : lasso ») reste l'infobulle et le nom accessible.

## Q23 — Les actions sur les notes dans le menu de la carte, plus de barre au-dessus (2026-11-15) — **SPEC mise à jour le 2026-11-15, essayée par l'utilisateur le 2026-11-15**

**Essai à la main (2026-11-15)** : l'utilisateur a essayé la version de Program et répond « C'est bon, tout fonctionne » ; les décisions ci-dessous sont gardées telles quelles.

Demande de l'utilisateur, mot pour mot : « Tout ce qui est dans les boutons en haut devrait être en fait dans le menu contextuel et ne devrait même pas apparaître en haut du coup. » (la barre « Sélection : 1 » avec **Déplacer vers…**, **Étiquettes…**, **Exporter…**, **Imprimer…**, **Assembler…**, **Dupliquer**, **Tourner**, **Mettre en favoris**, **Mettre à la corbeille**, **Désélectionner** et ses deux lignes d'aide.)

Décisions du développeur, à confirmer (conception : `docs/design/interface.md`, « The card's menu is where the actions on notes are ») :

- *Sur quoi le menu agit* : sur une carte **de la sélection**, sur **toute la sélection** (clic droit, bouton **⋯**, touche Menu ou `Maj + F10`, appui long) ; sur une carte **qui n'en fait pas partie**, sur **cette note seule**, sans changer la sélection (c'est ce que faisait déjà le menu de la carte). Exemple : trois notes sélectionnées, clic droit sur une quatrième : « Mettre à la corbeille » met la quatrième seule à la corbeille ; les trois restent sélectionnées.
- *Une note ou plusieurs* : avec plusieurs notes, le menu s'ouvre sur « 3 notes sélectionnées » (texte, pas une entrée) et laisse de côté **Renommer**, **Changer la date…** et **Reprendre en mode direct** (une seule note ; avant, ce dernier était grisé quand plusieurs notes étaient sélectionnées) ; **Assembler…** n'apparaît qu'à partir de deux notes (avant : grisé avec une infobulle). Exemple : une note sélectionnée, son menu a 12 entrées avec **Désélectionner** ; trois notes, 11 entrées.
- *Ordre* : ouvrir (Renommer, Reprendre en mode direct) · ranger (Déplacer vers…, Étiquettes…, favoris, Changer la date…) · produire (Exporter…, Imprimer…, Assembler…, Dupliquer, Tourner à gauche, Tourner à droite) · Désélectionner · Mettre à la corbeille (en rouge, en dernier).
- *Tourner* : deux entrées directes, **Tourner à gauche** et **Tourner à droite** (avant : un bouton qui ouvrait un petit panneau avec les deux choix et une phrase d'explication ; la phrase n'est plus à l'écran, le guide la dit).
- *Déplacer vers…* et *Étiquettes…* ouvrent chacun **leur fenêtre** (la liste des classeurs ; la saisie d'étiquettes, les étiquettes des notes et les étiquettes existantes avec leur couleur), puisqu'un menu ne peut pas contenir un champ de saisie. Elles remplacent les panneaux de la barre. Exemple : **Déplacer vers…**, un clic sur « Classe », la fenêtre se ferme et le message « 2 notes déplacées dans « Classe ». » propose **Annuler**.
- *Désélectionner* est une entrée du menu dès qu'une sélection existe, **même sur le menu d'une carte qui n'en fait pas partie** (il vide alors la sélection d'ailleurs) ; `Échap` reste.
- *Ce qui reste au-dessus des cartes* : le nombre de notes sélectionnées, discret, à côté du titre de la vue (« 3 notes sélectionnées »), lu poliment par un lecteur d'écran. Aucun bouton. Les deux lignes d'aide (Ctrl + clic…, glisser par la poignée) quittent l'écran : les guides les disent déjà ; l'infobulle de la poignée dit toujours ce qu'elle fait.
- *Le bouton **⋯*** d'une carte ouvre maintenant le même menu en fenêtre (comme le clic droit, sous le bouton), au lieu d'une liste accrochée à la carte : il ne sort plus de la fenêtre et défile quand celle-ci est petite.
- *Touches inchangées* : `Suppr`, `Ctrl + A`, `Échap`, `Ctrl + P`, `Alt + flèches`, `F2`.

**SPEC mise à jour avec l'accord de l'utilisateur (2026-11-15, « Oui, écris-la »)** : §4.3, la ligne « Sélection multiple » dit maintenant que toutes les actions sur les notes sont dans le menu contextuel d'une carte, sur quoi il agit, et qu'aucune barre de boutons ne reste au-dessus des cartes. Les décisions de détail ci-dessus (deux entrées pour tourner, les fenêtres de **Déplacer vers…** et d'**Étiquettes…**, **Désélectionner** sur une carte hors sélection, le bouton **⋯**) restent à confirmer par l'essai à la main de l'utilisateur.

## Q24 — Une vue « Non classées » dans la barre latérale (2026-11-15) — **essayée par l'utilisateur le 2026-11-15**

**Essai à la main (2026-11-15)** : « C'est bon, tout fonctionne » ; les décisions ci-dessous sont gardées telles quelles.

Demande de l'utilisateur, mot pour mot : « Il n'y a pas d'endroit où cliquer pour afficher que les notes non classées? Je suggère, dans la barre latérale gauche, juste en dessous de favori, de faire un emplacement Non classés. »

Décisions du développeur, à confirmer :

- *Nom* : « Non classées » (accordé avec « notes », comme l'étiquette « Non classée » des cartes) ; en anglais « Not in a binder », le texte des cartes.
- *Ce qu'elle montre* : les notes à la racine de la bibliothèque, dans aucun classeur, avec leur nombre ; tri par date ou par titre comme **Favoris** (pas d'ordre de classeur).
- *Dépôt* : des cartes déposées sur **Non classées** sortent de leur classeur, comme sur **Toutes les notes** ; c'est un déplacement ordinaire, annulable par `Ctrl + Z` ou **Annuler**. Exemple : la carte « Cours d'optique » de « Classe » glissée sur **Non classées** n'est plus dans « Classe », et `Ctrl + Z` l'y remet.
- *Clic droit* : **Afficher**, **Tout sélectionner**, comme **Favoris**.

**SPEC** : §4.3 ne parle pas de cette vue ; une phrase est à proposer à l'utilisateur.

## Q25 — Un classeur et des étiquettes ensemble (2026-11-15) — **tranchée le 2026-11-15, essayée par l'utilisateur le 2026-11-15**

**Essai à la main (2026-11-15)** : l'utilisateur a essayé la version de Program et répond « C'est bon, tout fonctionne » ; les décisions ci-dessous sont gardées telles quelles.

Demande de l'utilisateur, mot pour mot : « Je clique sur un classeur et une étiquette, je ne devrais avoir que les notes du classeur avec cette étiquette. C'est un comportement supplémentaire que je souhaite. voir avec plusieurs étiquettes. »

Choix de l'utilisateur (2026-11-15) :

- *Plusieurs étiquettes* : **toutes** (une note doit porter chacune des étiquettes choisies ; chaque étiquette ajoutée resserre la liste), et non « au moins une ».
- *Changer de classeur* : **les étiquettes restent** ; on retire une étiquette par un nouveau clic dans la barre latérale ou par sa croix à côté du titre, toutes d'un coup par **Retirer toutes les étiquettes**.

Décisions du développeur, à confirmer : le clic sur l'étiquette d'une carte, et **Afficher** du clic droit d'une étiquette, l'ajoutent au filtre (ils ne la retirent jamais ; le clic droit offre **Retirer du filtre** quand elle y est) ; depuis la corbeille, une étiquette ramène à **Toutes les notes** ; le nombre affiché à côté de chaque étiquette de la barre latérale reste celui de toute la bibliothèque ; avec un filtre d'étiquettes, l'ordre d'un classeur ne se change pas par glisser-déposer (comme pendant une recherche) ; le filtre n'est pas gardé d'une ouverture d'Ardoise à l'autre.

**SPEC** : §4.3 dit « recherche par titre et étiquettes » ; une phrase sur le filtre combiné est à proposer à l'utilisateur.

## Q26 — Déposer une note dans un sous-classeur caché (2026-11-15) — **faite et essayée par l'utilisateur le 2026-11-15**

**Essai à la main (2026-11-15)** : l'utilisateur a essayé la version de Program et répond « C'est bon, tout fonctionne » ; les décisions ci-dessous sont gardées telles quelles.

Demande de l'utilisateur, mot pour mot : « Lorsque je clique et que je glisse une note vers un classeur, si je reste dessus, il faudrait que les sous-classeurs se déplient. pour que je puisse déposer dans un sous-classeur. »

Décisions du développeur, à confirmer : le classeur se déplie après 0,7 s d'arrêt au-dessus de lui (un passage plus court ne déplie rien) ; il reste déplié après le dépôt, ou si le glisser s'arrête ailleurs ; seul le nom du classeur réagit, pas sa petite flèche.

**SPEC** : rien ne le dit ; une phrase est à proposer à l'utilisateur s'il veut l'y voir.

## Q27 — Une page de la Bamboo Slate qu'Ardoise ne sait pas lire jusqu'au bout (2026-11-25) — **tranchée le 2026-11-25, à essayer**

Constat : une page que le décodeur refuse restait sur la tablette et, comme celle-ci ne donne que sa page la plus ancienne, cachait toutes les suivantes (vérifié au simulateur : trois pages, la première illisible, quatre synchronisations de suite n'importent rien). Le message montré (« la bibliothèque ne peut pas être lue ou modifiée ») était faux. Le transfert étant contrôlé (CRC), les octets sont bien ceux de la tablette : une page illisible est très probablement un cas que notre décodeur ne connaît pas encore (un tel cas a été corrigé le 2026-11-24), et ses octets ne doivent jamais être perdus.

Choix de l'utilisateur (2026-11-25) : « **A, note partielle** ». La page devient une note avec les traits lus avant le problème et un avertissement ; tous les octets de la tablette sont dans la note (`original.bin`) ; elle est vide si rien n'est lisible. La page n'est effacée de la tablette qu'après l'écriture vérifiée, si l'option est cochée, et la synchronisation continue. « Revenir à l'original » relit ces octets : la page entière revient une fois le décodeur corrigé. La tablette Xiaomi n'est pas concernée.

Options écartées :

- *B, copie de secours* : les octets bruts gardés à part dans un dossier, sans note (comme les pages de secours de la Xiaomi).
- *C, message seul* : la page reste sur la tablette, avec un message juste.

Décisions du développeur, à confirmer :

- *Rien n'est deviné après le problème* : la lecture s'arrête au premier paquet incompréhensible, même si un trait lisible le suit peut-être (rien dans le format ne permet de retrouver le paquet suivant à coup sûr).
- *Message de fin de synchronisation* : il nomme les notes à vérifier (cinq au plus, puis leur nombre). Il ne dit pas « a échoué », et n'apparaît qu'une fois, dans le résultat de la dernière synchronisation, sans couleur d'erreur. Une vraie erreur passe avant lui, comme une page douteuse de la Xiaomi ; il est alors dit à la fin de la synchronisation suivante de la Bamboo. Si une page finie entre-temps est reçue aussitôt, ou si cette synchronisation-là ne peut pas commencer, il est redit. Il ne promet pas que les pages suivantes sont arrivées : elles ne viennent que si l'effacement après import est activé.
- *Avertissement de l'éditeur* : un message en haut, que l'on ferme pour cette ouverture de la note. Quand cette version d'Ardoise lit la page en entier, il le dit et renvoie à **Revenir à l'original**. Ardoise ne remplace jamais l'encre de lui-même, pour ne pas toucher aux modifications faites depuis. Pas de pastille sur la carte.
- *L'avertissement suit les données de la tablette* : une copie ou une version retouchée par l'assistant, qui gardent ces données, le gardent ; la nouvelle note d'une découpe, une fusion ou « Enregistrer comme copie » ne l'ont pas. Il suit aussi `Ctrl + Z`, et ne part du fichier qu'à l'enregistrement de la page entière.
- *Transfert arrêté trop tôt* : le contrôle (CRC) est calculé par la tablette sur ce qu'elle a envoyé, il ne dit donc rien de ce qui manque. Une page reçue plus courte qu'annoncée **et** illisible est redemandée une fois ; si elle est encore incomplète, elle n'est ni enregistrée ni effacée, et le message le dit (« elle reste sur la tablette »). Elle bloque alors les suivantes, comme avant, mais en faire une note partielle et l'effacer perdrait le reste. Une page plus courte mais lisible est aussi redemandée une fois (elle a pu être coupée entre deux points), puis acceptée telle qu'elle arrive. Les deux tailles sont dans le journal.
- *Page annoncée sans aucun octet* : rien ne manque ; une note vide, sans avertissement.
- *Test guidé* : son étape de synchronisation échoue toujours quand une page ne se lit pas entièrement, mais la page devient une note et ne bloque plus.
- *Brouillon et découpe* : le brouillon d'une note lue en partie retient si la page entière était revenue ; une découpe enregistre d'abord la note quand l'avertissement n'est plus celui du fichier.
- *« Revenir à l'original »* : le panneau et le message disent quand il ne rend que ce qu'Ardoise sait lire, ou une page vide.
- *« Enregistrer comme copie »* : comme pour toute note de la tablette, la copie n'a pas les données de la tablette. Elles restent dans la note d'origine ; si son fichier a disparu du disque, il faut le reprendre dans la corbeille d'Ardoise (ou dans celle de Nextcloud, ou de Windows, selon ce qui l'a effacé), sinon dans le journal de diagnostic de la synchronisation, qui contient aussi ces octets. Les mettre dans la copie demanderait qu'Ardoise les garde en mémoire pendant l'édition : non fait.
- *Lecture par une version plus ancienne* : elle garde l'avertissement sans le montrer ; « Revenir à l'original » y reste refusé (« original illisible ») pour cette note.

**SPEC** : §4.1 le dit depuis le 2026-11-25, avec l'accord de l'utilisateur (« Oui, écris-la »).

## Q28 — Audit complet du 2026-11-26 : ce qui restait à décider — **tranchée le 2026-11-26, à essayer**

Un audit de tout le code (douze relectures, une par partie) et de l'affichage (dans le navigateur, avec les maquettes) a relevé une soixantaine de défauts ; ils sont corrigés, chacun avec son test quand il se laisse tester (branche `audit-2026-11`). Quatre points demandaient une décision de l'utilisateur :

- **Partage derrière le proxy de l'école.** Les limites « par adresse » du partage (cinq codes faux bloquent l'adresse cinq minutes ; huit jetons par adresse, le neuvième chasse le plus ancien) valent pour toute l'école quand tous les navigateurs passent par le même proxy (e2guardian) : un élève qui tape cinq codes faux bloque aussi le projecteur, et le neuvième écran peut déconnecter le premier. Compter par poste demanderait de se fier à l'en-tête `X-Forwarded-For`, qu'un navigateur peut falsifier. À choisir : laisser (et le dire dans le guide), se fier à l'en-tête quand la requête vient d'un proxy, ou relever les limites.
- **« Synchroniser » sans tablette connectée, avec les deux tablettes connues.** Si la Xiaomi se connecte la première, la demande est abandonnée sans rien dire, et rien n'est importé quand la Bamboo arrive ensuite (Q15 dit seulement que cette demande n'importe pas les pages de la Xiaomi). À choisir : garder la demande pour la Bamboo, ou dire à l'écran qu'elle est abandonnée.
- **Encodeur vidéo de Windows qui tombe en panne en cours d'export.** Le secours OpenH264 n'est essayé qu'à la création du fichier ; une panne pendant l'encodage (connue avec certains pilotes graphiques) donne le message « choisissez un autre emplacement », qui n'a rien à voir. Non reproduit sur ce PC. À choisir : un message juste qui propose OpenH264 ou le WebM, et peut-être un nouvel essai automatique en logiciel.
- **Échec de l'export automatique après une synchronisation.** Il est maintenant écrit dans `_ardoise/diagnostics/autoexport.log` (avant : nulle part, l'exe n'ayant pas de console), mais rien ne le dit à l'écran. L'afficher demande un avertissement de plus dans l'état de la tablette.

Choix de l'utilisateur (2026-11-26), mis en œuvre le même jour :

- *Partage derrière le proxy* : « compter par poste, en lisant l'adresse que le proxy transmet dans la requête », en sachant qu'un élève outillé peut la falsifier. Les codes faux et les jetons se comptent par poste quand le proxy nomme le poste (dernière entrée de `X-Forwarded-For`, sinon `Forwarded`). Filet ajouté par le développeur, à confirmer : chaque adresse de connexion garde une limite plus large (40 codes faux en 5 minutes, 128 jetons). **À vérifier à l'école** (`docs/hardware-tests.md`, H4, partie B bis) : le filtre e2guardian ne nomme les postes que si son option `addforwardedfor` est activée, ce qui n'est pas son réglage par défaut ; sinon rien ne change, et le journal du partage le dit. Non traité : la limite de 4 écrans et de 8 connexions reste par adresse de connexion, donc commune à toute l'école derrière le proxy.
- *« Synchroniser » sans tablette connectée* : « garder la demande ». Elle attend la Bamboo Slate et s'exécute à sa connexion, même si la Xiaomi se connecte avant ou si un direct a lieu entre-temps ; le panneau le dit. Elle n'importe toujours pas les pages de la Xiaomi (Q15). Elle disparaît si l'utilisateur l'annule ou si la Bamboo est oubliée ; avec la seule Xiaomi connue, rien ne change.
- *Encodeur vidéo* : « corriger le message ». Une panne de l'encodeur de Windows pendant l'encodage a sa propre phrase, qui propose OpenH264 ou le WebM. Complément du développeur, à confirmer : pour que le conseil soit vrai, après une telle panne les exports MP4 suivants de la même session passent par OpenH264 s'il est installé (avant, Ardoise ne l'utilisait que si l'encodeur de Windows ne démarrait pas du tout). Rien n'est relancé tout seul.
- *Échec de l'export automatique* : « l'afficher dans le panneau de la tablette à la fin de la synchronisation, comme un avertissement ». Fait, pour la Bamboo et la Xiaomi : le nombre de notes, le fichier ou le dossier concerné et la raison donnée par Windows, sans couleur d'erreur ; une vraie erreur s'affiche avant lui. Le journal `_ardoise/diagnostics/autoexport.log` reste écrit.

Décisions du développeur prises pendant les corrections, à confirmer :

- *Durée d'un enregistrement sonore* : il s'arrête de lui-même juste avant 4 heures (la limite que la lecture accepte), est enregistré comme avec « Arrêter et enregistrer », et Ardoise le dit. Avant, un son plus long était écrit dans la note puis refusé à la lecture.
- *Un titre qui ressemble à une copie en conflit* : « Incident (conflit entre élèves 2026-11-03) » donne un fichier « Incident [conflit entre élèves 2026-11-03] », pour ne plus être pris pour une copie de Nextcloud. Le titre affiché ne change pas ; un fichier déjà nommé à l'ancienne ne change de nom que si la note est retitrée ou redatée.
- *Double clic sur l'étoile* : les deux clics comptent, la note revient donc à son état de départ (avant : le second donnait une fausse erreur « modifiée entre-temps »).
- *Changer de bibliothèque* : refusé tant qu'un travail par lot est en cours sur les notes (une synchronisation de la tablette ne le bloque pas).
- *Page du direct sans encre mais avec du son* (un trait commencé puis abandonné, pendant une narration) : elle devient une note, pour ne pas perdre le son.
- *Ajout d'une tablette avec le Bluetooth coupé* : les boutons sont inactifs et disent pourquoi ; un assistant déjà ouvert passe à l'erreur après 1,5 s sans nouvelle du service.
- *Nombres* : l'épaisseur du trait et la taille de la gomme suivent la langue (« 0,60 mm » en français). Les compteurs restent sans séparateur de milliers.
- *Assistant (MCP)* : `get_note_text` rend la transcription corrigée même sans module d'écriture sur le PC ; `structure.source` vaut alors `"none"` quand la page n'a pas non plus de texte tapé.
- *`ardoise.exe --self-test`* : ne démarre plus le service de la tablette, l'indexation de l'écriture ni l'entretien de la bibliothèque.

Restes connus, non corrigés : le PDF d'un export reste entier en mémoire avant d'être écrit (environ 0,5 Go pour 80 pages scannées, contre 2,9 Go d'images décodées avant la correction) ; le glisser-déposer d'une page de plus de 5,7 m échoue encore ; l'opacité du crayon (pression, grain) n'est pas rendue dans l'éditeur comme dans les exports.

**SPEC** : rien n'y est changé. La limite de 4 heures d'un enregistrement et la page écrite pour son seul son pourraient y figurer, si l'utilisateur le veut.

## Q29 — Audit complet du 2026-12-23 : ce qui restait à décider — **tranchée le 2026-12-23, programmée le 2026-12-24**

Un second audit de tout le code (dix-huit relectures), de l'affichage (mesuré dans le navigateur) et de l'exe (piloté au hasard, et des données au hasard données aux bibliothèques Rust) a relevé environ quatre-vingt-dix défauts. Ils sont corrigés, chacun avec son test quand il se laisse tester (branche `audit-2026-12`), et les corrections ont été relues à leur tour. Restent sept points qui sont des choix :

1. **Image ou page de PDF en fond, avec un papier sombre.** La page de PDF est blanche : la craie du tableau noir et le surligneur y sont invisibles, à l'écran comme dans les exports (les traits existent, on peut les recolorer). Proposition : en direct, `B` cache l'image tant que le tableau noir est allumé (le guide dit déjà que l'éteindre rend « son papier et son image ») ; dans l'éditeur, une page couverte par une image opaque est traitée comme une page claire. Sinon : laisser, et le dire dans le guide.
2. **Encre blanche imprimée ou exportée sans son papier sombre.** Ardoise prévient maintenant dans les fenêtres Imprimer et Exporter. Faut-il, en plus, dessiner alors l'encre blanche en noir ? (Le fichier de la note ne changerait pas.)
3. **`B` pressé une seconde fois sur la même page.** La page retrouve son papier blanc, et la craie y devient blanche sur blanc jusqu'au `B` suivant. Garder l'ardoise dès qu'il y a de la craie sur la page, ou laisser ?
4. **Page restée sur la tablette, note jetée puis corbeille vidée.** Avec « Effacer de la tablette après import » désactivé, la page revient en note à la synchronisation suivante. Laisser, ou retenir les pages déjà importées pour ne plus les proposer ?
5. **Découper une note qui a une narration.** Le son reste entier dans la note d'origine (Ardoise le dit maintenant). Faut-il pouvoir couper aussi le son ?
6. **Liste des raccourcis de la bibliothèque.** L'onglet Aide n'existe que dans l'éditeur et le mode direct ; la bibliothèque, qui a la plus longue liste, ne la montre que dans le guide (la phrase du guide est corrigée). L'ajouter ?
7. **SPEC §4.1 (Q19)** dit qu'un changement de tablette ou de position tourne la page avec ce qui y est écrit. Exception mise en œuvre, à confirmer : l'encre écrite avec le stylet de l'ordinateur *avant* que la tablette se connecte reste à l'endroit, et la page prend la forme de celle de la tablette.

Choix de l'utilisateur (2026-12-23), posés un par un avec leurs conséquences :

1. *Fiche et tableau noir* : « cacher la fiche ». En direct, `B` montre une ardoise vide et l'image ou la page de PDF revient quand on l'éteint. Dans l'éditeur, une page à papier sombre couverte par une image opaque est traitée comme une page claire (surligneur). **Fait.** Une fiche reprise en direct s'ouvre donc avec le tableau noir éteint, et une page qui a une image garde son propre papier quand on termine avec le tableau noir allumé.
2. *Encre blanche sans son papier sombre* : « la sortir en noir », à l'impression et dans les exports, sans option ; les autres couleurs ne changent pas, la note non plus. Conséquence acceptée : une image sans fond destinée à une diapositive sombre a aussi ses traits en noir. **Fait.** La règle regarde ce qui est sous le premier point de chaque trait, l'image ou le papier : le blanc écrit sur une ardoise, du kraft ou une photo sombre sort en noir sans eux et reste blanc avec eux ; le blanc écrit sur du papier blanc ou sur une fiche (correcteur) reste blanc. « Blanc » veut dire rouge, vert et bleu tous à 200 ou plus sur 255 : une encre jaune sort en jaune.
3. *Tableau noir éteint sur une page qui a de la craie* : « montrer la craie en noir » sur le papier clair ou la fiche, et de nouveau en blanc sur l'ardoise ; la même règle que le point 2, à l'écran, au vidéoprojecteur, dans le partage et dans l'éditeur. **Fait.** La vignette d'une note enregistrée avant ce changement ne se corrige qu'à son prochain enregistrement. Seule la craie change : le blanc d'un autre outil, écrit sur le tableau noir, ne se distingue pas du correcteur et reste blanc.
4. *Page restée sur la tablette, note supprimée pour de bon* : « laisser revenir ». Rien ne change.
5. *Découper une note qui a une narration* : deux choix dans le panneau **Découper**. A : laisser le son entier dans la note d'origine (comme aujourd'hui). B : couper aussi le son, avec un curseur qui fait finir le premier son plus tard et commencer le second plus tôt, pour ne manquer aucune parole : le passage autour de la coupure est alors dans les deux notes. Ne vaut que pour une découpe à un instant ; une découpe par zone laisse le son entier. **Fait** : curseur de 0 à 10 secondes, 2 au départ, compté en secondes de son. Le son n'est pas réencodé. « Assembler » ne recolle pas les deux sons.
6. *Raccourcis de la bibliothèque* : « l'ajouter » (une petite fenêtre avec la liste). **Fait** : bouton **Raccourcis** à côté de **Guide**, ou la touche `?`.
7. *Écriture d'avant la connexion de la tablette* : exception confirmée, elle reste à l'endroit. Déjà en place ; `SPEC.md` §4.1 le dit.

Décisions du développeur prises pendant les corrections, à confirmer :

- *Son d'une leçon* : il est écrit sur le disque de ce PC toutes les trois secondes pendant l'enregistrement (`%LOCALAPPDATA%\Ardoise\narration-backup`, environ 350 Mo par heure), effacé quand ses notes l'ont reçu, et signalé dans la bibliothèque sinon. Il n'est plus écrit sous 500 Mo libres. Plus de cinq secondes de parole devant une page sans tracé, entre des pages écrites, gardent le fichier entier. « Ne plus signaler » laisse le fichier sur le disque.
- *Fermer pendant que le son rejoint ses notes* : la fenêtre attend et le dit ; « Fermer maintenant » laisse le son dans son fichier.
- *Décocher « Effacer après import » pendant une synchronisation* : la page en cours est encore terminée (écrite, relue, effacée), puis la synchronisation s'arrête.
- *Page de la Bamboo Slate datée d'avant 2016* (horloge jamais réglée) : datée du jour de l'import.
- *Encre claire* (avertissement des exports) : rouge, vert et bleu tous au-dessus de 200 sur 255 ; le jaune n'en est pas.
- *Encre collée ou ajoutée dans une note déjà au bout de sa durée* (49,7 jours) : elle se rejoue avant les derniers traits, au lieu de rendre la note impossible à enregistrer.
- *Partage* : les écrans gardent la dernière page d'un direct terminé tant que sa fenêtre reste ouverte ; ils attendent dès qu'un autre direct s'ouvre.
- *Import d'Inkspace* : une pause de plus d'une heure entre deux traits compte pour une heure (la note pourrait sinon dépasser la durée qu'un fichier accepte) ; l'ordre des traits, le rythme de l'écriture et la date de la note ne changent pas. Une note abîmée n'est pas importée et n'est pas tenue pour importée. Quand c'est le journal d'Inkspace qui est abîmé, tout l'import est refusé, car ce qui manque peut toucher n'importe quelle note.
- *Réglages quand le dossier d'Ardoise est protégé en écriture* : ils vont dans `%APPDATA%\Ardoise\ardoise.toml` (ou `ardoise-<code>.toml` pour une seconde copie d'Ardoise sur le même PC), puis rejoignent le fichier à côté du programme dès que c'est possible ; le premier est alors renommé `ardoise-old.toml` et n'est plus lu. Si la même option a changé sur deux PC entre-temps, celle de ce PC l'emporte. SPEC §2 ne cite que le premier nom.
- *Transcriptions corrigées* : jamais effacées, même quand la note a été supprimée pour de bon (elles sont sur ce PC, dans `%LOCALAPPDATA%\Ardoise\handwriting`).
- *Xiaomi, écran enregistré deux fois entre deux synchronisations* : sa note est mise à jour si elle n'a pas été modifiée et si la nouvelle page la contient en entier ; dans tout autre cas, une nouvelle note, comme avant. Le minimum de trente points de contact pour reconnaître l'écran est supposé, pas mesuré.
- *Dossier de la bibliothèque absent pendant l'ajout d'une tablette* : l'ajout échoue avec un message au lieu d'être écrit dans un faux dossier ; il faut le refaire une fois la bibliothèque revenue.
- *Disque presque plein* : pendant l'enregistrement, la copie du son s'arrête sous 500 Mo libres ; à la fin, elle utilise la place qui reste, moins 50 Mo et deux fois la taille du son encodé (environ 60 Mo par heure), gardés pour les notes.

Restes connus, non corrigés : une longue impression ne peut pas être arrêtée depuis Ardoise ; un son dont des morceaux manquent (micro qui saute) avance un peu sur l'encre (le remplir de silence demande les horodatages d'un vrai micro, à essayer) ; un classeur supprimé dont le parent a été renommé depuis revient, à l'annulation, sous l'ancien nom du parent.

**SPEC** : seule la phrase du point 7 y est ajoutée, avec l'accord de l'utilisateur. La copie du son sur le disque pourrait y figurer aussi, s'il le veut.
