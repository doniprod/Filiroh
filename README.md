# Filiroh

Messagerie privée et partage de fichiers entre amis, individuellement ou par groupes, pour Windows x64 et Android 64 bits. Les deux applications utilisent le même moteur Rust, Iroh 1.7, une base SQLite locale et une interface française.

- [Ouvrir le mode d’emploi](Mode%20d%27emploi.txt)
- [Installer Filiroh sur Android et échanger avec un PC](android/README.md)
- [Compiler et lancer Filiroh sous Windows](#construction-sous-windows)
- [Créer et vérifier la version portable](#validation-et-livraison)
- [Consulter les essais de dépôt Windows et les mesures de performance](PERFORMANCES.md)

## Utilisation

Si vous utilisez déjà une version 0.6.5 à 0.6.9, ouvrez **Mon profil → À propos → Vérifier sur GitHub** et choisissez **Télécharger**, puis **Installer…**. Pour une première installation, téléchargez le ZIP Windows ou l’APK Android depuis les [versions de Filiroh sur GitHub](https://github.com/doniprod/Filiroh/releases/latest).

Sous Windows x64, extrayez le ZIP dans un dossier accessible en écriture. Filiroh fonctionne sans installation avec WebView2 Runtime. Le runtime C de Visual Studio est lié statiquement. L’exécutable Windows 0.6.10 ne porte pas de signature Authenticode. Fermez la version précédente puis choisissez un seul mode de lancement.

- **Filiroh.exe** retrouve le profil habituel dans `%LOCALAPPDATA%\Filiroh`.
- **Filiroh-Portable.cmd** utilise un profil distinct dans le sous-dossier `Profil`, y compris les préférences et, par défaut, les fichiers reçus dans `Profil\Reçus`. La protection Windows de la clé privée lie le profil au compte Windows de ce PC. Pour mettre à jour le mode portable manuellement, remplacez les fichiers du programme au même emplacement et conservez `Profil`. Partagez uniquement le ZIP d’origine.

Sous Android, installez l’APK sur le téléphone. Pour l’associer à votre PC, ouvrez **Mon identifiant** sur un appareil, puis **Ajouter un ami** sur l’autre. Acceptez la demande sur le premier appareil. Gardez les deux applications ouvertes pendant les transferts. Les contacts et historiques sont propres à chaque appareil.

Si une ancienne version Android a enregistré une copie vide, retrouvez la pièce jointe marquée **Reçu** dans Filiroh après la mise à jour. Touchez de nouveau **Enregistrer** et choisissez **Téléchargements / Filiroh** sur Android 10 ou plus récent. La copie vide précédente reste inchangée.

Les versions Android et Windows 0.6.10 échangent entre elles et avec les versions 0.6.2 à 0.6.9. Deux téléphones peuvent aussi se joindre directement, sans lancer Filiroh sur un PC. Pour chaque dossier envoyé, Filiroh peut réutiliser jusqu’à 4 Mio de petits fichiers déjà vérifiés. Les discussions longues actualisent uniquement la partie de l’historique qui a changé. En arrière-plan, Android suspend les actualisations de l’interface et Windows suit uniquement les non-lus.

Dans le mode réseau local, Android privilégie le Wi-Fi si une autre interface dispose du même préfixe réseau. Les deux versions reportent la prise en compte des interfaces supplémentaires pendant un transfert lorsque les interfaces précédentes restent disponibles. La disparition d’une adresse peut interrompre le transfert. Utilisez **Reprendre** après reconnexion.

La version 0.6.2 accélère la préparation des fichiers et des dossiers et réduit l’attente au démarrage des transferts sur le réseau local et via Internet. Pour profiter de toutes les optimisations, mettez à jour les deux PC. Les échanges de dossiers restent compatibles avec les versions 0.6.0 et 0.6.1. Sous Windows, la réception conserve une seule copie des fichiers. Les anciennes offres ZIP restent disponibles comme fichiers ordinaires.

Les [mesures de débit](PERFORMANCES.md) distinguent la connexion directe sur un même PC, la simulation d’une liaison distante et un relais public Iroh. La vitesse dépend notamment du Wi-Fi, du débit montant de l’expéditeur et du recours éventuel à un relais.

Le premier démarrage ne crée aucun compte distant. Le pseudo et le choix du réseau restent modifiables depuis le profil. Le réseau local seul est le choix initial. Les deux personnes doivent activer le mode Internet pour communiquer à distance.

### Mises à jour sur GitHub

Ouvrez **Mon profil → À propos** pour voir la version installée, modifier **Vérifier sur GitHub au démarrage** ou lancer un contrôle manuel. Le réglage est enregistré immédiatement sur cet appareil, séparément pour chaque mode de connexion. Il est actif par défaut en mode **Réseau local et Internet** et inactif en mode **Réseau local uniquement**. Si vous l’autorisez en mode local, seul le contrôle ouvre une connexion à GitHub. Les communications Iroh restent locales.

Au démarrage, la recherche fonctionne en arrière-plan. Sans connexion, vous pouvez continuer à utiliser Filiroh. GitHub reçoit une requête HTTPS publique et voit l’adresse IP de connexion. Aucune donnée du profil ou des conversations n’est envoyée par la recherche.

1. Lorsqu’une nouvelle version apparaît au-dessus du profil, cliquez sur **Télécharger**. La progression et le bouton **Annuler** restent accessibles depuis **À propos**. Le téléchargement part de GitHub directement dans l’application.
2. Terminez ou suspendez les transferts de fichiers, puis cliquez sur **Installer…**. Le paquet est vérifié une seconde fois avant installation.
3. **Windows** remplace les quatre fichiers du programme après confirmation et redémarre avec le même profil. **Android** peut demander d’autoriser Filiroh à installer des applications. Revenez dans Filiroh après cette autorisation et confirmez la mise à jour dans la fenêtre du système. Rouvrez l’application si nécessaire.

Depuis la 0.6.5, vous pouvez passer à la 0.6.10 directement avec ces boutons. La version 0.6.4 ouvre encore la page GitHub. Installez la 0.6.10 une première fois manuellement pour accéder à ces commandes. En cas d’échec de la vérification d’intégrité, relancez la recherche avant de retenter le téléchargement.

### Fichiers, dossiers et préférences

- Déposez jusqu’à 32 fichiers ou dossiers ensemble sur la zone d’écriture et vérifiez les destinataires. Le trombone ouvre le sélecteur de fichiers. Le bouton dossier à côté permet de choisir des dossiers.
- Chaque dossier arrive comme un dossier complet, sous-dossiers vides et fichiers masqués inclus. Gardez les originaux intacts pendant le partage. Les liens et jonctions sont refusés. À la réception, prévoyez la place des fichiers et une marge pour l’index, les métadonnées et les blocs alloués par le système de fichiers. Aucun dossier existant n’est fusionné ou remplacé.
- Dans **Mon profil**, utilisez **Ajouter une photo** ou **Retirer**, puis **Enregistrer**. Les formats JPEG, PNG et WebP sont acceptés jusqu’à 20 Mio et 40 mégapixels. Les amis et les membres admis des discussions reçoivent la miniature lors de la synchronisation avec l’auteur. **À propos** indique la version et les raccourcis.
- Filiroh regroupe les nouvelles réceptions par expéditeur, en privé comme en discussion de groupe. Par exemple, retrouvez les fichiers de Camille dans **Téléchargements/Filiroh/Camille** ou, en mode portable, dans **Profil/Reçus/Camille**. Les homonymes ont des dossiers séparés. Le dossier reste associé au même contact si son pseudo change.
- Sous Windows, la flèche de téléchargement près du nom de la conversation règle son dossier de réception. **Mon profil** permet de choisir le dossier par défaut. Les sous-dossiers par expéditeur sont aussi créés dans les emplacements personnalisés. Les anciennes réceptions et les transferts en cours ou en pause conservent leur destination initiale.
- Sur Android, touchez **Accepter**. Une fois la réception terminée, touchez le nom ou l’icône du fichier ou du dossier dans la conversation pour l’ouvrir. À partir d’Android 11, Filiroh écrit directement dans le sous-dossier du contact. Sur Android 8 à 10, autorisez **Téléchargements/Filiroh** une fois et prévoyez la place pour une copie supplémentaire.
- Suivez les débits d’envoi et de réception sur les pièces jointes, dans le filtre **Fichiers** et sous **Envois du groupe**. Une mesure peut être trop courte pour être affichée.
- Ouvrez **Mon profil → Thème** pour prévisualiser cinq thèmes clairs et cinq sombres. **Appliquer** mémorise la palette sur ce PC pour le profil ouvert.

### Listes de diffusion privées et sous-groupes

Créez par exemple « Travail » et « Amis » dans la rubrique **Listes de diffusion**. Dans « Travail », utilisez **+ Sous-groupe** pour créer « Technique » et « Comptabilité ». Le crayon permet de renommer, déplacer et modifier les membres de chaque groupe. Un ami peut appartenir à plusieurs groupes.

Sélectionnez « Travail » et déposez un fichier ou écrivez un message. L’option **Inclure les sous-groupes** est cochée par défaut. La confirmation permet de retirer des personnes pour cet envoi. Chaque ami sélectionné reçoit une seule copie dans sa conversation privée. Le groupe, sa composition et les réponses restent privés. Dépliez une ligne dans **Envois du groupe** pour suivre chaque destinataire.

### Discussions de groupe

Dans **Discussions de groupe**, choisissez **Créer une discussion** et invitez jusqu’à 63 amis. Vous pouvez aussi démarrer depuis une liste de diffusion et ajuster la sélection avant d’envoyer les invitations. La liste privée et les conversations précédentes restent indépendantes. Les participants utilisent Filiroh 0.6.0 ou plus récent.

Après acceptation, chacun peut répondre à tous, voir les publications depuis son invitation et proposer des fichiers. Chacun choisit les fichiers qu’il souhaite télécharger. Seuls les amis du créateur peuvent être invités. Les invités peuvent consulter le pseudo et l’identifiant des membres qui ont rejoint la discussion.

### Continuer sans le créateur

Les membres admis se connectent entre eux sur le réseau local ou via Internet. Le créateur gère les invitations, les retraits et la fermeture. Pour une discussion de la version 0.3, chaque participant doit d’abord se reconnecter au créateur après leur mise à jour en 0.4. Les discussions et les identités sont conservées.

Après cette synchronisation, le créateur peut fermer Filiroh. Les membres en ligne peuvent échanger des messages et télécharger les fichiers les uns auprès des autres. L’auteur du fichier doit rester joignable et conserver l’original. Si le créateur est connecté, il peut aussi relayer les fichiers sans avoir à les télécharger. Chaque liaison Iroh est chiffrée. Le créateur peut lire les données qu’il relaie.

Les messages restent en attente sur le PC de l’expéditeur tant qu’aucun membre n’est joignable. Un membre qui a reçu une publication peut aussi en transmettre une copie signée au créateur lorsque celui-ci se reconnecte. Un retrait ou une fermeture s’applique sur chaque PC à réception de l’information. Les membres isolés utilisent la dernière liste d’admission connue.

## Architecture

- `src/lib.rs` traite les commandes de l’interface et orchestre le profil et les contacts.
- `src/android.rs` démarre le même moteur depuis Android via JNI. La clé privée Iroh est protégée par Android Keystore. L’activité charge les ressources locales de `ui/` et utilise le sélecteur système pour importer et exporter les documents.
- `src/tree/source.rs` indexe les dossiers sans les recopier chez l’expéditeur. Les offres utilisent une empreinte préfixée par `tree1:`. Un flux reprenable contient un index JSON suivi du contenu brut de chaque fichier. L’index est limité à 16 Mio, 100 000 entrées et 64 niveaux. Le moteur valide les chemins et les tailles avant de créer les fichiers.
- `src/tree/receive.rs` répartit le flux entre des fichiers de travail numérotés. La reprise utilise les tailles réelles des fichiers et l’index validé. `src/tree/stage.rs` relit les fichiers pour contrôler les empreintes BLAKE3 puis les renomme sur le même volume. Après le signal de fin et les vérifications, un dernier renommage publie l’arborescence sous un nom disponible. Une interruption pendant le classement est récupérable.
- `src/tree/legacy.rs` convertit les réceptions 0.6.0 interrompues à partir de la fin du fichier partiel. `src/archives.rs` contrôle les ouvertures et nettoie les anciens ZIP générés devenus inutiles.
- `src/photo.rs` prépare une miniature JPEG de 160 × 160 pixels, plafonnée à 24 Kio. Les échanges ne transmettent l’image que si l’empreinte en cache diffère. L’interface récupère les miniatures par empreinte. Les champs photo sont optionnels pour préserver les échanges de messages avec les versions précédentes.
- `src/destinations.rs` mémorise les répertoires de réception dans SQLite. Le sélecteur Windows autorise le choix d’un chemin. Une réception interrompue garde ses données partielles dans son répertoire initial.
- `src/speed.rs` mesure les octets utiles par flux sur une fenêtre glissante de deux secondes. L’interface actualise les transferts visibles toutes les 300 ms et revient à une seconde au repos. Les vérifications d’empreinte et la partie du fichier déjà reçue avant reprise sont exclues du calcul.
- `ui/themes.js` et `ui/themes.css` gèrent les palettes. Le choix reste dans le stockage WebView2 propre au profil.
- `src/view.rs` prépare les données pour la fenêtre. La dernière révision tient compte de la vue, des écritures SQLite, des connexions et de la progression des transferts. À vue inchangée, le moteur confirme la révision sans relire les historiques. Lorsque seuls les compteurs évoluent, l’interface reçoit uniquement les positions et débits modifiés. Les versions récentes de l’interface demandent aussi la réutilisation des lignes inchangées de la même conversation. Si la révision diffère de celle attendue, le moteur renvoie la totalité de la vue.
- `src/network.rs` lie les adresses privées des interfaces actives en mode local. Il suit leurs changements et publie des adresses locales via mDNS sous le nom de service `filiroh1`. Le code Wi-Fi manuel complète cette découverte. En mode Internet, le préréglage N0 ajoute la résolution publique et les relais d’Iroh. La découverte mDNS reste disponible.
- `src/wire.rs` définit le protocole applicatif `filiroh/1` sur QUIC. Chaque requête occupe un flux bidirectionnel. Les trames JSON ont un préfixe de longueur de 4 octets en ordre réseau et une limite de 64 Kio. Le serveur lit l’identité authentifiée par Iroh. Il vérifie la relation entre les contacts avant la livraison ou la récupération de données.
- `src/db.rs` conserve le profil, les contacts, les accusés, la file d’attente et les messages dans SQLite. La clé privée Iroh est protégée par DPAPI pour le compte Windows. L’historique et les fichiers ne sont pas chiffrés sur disque par Filiroh.
- `src/groups.rs` gère les groupes locaux, leurs membres et les 100 derniers envois affichés par groupe. La liste confirmée est vérifiée puis enregistrée dans une transaction. La préparation initiale de chaque fichier est partagée. Les transferts individuels empruntent le protocole habituel, avec cinq envois de fichiers simultanés au maximum par expéditeur.
- `src/rooms.rs` et `src/rooms/sync.rs` gèrent les invitations et les admissions. Une nouvelle invitation reçoit un nouvel identifiant. Les invitations en attente restent anonymes pour les autres membres.
- `src/network/mesh.rs` maintient des connexions Iroh dédiées aux membres avec le protocole `filiroh/mesh/1`. Elles ne donnent pas accès aux commandes privées. La découverte utilise mDNS en local et les mécanismes Iroh en mode Internet.
- `src/rooms/mesh.rs` signe les publications transmises entre membres avec la clé Iroh de l’auteur. La signature couvre la discussion, le créateur, les admissions des destinataires, l’auteur, le contenu ou les métadonnées et le retrait éventuel du fichier. Les files SQLite conservent les envois à effectuer. Le client rapproche les copies par discussion et identifiant puis vérifie la cohérence de l’auteur et du contenu. Le fil est trié par horodatage et identifiant. Le rang attribué par le créateur sert au rattrapage.
- `src/rooms/posts.rs` et `src/rooms/files.rs` contrôlent les droits avant chaque transfert. Les octets proviennent de l’auteur et peuvent transiter par le créateur si la liaison entre les membres est indisponible. Le destinataire vérifie le contenu avant de publier le fichier sur son disque.
- `src/transfer.rs` et `src/files.rs` proposent les métadonnées puis traitent une demande explicite de téléchargement. Aucun chemin local n’est fourni par le pair. L’empreinte BLAKE3 est contrôlée avant l’envoi et après réception. Les fichiers partiels sont repris par décalage. La publication finale se fait par renommage sans écrasement. Une marque de provenance Internet est appliquée si le volume accepte les flux nommés.
- `src/files/hash.rs` lit le bloc suivant pendant le calcul de l’empreinte du bloc courant pour les fichiers d’au moins 16 Mio. Les lectures parallèles de dossiers et les calculs d’empreinte partagent quatre tâches auxiliaires au plus. Les autres traitements continuent en série. Les transferts utilisent des blocs réutilisables de 256 Kio, avec au plus deux blocs en attente entre disque et réseau.
- Le destinataire verrouille et valide la reprise avant d’ouvrir le flux. La requête et le décalage sont transmis ensemble, dans le même ordre qu’avant. Les contrôles d’accès et la réponse du serveur restent obligatoires. Les plans de synchronisation sont réveillés dès qu’une offre est prête.
- `src/desktop.rs` sert les ressources de `ui/` et les miniatures autorisées dans une WebView intégrée. Tao initialise OLE et prend en charge les dépôts sur la fenêtre principale. Wry gère les fenêtres enfants de WebView2. Les événements individuels de la fenêtre principale sont regroupés avant la confirmation. Le choix de fichiers passe par le dialogue Windows ou le dernier dépôt natif. L’ouverture de l’Explorateur sélectionne le fichier sans l’exécuter.

## Construction sous Windows

Installer Rust stable MSVC (testé avec 1.95), Visual Studio Build Tools avec développement C++ et le SDK Windows. Le fichier `.cargo/config.toml` fixe la cible x64 MSVC. Python 3.11 ou ultérieur sert uniquement à préparer les ZIP.

```powershell
cargo build --release --locked
cargo run --release --locked
```

Pour isoler deux profils de vérification, lancer ces deux commandes dans des terminaux distincts. Chaque dossier contient sa propre identité et un sous-dossier Reçus.

```powershell
cargo run --release --locked -- --profile "$env:TEMP\Filiroh-Alice"
cargo run --release --locked -- --profile "$env:TEMP\Filiroh-Bob"
```

## Validation et livraison

```powershell
cargo fmt --check
cargo clippy --release --all-targets --locked -- -D warnings
cargo test --release --locked
cargo test --release --locked -- --include-ignored
python Livrer.py
```

Le script `Livrer.py` produit localement l’application `dist/Filiroh-0.6.10/Filiroh.exe`, son lanceur `Filiroh-Portable.cmd`, les archives `dist/Filiroh-Windows-x64.zip` et `dist/Filiroh-sources.zip` et leurs empreintes dans `dist/SHA256.txt`. Le ZIP Windows inclut uniquement le programme, le lanceur, le guide et les notices.

Le test d’interface `node examples/maj.cjs` utilise Playwright et Chromium avec des réponses simulées. Les tests Rust vérifient le filtrage par plateforme, les numéros de version et le mode local. L’option `--include-ignored` ajoute une requête réelle au dépôt public.

### Préparation des publications

Le moteur retient la version stable la plus élevée parmi les 30 publications récentes du dépôt contenant un paquet pour la plateforme. Il vérifie la signature Ed25519 du nom du fichier, de la taille, de l’étiquette et de l’empreinte SHA-256, puis compare les octets reçus à cette empreinte. Android vérifie aussi le nom du paquet, le numéro de version et le certificat de l’application.

1. Préparez `Filiroh-Windows-x64.zip` et l’APK de distribution signé `Filiroh-Android-X.Y.Z.apk` dans le même dossier. L’APK local de développement utilise une autre signature.
2. Sur le poste de publication, exécutez `node SignerMisesAJour.cjs <dossier> vX.Y.Z <clé.pem>` avec la phrase secrète fournie dans la variable de processus `FILI_UPDATE_SECRET`. Conservez la clé privée chiffrée hors du dépôt. Le script contrôle sa correspondance avec la clé publique intégrée dans le moteur.
3. Joignez les deux paquets finaux et le fichier produit `Filiroh-Signatures.json` au brouillon GitHub étiqueté `vX.Y.Z`, avec les notices et les empreintes. Vérifiez les fichiers avant de publier la version stable. Une modification du ZIP ou de l’APK impose de refaire les signatures.

Les tests de connexion directe nécessitent une interface privée active. `tests/groupes.rs` utilise trois profils temporaires pour contrôler les groupes imbriqués, les doublons, les fichiers reçus, les refus individuels et la persistance du suivi. `tests/discussions.rs` couvre les invitations, la migration depuis une base de test 0.3, les messages et fichiers sans créateur, les redémarrages et la synchronisation différée. La commande avec `--include-ignored` ajoute la découverte multicast, le passage entre les deux modes et un essai à trois profils sur relais public. Ce dernier désactive les transports IP directs et mDNS, arrête le créateur puis vérifie le texte, le fichier et le dossier reçus entre les deux membres. Le script de livraison compare chaque fichier décompressé à l’original, regroupe les notices des dépendances et calcule les empreintes SHA-256.

Les tests sur la même machine ne couvrent pas deux pare-feu physiques, les configurations de routeurs de chaque ami ni le débit entre deux accès Internet. Pour un essai à deux PC, vérifier une invitation en local, un envoi dans chaque sens, une pause suivie d’une reprise, puis un échange sur deux accès Internet différents. Fermer un destinataire et lui envoyer un texte avant de le reconnecter permet de vérifier la mise en attente.

## Limites de cette version

- Le créateur d’une discussion ne peut pas transférer son rôle à un autre membre. Un profil par utilisateur Windows par défaut et un par installation Android. Les profils ne sont pas synchronisés.
- L’échange de données requiert une liaison entre deux applications ouvertes. Il n’existe pas de boîte aux lettres centrale. Sous Windows, conservez le fichier à son emplacement d’origine jusqu’à réception. Android prépare une copie privée pour servir les envois différés.
- Les 2 000 derniers éléments de chaque conversation peuvent être affichés. La recherche porte sur les éléments chargés. La suppression d’un contact est locale. Le retrait d’une invitation est signalé à l’autre PC si la connexion est encore active.
- Les relais publics sont limités et sans garantie de disponibilité. Aucune infrastructure propre à Filiroh n’est hébergée. Aucune modification du pare-feu n’est effectuée par l’application.

## Documentation technique

[Iroh 1.7](https://docs.rs/iroh/1.7.0/iroh/) · [Relais Iroh](https://docs.iroh.computer/concepts/relays) · [Découverte mDNS](https://docs.rs/iroh-mdns-address-lookup/0.6.1/iroh_mdns_address_lookup/) · [Protection Windows DPAPI](https://learn.microsoft.com/fr-fr/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata) · [Distribution de WebView2](https://learn.microsoft.com/fr-fr/microsoft-edge/webview2/concepts/distribution)
