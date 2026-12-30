# Filiroh 0.6.6 · Windows et Android

## Rechercher et lire dans une discussion de 2 000 messages

Quand on affine une recherche, l’interface réutilise le texte et les noms déjà traités pour ignorer les accents. Elle libère cet index à la fermeture de la recherche. À l’arrivée d’un message, elle peut conserver les bulles et les séparateurs de dates qui restent visibles.

| Opération | Bureau 0.6.5 | Bureau 0.6.6 | Mobile 0.6.5 | Mobile 0.6.6 |
| --- | ---: | ---: | ---: | ---: |
| Affiner une recherche en privé | 3,2 ms | 0,3 ms | 2,3 ms | 0,2 ms |
| Affiner une recherche en groupe | 2,5 ms | 0,4 ms | 2,5 ms | 0,4 ms |
| Ajouter un message en privé | 4,2 ms | 2,1 ms | 2,5 ms | 1,9 ms |
| Ajouter un message en groupe | 3,5 ms | 3,1 ms | 3,65 ms | 3,2 ms |

Médianes de quatre séries de 15 passages dans Chromium 148 pour le [bureau](mesures/0.6.6/rendu.json) et le [téléphone simulé](mesures/0.6.6/rendu-android.json). La recherche alterne « pr » et « pro » après échauffement avec les mêmes résultats. Le test d’ajout décale la fenêtre d’un message. Ces durées concernent le rendu avec une interface native simulée. Les performances sur téléphone physique restent à mesurer. Pour comparer à la version précédente, lancez `node examples/rendu.cjs chemin/vers/ui-0.6.5` puis ajoutez `--android`.

## Actualiser les membres des discussions

Pour 150 contacts et 36 discussions de 25 membres, modifier le dernier message transmet en médiane **41 337 octets** à l’interface contre 154 269 auparavant, soit **73 % de moins**. Le moteur réutilise les listes de membres inchangées si la révision correspond. Un changement de nom, de statut ou de connexion actualise la liste concernée. L’interface redemande une vue complète si une liste manque.

Le [test d’historique](mesures/0.6.6/historique.csv) compare chaque historique reconstruit avec une lecture intégrale. Le banc de la 0.6.6 compare aussi les membres de toutes les discussions. La lecture SQLite et la production du JSON prennent 6,42 ms contre 6,10 ms sur ce PC. Le gain concerne le volume à transmettre et à décoder localement. Le protocole réseau reste inchangé. Chaque version exécute quatre séries de 24 modifications avec `cargo run --release --example mesurer -- --historique`.

## Servir un dossier de petits fichiers

| Dossier | 0.6.5 | 0.6.6 | Variation de durée |
| --- | ---: | ---: | ---: |
| 512 × 1 Kio | 17,23 ms | 17,01 ms | −1,3 % |
| 1 024 × 1 Kio | 33,79 ms | 35,41 ms | +4,8 % |
| 128 × 16 Kio | 6,44 ms | 6,90 ms | +7,1 % |
| 1 024 × 4 Kio | 71,68 ms | 37,06 ms | −48,3 % |
| 2 048 × 1 Kio | 122,01 ms | 69,35 ms | −43,2 % |

Le moteur commun aux deux applications conserve dans un même tampon les contenus déjà lus et vérifiés de 16 Kio ou moins. Le plafond passe de 1 à 4 Mio de données et de 1 024 à 4 096 entrées par envoi de dossier. Cela évite de rouvrir de nombreux fichiers sur les deux plus grands lots. Les lots plus petits ne montrent pas de gain régulier. Le tampon grandit à la demande et ne crée aucun fichier temporaire.

Les [32 relevés par cas et par version](mesures/0.6.6/dossiers.csv) donnent le temps médian de service sur ce PC Windows, de la requête à la dernière écriture en mémoire. Les deux moteurs utilisent le même `examples/fichiers.rs` de la 0.6.6 avec `cargo run --release --example fichiers -- --dossiers`. L’ordre des versions alterne sur quatre séries de huit essais après échauffement. Chaque essai vérifie l’empreinte du manifeste et les octets transmis. La préparation initiale de l’offre, le réseau et la réception sont exclus du chronométrage.

# Filiroh 0.6.3 · Windows et Android

## Dossiers de petits fichiers

Temps médian pour servir un dossier côté émetteur Windows, de la demande à l’écriture du dernier bloc en mémoire.

| Contenu du dossier | 0.6.2 | 0.6.3 | Variation de durée |
| --- | ---: | ---: | ---: |
| 512 × 1 Kio | 50,27 ms | 23,41 ms | -53,43 % |
| 1 024 × 1 Kio | 121,30 ms | 45,70 ms | -62,32 % |
| 128 × 16 Kio | 8,84 ms | 9,18 ms | 3,78 % |

Sur 128 fichiers de 16 Kio, la médiane augmente de 0,33 ms. Cette série ne montre donc aucun gain pour ce cas. Le gain est concentré sur les dossiers comportant plusieurs centaines de petits fichiers.

Les [mesures de service](mesures/0.6.3/dossiers.csv) comparent les deux moteurs avec le même banc `cargo run --release --example fichiers -- --dossiers`. Par scénario et version, quatre séries alternent l’ordre des exécutables. Chaque série comprend un échauffement puis huit mesures, soit 32 relevés par version. Les fichiers contiennent des données distinctes. Le banc vérifie l’empreinte de l’index et chacun des octets transmis hors chronomètre. Ces durées excluent la création des fichiers, la préparation initiale de l’offre, le réseau et le travail du destinataire.

La version 0.6.3 garde temporairement les octets déjà vérifiés des fichiers de 16 Kio ou moins, dans la limite de 1 Mio de contenu et de 1 024 empreintes par envoi. Le manifeste complet est contrôlé avant l’envoi. En cas de reprise, seuls les octets restants sont transmis. Les deux applications utilisent le même code. Le débit réel dépend encore du réseau, du disque et du nombre de fichiers à créer.

## Discussion de 2 000 messages

Quand le dernier message change, le moteur réutilise le préfixe intact de la conversation. La [réponse JSON](mesures/0.6.3/historique.csv) passe en médiane de **1 141 528 à 154 269 octets**, soit 86,49 % de données en moins à transmettre à l’interface. Le temps médian de production de la réponse sur ce PC passe de 7,94 à 7,15 ms. L’affichage initial et les reprises après une révision invalide utilisent toujours une vue complète.

Le banc `cargo run --release --example mesurer -- --historique` réunit 150 contacts, 36 discussions et 2 000 messages dans le fil ouvert. Sur les quatre séries de 24 modifications par version après démarrage, chaque historique reconstruit est comparé à la lecture intégrale. Le chronomètre couvre la consultation de SQLite et la sérialisation Rust, jusqu’au JSON. Les chiffres mesurent les échanges locaux entre le moteur et l’interface, sans rapport avec le volume envoyé par Iroh.

## Coût du rendu dans Chromium

| Mise à jour du groupe | Bureau 0.6.2 | Bureau 0.6.3 | Mobile 0.6.2 | Mobile 0.6.3 |
| --- | ---: | ---: | ---: | ---: |
| Contenu inchangé | 1,8 ms | 0,4 ms | 1,7 ms | 0,4 ms |
| Jauge de transfert | 10,2 ms | 4,2 ms | 6,3 ms | 4,0 ms |
| Nouveau message | 10,0 ms | 5,7 ms | 7,1 ms | 5,2 ms |

Chaque valeur est la médiane de 15 passages dans Chromium 148. Les relevés [bureau](mesures/0.6.3/rendu.json) et [mobile](mesures/0.6.3/rendu-android.json) correspondent à une interface de 1 170 × 790 et une simulation tactile de 390 × 844. Le banc inclut la mise en page et exclut le décodage JSON et la communication native. Reproduction avec Playwright et Chromium installés via `node examples/rendu.cjs chemin/vers/ancienne/ui`, puis avec `--android`.

L’application Android suspend le sondage de l’interface quand elle est masquée. Windows ne demande alors que le nombre de non-lus et conserve le titre et les alertes. Au retour, une vérification immédiate synchronise l’écran. Aucun gain d’autonomie n’a été mesuré sur un téléphone physique.

## Échanges Android vers Android

Deux émulateurs x86-64 Android 17 avec des identités indépendantes ont échangé des messages, fichiers et arborescences en privé puis en groupe. Le test a vérifié les octets, les noms accentués, les éléments vides et les accusés de réception. La route était directe en mode local seul et aussi en mode mixte sur ce même réseau virtuel. Voir le [protocole de test](android/README.md#test-de-deux-téléphones-android).

Chaque émulateur possédait deux interfaces dans le même sous-réseau. Avant correction, l’ajout de la seconde pouvait interrompre une réception et empêcher l’invitation suivante. Une fois la priorité Wi-Fi intégrée aux deux appareils, les deux sens d’invitation ont fonctionné. Une ancienne version 0.6.2 peut encore être affectée quand elle lance la demande. Ces essais ne mesurent ni la radio Wi-Fi physique ni une liaison entre deux opérateurs mobiles.

# Filiroh 0.6.2 · Vitesse des transferts

La préparation et la vérification ont été accélérées sur les deux postes. Sur ce PC, les dossiers de petits fichiers bénéficient des gains les plus réguliers. Sur Internet, le débit du relais public testé est resté inchangé malgré un démarrage plus court.

## Transferts Iroh en connexion directe

| Contenu utile | Débit en 0.6.1 | Débit en 0.6.2 | Gain de débit | Préparation en 0.6.1 → 0.6.2 | Essais plus rapides après acceptation |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 fichier de 64 Mio | 179,78 Mio/s | 185,82 Mio/s | +3,4 % | 39,21 → 23,99 ms | 7 sur 10 |
| 128 fichiers de 16 Kio | 9,85 Mio/s | 13,17 Mio/s | +33,7 % | 10,20 → 6,75 ms | 10 sur 10 |
| 64 fichiers de 256 Kio | 114,21 Mio/s | 146,80 Mio/s | +28,5 % | 10,52 → 6,46 ms | 10 sur 10 |
| 24 fichiers de 1 Mio | 165,49 Mio/s | 183,41 Mio/s | +10,8 % | 11,10 → 7,14 ms | 8 sur 10 |
| 3 fichiers de 24 Mio | 188,81 Mio/s | 197,77 Mio/s | +4,7 % | 35,11 → 20,66 ms | 6 sur 10 |

Les [100 transferts mesurés](mesures/0.6.2/direct-iroh.csv) utilisent deux points Iroh sur la boucle locale Windows, sans relais. Le même PC effectue les deux côtés du transfert. Le test mesure la capacité de traitement de l’application avec QUIC et le disque. Il ne mesure pas un Wi-Fi entre deux PC. Les petits écarts sur les gros fichiers varient d’un essai à l’autre.

Pour chaque jeu de données synthétiques, dix paires de transferts alternent l’ordre des versions après échauffement. Chaque version conserve sa propre connexion Iroh et ses fenêtres QUIC. Le banc utilise les modules de transfert de chaque version et reproduit le dialogue de récupération. Il vérifie le chemin de transport, le contenu et l’arborescence reçue. Les temps de clic, de découverte et de connexion initiale sont exclus.

- La préparation correspond à la lecture des sources et au calcul des empreintes avant la proposition.
- Le débit médian rapporte les octets utiles au temps de récupération complet, de la demande à la publication après relecture et contrôle BLAKE3. L’index est transmis mais exclu du volume utile. Les pourcentages utilisent les médianes avant arrondi.
- L’interface montre le débit courant sur deux secondes pendant le passage des octets. Ces valeurs peuvent dépasser le débit complet du tableau.

## Internet et latence

**Relais public Iroh.** Sur les [12 transferts avec relais imposé](mesures/0.6.2/relais-iroh.csv), le fichier de 768 Kio et le dossier de 12 fichiers de 64 Kio ont pris environ 16,9 s, soit **45,46 Kio/s** dans les deux versions. Trois paires par cas, une connexion commune, mêmes fenêtres QUIC de 0.6.2 et transports IP directs désactivés. Cette série compare les changements applicatifs, avant le dernier ajustement des réservations NTFS. Les données reçues ont toutes été vérifiées.

Le destinataire indique sa position de reprise dès sa demande. Le délai médian mesuré chez l’expéditeur entre sa réponse et la lecture de cette position est passé de 90,4 ms à 0,004 ms pour le fichier, et de 71,2 ms à 0,008 ms pour le dossier. Cela supprime une attente au démarrage sans augmenter le débit soutenu sur ce relais.

**Transport QUIC avec latence simulée.** Les [six essais de 32 Mio](mesures/0.6.2/latence-quic.csv) isolent le réglage des fenêtres. Le moteur QUIC noq 1.7.0 transmet les datagrammes en mémoire avec un délai imposé d’au moins 40 ms dans chaque sens. Les temps aller-retour mesurés en fin d’essai vont de 85 à 94 ms. La médiane passe de 6,504 à 9,184 Mio/s (+41,2 %). Les empreintes concordent. Ce test ne comprend ni disque, ni relais, ni réseau physique. Il indique l’effet possible sur une liaison rapide à forte latence. Le débit réel entre deux accès Internet reste à mesurer.

Dans les relevés, `old` et `061` désignent 0.6.1, `new` et `062` désignent 0.6.2. Les données sont exprimées en octets, les durées en millisecondes et les débits en Mio/s.

## Ressources et reprise

- Les fenêtres QUIC autorisent jusqu’à 8 Mio en réception par flux, avec un plafond de 32 Mio en réception et de 16 Mio en envoi par connexion. Chaque transfert garde au plus deux blocs de données de 256 Kio en attente entre disque et réseau.
- Les tâches de lecture et de calcul des empreintes se partagent quatre auxiliaires maximum. Les vérifications de la source avant envoi et du contenu enregistré après réception couvrent aussi le début des transferts repris.
- Pour éviter une réouverture et un nouveau marquage Windows, la réception peut garder ouverts jusqu’à 512 fichiers de 1 Mio ou moins, dans la limite de 32 Mio de contenu. Seuls les descripteurs sont conservés. Si le système refuse d’ajuster l’allocation à la taille reçue, le fichier est refermé.
- Le contrôle NTFS des 24 fichiers de 1 Mio relève un pic de 25 169 976 octets alloués sur les flux principaux, index et suivi compris. Pour un dossier contenant un seul fichier de 128 Mio, le pic observé est de 134 218 056 octets. Aucune seconde copie du contenu. La conversion d’une réception 0.6.0 interrompue à 95 Mio a bien conservé le préfixe et demandé seulement les 33 Mio restants.

# Filiroh 0.6.1 · Espace disque à la réception

## Pic d’espace occupé par les données

Sur ce PC Windows x64, la version 0.6.1 écrit chaque fichier dans le répertoire de réception puis le renomme après vérification. La version 0.6.0 conservait aussi un fichier temporaire aussi grand que le transfert.

| Contenu utile | Pic logique en 0.6.0 | Pic logique en 0.6.1 | Réduction |
| --- | ---: | ---: | ---: |
| 1 fichier de 128 Mio | 268 435 723 octets | 134 218 051 octets | 50,0 % |
| 8 fichiers de 8 Mio | 134 219 218 octets | 67 110 410 octets | 50,0 % |
| 512 fichiers de 4 Kio | 4 262 204 octets | 2 165 108 octets | 49,2 % |

En 0.6.1, le pic logique correspond au contenu utile, à l’index du dossier et à 56 octets de suivi. L’index dépend du nombre et de la longueur des chemins, avec une limite de 16 Mio. Le système de fichiers réserve aussi de la place pour ses métadonnées, les marques de provenance Windows et l’arrondi de chaque fichier à des blocs entiers. Des réservations provisoires sont possibles pendant l’écriture. Il faut donc laisser une marge, particulièrement pour les dossiers remplis de petits fichiers.

## Méthode de mesure

- Les deux versions ont reçu les mêmes données synthétiques via un flux duplex Tokio de 128 Kio sur ce PC. Les relevés incluent uniquement le répertoire de réception, avec les fichiers de travail et les fichiers définitifs. Le banc contrôle les octets reçus, les chemins, les sous-dossiers vides et l’absence de résidus.
- La mesure logique additionne les longueurs des flux principaux des fichiers, en dédoublonnant par volume et identifiant Windows. Un échantillonnage pendant le transfert est complété par des relevés aux étapes de renommage et de nettoyage.
- Les relevés d’allocation NTFS ont aussi confirmé la baisse. Pour le jeu de 128 Mio, les pics observés sur les flux principaux étaient d’environ 256,3 Mio en 0.6.0 et 128,0 Mio en 0.6.1. Ces valeurs physiques fluctuent selon les réservations du système et la fréquence d’échantillonnage.

## Anciennes réceptions et interruptions

Une ancienne réception commencée en 0.6.0 est convertie par blocs de 4 Mio. Le moteur libère les blocs déjà convertis au fur et à mesure. Sur NTFS, pour des réceptions de 128 Mio interrompues à 95 et 120 Mio, les essais de conversion ont utilisé respectivement 7 et 8 Mio supplémentaires pour les données, puis les expéditeurs ont repris aux décalages attendus. Seuls les 33 et 8 Mio manquants ont été retransmis.

Un essai local entre deux profils Iroh vérifie la pause au milieu d’un fichier de 64 Mio, la fermeture du destinataire, le redémarrage, la conservation de la destination et le nettoyage après refus. Un autre interrompt le classement des fichiers et le reprend sans retransmettre le contenu.

---

# Filiroh 0.6.0 · Dossiers et profils

## Préparation d’un dossier chez l’expéditeur

Temps médians sur ce PC Windows x64, en millisecondes. Les deux versions lisent les mêmes fichiers synthétiques sur le même disque. Après un échauffement, huit paires d’essais alternent la version qui passe en premier. Le code Rust est compilé avec le niveau d’optimisation 2 et deux travailleurs Tokio.

| Contenu du dossier | 0.5.1 | 0.6.0 | Temps économisé |
| --- | ---: | ---: | ---: |
| 512 fichiers de 256 à 258 octets | 59,28 ms | 40,75 ms | 31,3 % |
| 64 fichiers d’environ 64 Kio | 21,62 ms | 10,22 ms | 52,7 % |
| 1 fichier de 32 Mio et 53 octets | 67,93 ms | 23,28 ms | 65,7 % |

En 0.5.1, le chronomètre couvre la création et la synchronisation du ZIP puis le calcul de son empreinte. En 0.6.0, il couvre le parcours du dossier, le calcul des empreintes et la création de l’index. Sur le dernier jeu, la version 0.5.1 écrit 33 555 087 octets dans le cache du profil. La version 0.6.0 ne crée aucune copie de ce dossier chez l’expéditeur.

Ces chiffres concernent la préparation locale avec le cache système chaud. Ils excluent SQLite, l’interface, le réseau et la réception. En 0.6.0, le destinataire conservait le flux complet pendant la création du dossier. La version 0.6.1 supprime cette deuxième copie.

## Contrôles de fonctionnement

- Un test Windows OLE sur un bureau isolé a déposé ensemble un dossier et un fichier dans la zone de saisie de WebView2. L’application a proposé les deux éléments et préparé le dossier sans extension ZIP.
- Des profils temporaires ont échangé le dossier en diffusion privée et dans une discussion dont le créateur était déconnecté. Le test sur relais public Iroh a également contrôlé le contenu et la présence du sous-dossier vide.
- Les miniatures sont limitées à 24 Kio chacune. L’état de la fenêtre contient une empreinte par personne ayant une photo. Le moteur vérifie l’accès de l’interlocuteur et transmet les octets uniquement en cas de changement. Les essais couvrent le retrait après reconnexion et l’absence de renvoi en cas d’empreinte identique.
- Les essais utilisent plusieurs profils sur ce PC. Aucun essai manuel entre deux PC physiques n’a été réalisé.

---

# Filiroh 0.5.1 · Dépôt Windows et performances

## Vérification du glisser-déposer

La 0.5.0 désactivait le glisser-déposer de la fenêtre Tao. Cette option désactivait aussi l’initialisation OLE dont dépend l’enregistrement des cibles de WebView2. La [documentation Microsoft sur RegisterDragDrop](https://learn.microsoft.com/fr-fr/windows/win32/api/ole2/nf-ole2-registerdragdrop) précise la différence entre les initialisations COM et OLE pour cet appel.

Le test de régression a utilisé un bureau Windows isolé, une fenêtre WebView2 chargée avec le code de Filiroh et un profil temporaire. Une source automatisée a fourni à la fonction Windows `DoDragDrop` une sélection Shell contenant le dossier « Album » et le fichier « Été.txt ». La cible était le centre du champ d’écriture. Le geste manuel depuis l’Explorateur reste à vérifier.

| Version et cible | Effet OLE retourné | Résultat dans Filiroh |
| --- | --- | --- |
| 0.5.0, champ d’écriture | Aucun, code 0 | Dépôt refusé avant la confirmation |
| 0.5.1, champ d’écriture | Copie, code 1 | Une confirmation avec les deux éléments |
| 0.5.1, fenêtre parente | Copie, code 1 | Une confirmation avec les deux éléments |

Après validation dans la 0.5.1, les deux pièces jointes apparaissent et la préparation de « Album.zip » aboutit. Aucun fichier ne part avant confirmation. La sélection native reste limitée à un seul envoi.

## Préparation des dossiers

Filiroh réutilise les métadonnées fournies par Windows pendant le parcours du dossier, vérifie le fichier ouvert puis adapte le tampon de lecture à sa taille. Le test mesure la création du ZIP et le calcul de son empreinte sur le même PC. Les archives comparées sont identiques octet par octet.

| Contenu du dossier | 0.5.0 | 0.5.1 |
| --- | ---: | ---: |
| 512 petits fichiers d’environ 256 octets | 117,77 ms | 76,61 ms |
| 64 fichiers d’environ 64 Kio | 39,13 ms | 28,16 ms |
| 1 fichier de 32 Mio | 95,38 ms | 100,60 ms |

Chaque valeur est une médiane de huit essais alternés après échauffement. Pour les 512 petits fichiers, le pic des allocations Rust supplémentaires passe de 937 à 513 Kio. Sur le fichier unique de 32 Mio, la médiane est moins bonne et la 0.5.1 arrive en tête cinq fois sur huit. Aucun gain stable sur ce dernier cas.

## Progression d’un transfert dans une discussion de 2 000 messages

Le test fait varier la position d’un envoi dans une discussion contenant 1 999 messages et une pièce jointe. Lorsque seuls les compteurs évoluent, la 0.5.1 actualise les lignes concernées. Les changements de destinataires, de vue ou de contenu provoquent une actualisation complète.

| Mesure locale par actualisation | 0.5.0 | 0.5.1 |
| --- | ---: | ---: |
| Réponse JSON du moteur à la fenêtre | 862 330 octets | 118 octets |
| Préparation de cette réponse | 4,58 ms | 5,8 µs |

Trois séries par version, en alternant l’ordre. Chaque série comporte cinq passages de chauffe et quarante mesures. Les temps sont les médianes des médianes des séries. Ces chiffres dépendent du contenu et du nombre de transferts. Ils excluent l’affichage et le réseau.

Les 50 tests Rust passent, y compris les échanges via relais public Iroh. Un transfert complémentaire de 320 Mio entre profils Iroh locaux avec trois interfaces Chromium a confirmé les actualisations partielles dans les deux sens en l’absence du créateur de la discussion. Il reste à mesurer le débit entre deux PC physiques.

---

# Filiroh 0.4.1 · Performances sous Windows x64

Comparaison avec la version 0.4.0 sur le même PC. Les données sont synthétiques et les profils temporaires. Les durées dépendent du processeur, du disque et des autres tâches en cours. Les mesures du moteur, du rendu et des transferts sont indépendantes.

## Une discussion ouverte au repos

La fenêtre interroge toujours le moteur une fois par seconde. Elle lui transmet la dernière révision affichée. Si les données, la vue, les connexions et les compteurs de transfert restent identiques, le moteur se contente de confirmer cette révision. Pour une discussion de 2 000 messages, la réponse JSON locale passe de **1 141 751 à 35 octets** dans ce test. Sa taille varie légèrement avec le nombre de chiffres de la révision. Cette économie concerne les échanges internes au PC.

Sur trois profils Iroh locaux avec une discussion commune et des liaisons directes entre membres, les 60 interrogations mesurées pendant 20 secondes d’inactivité ont obtenu une réponse courte. Après cette attente, les deux membres ont détecté le départ du créateur, puis échangé des messages et un fichier.

## Temps de préparation des données

Le profil de mesure contient 150 contacts, 36 discussions de 25 membres, 2 000 messages de groupe, 2 000 messages privés et 100 diffusions à 50 destinataires. Le programme charge la vue demandée et produit le JSON destiné à l’interface. Ces mesures excluent le réseau, le passage par WebView2 et l’affichage.

| Vue | Complet en 0.4.0 | Complet en 0.4.1 | Inchangé en 0.4.0 | Inchangé en 0.4.1 |
| --- | ---: | ---: | ---: | ---: |
| Accueil | 2,88 ms | 1,25 ms | 2,80 ms | 2,7 µs |
| Conversation privée, 100 messages | 3,05 ms | 1,34 ms | 2,99 ms | 2,8 µs |
| Discussion, 2 000 messages | 11,69 ms | 6,14 ms | 11,70 ms | 2,7 µs |
| Diffusions, 5 000 destinataires cumulés | 27,76 ms | 12,23 ms | 26,91 ms | 2,6 µs |

Même en cas de changement, le moteur réduit les lectures SQLite en chargeant les participants ensemble et les informations communes d’une diffusion une seule fois par lot. Il sérialise directement les structures Rust sur un fil d’exécution du moteur. Une actualisation complète conserve la totalité du contenu visible et ajoute la révision.

Chaque scénario comporte 5 passages de chauffe puis 40 mesures. Les chiffres indiquent la médiane des médianes de trois exécutions par version, en alternant l’ordre de lancement. Le 95ᵉ percentile du chargement complet d’une discussion de 2 000 messages passe de 11,92 à 6,40 ms. La 0.4.0 utilisait la commande d’état suivie de la sérialisation JSON. La 0.4.1 utilise `App::state_json`.

Le **pic de mémoire résidente** médian du programme de mesure, profil de test inclus, passe de **32,06 à 28,43 Mio** selon le compteur Windows `PeakWorkingSetSize`. Ce programme s’exécute sans fenêtre et sans réseau. Il reste à mesurer la mémoire de l’application complète avec les processus WebView2.

## Mise à jour des messages à l’écran

L’interface vérifie quelles bulles ont changé avant de recréer leur contenu. Elle met à jour la jauge de transfert en place. Dans le scénario d’ajout, une ancienne bulle sort de la fenêtre pour conserver 2 000 messages affichés.

| Opération | 0.4.0 | 0.4.1 |
| --- | ---: | ---: |
| Conversation privée, progression d’un fichier | 146,3 ms | 3,0 ms |
| Conversation privée, ajout d’un message | 221,6 ms | 3,2 ms |
| Discussion à quatre, progression d’un fichier | 129,7 ms | 5,4 ms |
| Discussion à quatre, ajout d’un message | 265,4 ms | 4,9 ms |

Chromium 148.0.7778.96, fenêtre de 1 170 × 790 pixels. Deux passages de chauffe puis 15 mesures de `render()` avec lecture de la hauteur pour forcer le calcul de la mise en page. Les tableaux de messages sont préparés avant le chronomètre. Les médianes excluent la transmission, l’analyse JSON et le dessin final des pixels. Un second passage du scénario d’ajout en groupe donne 256,5 et 5,4 ms. Le premier affichage complet reste plus coûteux que l’ajout d’un message.

## Réception de fichiers

Les fragments courts sont regroupés dans le tampon de lecture existant. L’objectif est de réunir 128 Kio avec une attente de regroupement limitée à 40 ms. Les contrôles de taille et d’empreinte ainsi que la reprise d’une réception interrompue sont conservés.

| Essai local sur 8 Mio et 57 octets | 0.4.0 | 0.4.1 |
| --- | ---: | ---: |
| Réception par fragments de 1 360 octets | 140,67 ms | 26,39 ms |
| Réception par fragments de 16 Kio | 32,95 ms | 25,74 ms |
| Réception par fragments de 256 Kio | 26,07 ms | 26,52 ms |
| Envoi et réception par canal Tokio de 8 Kio | 52,82 ms | 34,61 ms |
| Même essai avec 32 Kio | 38,64 ms | 33,03 ms |
| Même essai avec 256 Kio | 32,08 ms | 31,52 ms |

Une chauffe puis six essais en alternance, avec comparaison octet par octet des fichiers produits. Les durées sont des médianes. Les petits fragments bénéficient le plus de ce changement. Pour les fragments de 256 Kio, la médiane augmente de 0,45 ms et chaque version est plus rapide trois fois sur six. Ces essais isolent le coût local de traitement. Le débit réel entre plusieurs ordinateurs en Wi-Fi ou par Internet reste à mesurer.

## Refaire les essais

Depuis le dossier des sources, avec les prérequis du [guide de construction](README.md#construction-sous-windows), les deux commandes suivantes utilisent la version courante. Chaque programme crée ses propres données dans un dossier temporaire.

```powershell
cargo run --release --locked --example mesurer
cargo run --release --locked --example fichiers
```

Le test de rendu nécessite Node.js, Playwright et son navigateur Chromium. La commande `node examples/rendu.cjs` produit le fichier `target/rendu.json`. On peut passer en argument le chemin du dossier `ui` d’une ancienne version pour la mesurer dans la même exécution.

Pour la validation fonctionnelle, `cargo test --release --locked -- --include-ignored` a réussi les 37 tests, y compris les échanges par relais Iroh public. Les vérifications supplémentaires avec trois interfaces Chromium couvrent le départ du créateur, la réception différée, la récupération du fichier après redémarrage, la concordance des auteurs et le retrait d’un membre. Les trois profils étaient sur un seul ordinateur. La sélection native de fichier était simulée dans cet essai.
