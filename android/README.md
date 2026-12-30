# Filiroh sur Android

Filiroh 0.6.10 échange des messages, fichiers et dossiers entre appareils Android et avec Filiroh Windows 0.6.2 à 0.6.10. Chaque installation a son identifiant et son historique. Vous pouvez ajouter votre propre PC comme ami ou rejoindre une discussion existante sur le téléphone. Les listes de diffusion et leurs sous-groupes restent propres à chaque appareil.

## Relier deux téléphones Android

1. Installez l’APK des [publications GitHub](https://github.com/doniprod/Filiroh/releases/latest) sur chaque téléphone. Pour conserver un profil d’une version antérieure signée avec la même clé, installez la mise à jour par-dessus la version existante.
2. Ouvrez Filiroh sur les deux appareils. Sur le même Wi-Fi, sélectionnez **Réseau local uniquement**. À distance, activez **Réseau local et Internet** des deux côtés.
3. Sur le premier téléphone, touchez **Ajouter un ami** et sélectionnez l’autre appareil. Vous pouvez aussi coller son code Wi-Fi ou, à distance, son identifiant, disponible sous **Mon identifiant**.
4. Sur le deuxième téléphone, vérifiez l’identité de l’expéditeur et acceptez sa demande. Ouvrez ensuite la conversation pour échanger des fichiers, des dossiers et des messages. Aucun PC n’est nécessaire.

Pour une connexion locale fiable, mettez à jour les deux téléphones. Si plusieurs interfaces utilisent la même plage d’adresses, la 0.6.3 privilégie le Wi-Fi. Une invitation lancée depuis la 0.6.2 peut rester en attente dans cette configuration. Essayez alors de lancer la demande depuis la 0.6.3.

## Première connexion au PC

1. Sur un téléphone Android 8 ou plus récent, 64 bits ARM64 ou x86-64, copiez et ouvrez **Filiroh-Android-0.6.10.apk**. Si Android le demande, autorisez l’installation pour l’application qui ouvre cet APK. Retirez ensuite cette autorisation. Gardez le composant Android System WebView à jour.
2. Sur Windows, ouvrez **Filiroh.exe**. Extrayez le ZIP Windows avant de lancer le programme. Fermez la version précédente avant de lancer la 0.6.10.
3. Sur Android, choisissez un pseudo reconnaissable, par exemple « Léa mobile ». Sur le même Wi-Fi, sélectionnez **Réseau local uniquement** sur les deux appareils. Pour joindre un autre réseau, choisissez **Réseau local et Internet** des deux côtés.
4. Appuyez sur **Ajouter un ami**. Sélectionnez l’autre appareil dans la liste de proximité. Si la liste est vide, ouvrez **Mon identifiant** sur le PC et utilisez son **code Wi-Fi** sur le téléphone. À distance, copiez l’identifiant seul. Utilisez un canal de confiance et comparez les identifiants avant d’accepter.
5. Acceptez la demande sur le PC. Vérifiez la conversation en envoyant un premier message. Sous le nom du contact, **En direct** signale une connexion directe et **Relais Iroh** un trajet relayé.

Une box ou un Wi-Fi invité peut isoler les appareils. Si même le code Wi-Fi échoue, vérifiez que le réseau autorise les échanges entre appareils et que le pare-feu Windows autorise Filiroh sur ce réseau privé. Le réseau local seul désactive les relais Internet.

## Envoyer et recevoir

- Le trombone ouvre le sélecteur Android. Dans une conversation privée, la validation du choix envoie la proposition au contact. Le bouton dossier permet de choisir une arborescence et de confirmer son partage sans ZIP. Android peut restreindre le choix de certains dossiers système.
- Sur le PC, glissez les fichiers ou dossiers dans la zone de rédaction. Sur le téléphone, touchez **Accepter** pour démarrer la réception. La progression et le débit apparaissent sur la pièce jointe. Après une interruption, rouvrez Filiroh et utilisez **Reprendre**.
- Dans **Fichiers → Téléchargements → Filiroh**, les nouvelles réceptions sont classées par expéditeur. Les fichiers envoyés par Camille se trouvent dans **Filiroh/Camille**, y compris dans une discussion de groupe. La pièce jointe indique le dossier utilisé.
- Si deux personnes ont le même nom, Filiroh réserve deux dossiers, par exemple **Camille** et **Camille (2)**. Un contact qui change de pseudo garde son dossier. Les anciennes réceptions et les transferts déjà en pause restent à leur emplacement initial.
- L’arborescence des dossiers reçus est conservée. Si un nom est déjà pris, Filiroh ajoute un numéro, par exemple **Photos (1)**, et affiche ce nom dans le message.
- **Android 11 ou plus récent** écrit directement dans ce dossier. Inutile de réserver de la place pour une deuxième copie. Si vous déplacez ou supprimez le fichier dans Fichiers, la conversation ne pourra plus le retrouver.
- **Android 8 à 10** demande une autorisation à la première réception. Dans Téléchargements, créez ou sélectionnez **Filiroh**, puis autorisez l’accès. Filiroh mémorise ce choix et conserve aussi une copie privée. Prévoyez la place pour les deux exemplaires.
- Pour ouvrir une réception marquée **Reçu**, touchez son icône, son nom ou son emplacement dans la conversation. Android ouvre le fichier avec une application compatible et vous propose un choix si nécessaire. L’application de lecture reçoit uniquement l’accès en lecture au fichier choisi.
- Touchez un dossier pour le parcourir dans le gestionnaire de fichiers. Si aucun gestionnaire compatible n’est disponible, ou si le dossier est conservé dans le stockage privé de Filiroh, la navigation s’ouvre dans Filiroh. Touchez un sous-dossier pour y entrer ou un fichier pour l’ouvrir. **Dossier parent** permet de remonter d’un niveau.
- **Copier ailleurs** permet de choisir une autre destination. **Partager** confie la lecture du fichier à l’application sélectionnée. Pour une ancienne réception restée dans Filiroh, utilisez **Enregistrer** ou **Enregistrer le dossier**. Si une ancienne copie affiche 0 Ko pour un fichier non vide, enregistrez-le à nouveau depuis la conversation. Le correspondant peut être hors ligne.
- Pour servir les fichiers après une interruption, Android importe une copie privée des éléments sélectionnés. Prévoyez cet espace sur le téléphone. Les sélections inutilisées ou dont tous les transferts privés sont terminés sont nettoyées au prochain démarrage du moteur. Une discussion de groupe garde sa copie disponible tant que le partage est actif.
- Les appareils doivent rester joignables. Gardez Filiroh au premier plan sur le téléphone pendant un transfert. Cette version ne propose ni service permanent ni notifications de réception lorsque le système suspend l’application.
- **Avant une désinstallation**, vérifiez les fichiers dans Téléchargements et exportez les anciennes réceptions encore privées. La désinstallation ou l’effacement des données supprime l’identité, les contacts, l’historique et les fichiers privés. Le coffre de clés Android protège la clé privée Iroh. Filiroh ne chiffre pas les fichiers enregistrés dans Téléchargements.

## Mises à jour

Appuyez sur votre pseudo, puis sur **À propos**. **Vérifier sur GitHub** relance la recherche à la demande. La case **Vérifier sur GitHub au démarrage** est cochée par défaut en mode Internet. En mode local, vous pouvez autoriser cette seule recherche en la cochant. Le choix est enregistré pour chaque mode.

À partir de la 0.6.5, appuyez sur **Télécharger** dans l’avis de mise à jour ou dans **À propos**. Une fois le téléchargement vérifié, choisissez **Installer…**, puis **Continuer sur Android**. Si Android demande l’autorisation d’installer des applications depuis Filiroh, accordez-la pour cette installation et revenez à Filiroh. Confirmez la mise à jour dans la fenêtre système. Vous pouvez ensuite retirer cette autorisation dans les réglages Android.

La 0.6.4 exige encore une installation manuelle de la 0.6.10. Gardez l’application installée pour conserver vos données. Si le système signale une signature incompatible, vérifiez l’origine de la version déjà installée. Les APK publics et les versions de développement utilisent des clés différentes.

## Construire sur Windows

Utilisez les outils de compilation de la version Windows, le JDK d’Android Studio, le SDK Android 36, les outils de construction Android, le NDK 28.1.13356709 et une version récente de Rust stable. Depuis la racine du dépôt, lancez dans PowerShell les commandes suivantes.

```powershell
$env:JAVA_HOME = 'C:\Program Files\Android\Android Studio\jbr'
$env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk"
rustup target add aarch64-linux-android x86_64-linux-android
.\android\gradlew.bat -p android :app:assembleLocal
```

Le projet Gradle compile le moteur Rust pour les deux architectures via `android/rust.ps1`. Le résultat est `android/app/build/outputs/apk/local/app-local.apk`. La variante **local** est non débogable et signée avec la clé de développement locale. Pour mettre à jour l’installation en conservant le profil, utilisez la même clé.

Pour une distribution, lancez `./android/gradlew.bat -p android :app:assembleRelease`. Signez le fichier `android/app/build/outputs/apk/release/app-release-unsigned.apk` avec `apksigner sign` et votre clé de distribution, puis vérifiez-le avec `apksigner verify --verbose --print-certs`. Conservez la clé et sa sauvegarde hors du dépôt. Les versions publiques ont une signature distincte de celle des APK locaux. En cas de conflit, conservez l’installation et les données de l’appareil.

Après compilation, la commande `python Livrer.py --android` vérifie les ressources et copie l’APK, les sources des deux versions, les notices et les empreintes SHA-256 dans le dossier `dist`.

## Vérifier un échange réel

Utilisez un émulateur de test isolé déjà lancé et le SDK indiqué ci-dessus. L’instrumentation utilise des profils temporaires. Elle vérifie la sélection de documents sur un fournisseur synthétique, les octets et les noms d’une arborescence dans les deux sens, les accusés de réception et une discussion de groupe. Elle n’utilise aucun document personnel.

```powershell
.\android\gradlew.bat -p android :app:assembleDebug :app:assembleDebugAndroidTest
$adb = "$env:ANDROID_HOME\platform-tools\adb.exe"
& $adb -e install -r android/app/build/outputs/apk/debug/app-debug.apk
& $adb -e install -r android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
cargo run --release --locked --example interop_android
```

Quand le programme Windows annonce que le code est prêt, ouvrez un second terminal à la racine du dépôt.

```powershell
$adb = "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe"
$code = (Get-Content target/interop-code.txt -Raw).Trim()
& $adb -e shell am instrument -w -e peer $code -e local yes fr.doniprod.filiroh.test/fr.doniprod.filiroh.InteropTest
```

Vérifiez **INTEROP OK** dans les deux terminaux. L’argument `-e local yes` désactive Internet sur Android. Le PC de test utilise le mode mixte pour accepter l’adresse de passerelle de l’émulateur. Pour tester le mode mixte sur les deux appareils, relancez le programme Windows et l’instrumentation sans `-e local yes`. La connexion peut rester directe.

Pour vérifier l’enregistrement automatique sur un émulateur Android 11 ou plus récent, ajoutez `-- --public` à la commande Cargo et `-e public yes -e groupFiles yes` avant le nom du composant d’instrumentation. Le test utilise un sous-dossier temporaire de Téléchargements/Filiroh, vérifie les réceptions en privé et en groupe, les doublons et l’absence de deuxième copie privée, puis nettoie son répertoire de test.

## Test de deux téléphones Android

Sur deux émulateurs de test connectés au même Wi-Fi virtuel, installez les deux APK de test indiqués plus haut sur chacun. Utilisez `adb devices` pour relever les identifiants. Remplacez les deux noms d’émulateur ci-dessous par ceux de votre liste.

Dans un premier terminal, démarrez le profil qui accepte la demande.

```powershell
$adb = "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe"
& $adb -s emulator-5570 shell am instrument -w -e host yes -e local yes fr.doniprod.filiroh.test/fr.doniprod.filiroh.InteropTest
```

Dans un second terminal, utilisez la valeur affichée après `FILIROH_CODE=`.

```powershell
$adb = "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe"
$code = Read-Host "Code du premier émulateur"
& $adb -s emulator-5572 shell am instrument -w -e peer $code -e hostAndroid yes -e local yes fr.doniprod.filiroh.test/fr.doniprod.filiroh.InteropTest
```

Le test exige un trajet direct et l’absence de relais. Il contrôle séparément les discussions privées et de groupe, les fichiers et sous-dossiers reçus de chaque côté, la lecture des messages et la mise à jour des compteurs. Les deux terminaux doivent afficher **INTEROP OK**. Pour autoriser également Internet, retirez `-e local yes` des deux commandes.
