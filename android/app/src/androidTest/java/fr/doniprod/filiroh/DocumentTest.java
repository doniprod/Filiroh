package fr.doniprod.filiroh;

import android.Manifest;
import android.annotation.TargetApi;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.ProviderInfo;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.Build;
import android.os.CancellationSignal;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.DocumentsProvider;
import android.provider.OpenableColumns;
import android.util.Log;

import java.io.DataInputStream;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.util.Arrays;

/** Résultats de sélection synthétiques, sans accès à un document personnel. */
final class DocumentTest {
    private static final String AUTHORITY = "fr.doniprod.filiroh.test.documents";
    private static final byte[] FIRST = {0, 1, -1, 0, 13, 10};
    private static final byte[] SECOND = {35, 91, -128};

    static void run(Context target) throws Exception {
        Path root = Files.createTempDirectory(target.getCacheDir().toPath(), "documents-");
        try {
            File files = Files.createDirectory(root.resolve("prive")).toFile();
            File cache = Files.createDirectory(root.resolve("cache")).toFile();
            Context isolated = new ContextWrapper(target) {
                @Override public File getFilesDir() { return files; }
                @Override public File getCacheDir() { return cache; }
            };
            selectionResult();
            receivedPaths(isolated, root);
            sharing(target, isolated);
            viewing(target);
            contactPaths(target);
            if (Build.VERSION.SDK_INT >= 29) {
                selection(isolated, Files.createDirectory(root.resolve("saf")));
            } else {
                Log.w("DocumentTest", "Test des dossiers ignoré, ContentResolver.wrap requiert Android 10.");
            }
        } finally {
            remove(root);
        }
    }

    private static void remove(Path path) throws IOException {
        if (Files.isDirectory(path, LinkOption.NOFOLLOW_LINKS)) {
            try (var children = Files.newDirectoryStream(path)) {
                for (Path child : children) remove(child);
            }
        }
        Files.delete(path);
    }

    private static void check(boolean valid, String reason) {
        if (!valid) throw new AssertionError(reason);
    }

    private static void verify(Path file, byte[] bytes) throws IOException {
        check(Arrays.equals(Files.readAllBytes(file), bytes), "Octets différents — " + file);
    }

    private interface Attempt { void run() throws IOException; }

    private static void rejected(String reason, Attempt attempt) throws IOException {
        try {
            attempt.run();
        } catch (IOException expected) {
            return;
        }
        throw new AssertionError(reason);
    }

    private static void denyOpen(ContentResolver resolver, Uri uri, String mode) throws IOException {
        rejected("Accès inattendu en mode " + mode + " — " + uri, () -> {
            try (ParcelFileDescriptor file = resolver.openFileDescriptor(uri, mode)) {
                check(file != null, "Fournisseur indisponible");
            }
        });
    }

    /** Le vrai fournisseur est interrogé par son autorité déclarée dans le manifeste. */
    @SuppressWarnings("deprecation")
    private static void sharing(Context target, Context isolated) throws Exception {
        ContentResolver resolver = target.getContentResolver();
        Path inbox = target.getFilesDir().toPath().resolve("Recus");
        Files.createDirectories(inbox);
        check(!Files.isSymbolicLink(inbox), "Dossier de réception non sûr");
        Path source = Files.createTempFile(inbox, "interop-", " été.txt");
        try {
            Files.write(source, FIRST);
            Intent chooser = Documents.shareFile(target, source.toFile());
            Intent send = chooser.getParcelableExtra(Intent.EXTRA_INTENT);
            check(Intent.ACTION_CHOOSER.equals(chooser.getAction()) && send != null
                    && Intent.ACTION_SEND.equals(send.getAction()), "Intent de partage incorrect");
            Uri uri = send.getParcelableExtra(Intent.EXTRA_STREAM);
            Intent open = Documents.viewFile(Documents.receivedUri(target, source.toFile(), false));
            check(Intent.ACTION_VIEW.equals(open.getAction()) && uri.equals(open.getData())
                    && "text/plain".equals(open.getType())
                    && open.getFlags() == Intent.FLAG_GRANT_READ_URI_PERMISSION,
                    "L’ouverture doit accorder la lecture du seul fichier reçu");
            int grants = Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION;
            check(uri != null && uri.equals(send.getClipData().getItemAt(0).getUri())
                    && (send.getFlags() & grants) == Intent.FLAG_GRANT_READ_URI_PERMISSION
                    && "text/plain".equals(send.getType()) && send.getType().equals(resolver.getType(uri)),
                    "Lecture seule, URI ou type MIME incorrects");
            try (Cursor cursor = resolver.query(uri, null, null, null, null)) {
                check(cursor != null && cursor.getCount() == 1 && cursor.moveToFirst()
                        && cursor.getLong(cursor.getColumnIndexOrThrow(OpenableColumns.SIZE)) == FIRST.length
                        && source.getFileName().toString().equals(cursor.getString(
                                cursor.getColumnIndexOrThrow(OpenableColumns.DISPLAY_NAME))),
                        "Métadonnées de partage incorrectes");
            }
            try (DataInputStream in = new DataInputStream(resolver.openInputStream(uri))) {
                byte[] actual = new byte[FIRST.length];
                in.readFully(actual);
                check(Arrays.equals(FIRST, actual) && in.read() == -1, "Contenu partagé incorrect");
            }
            File outbox = new File(isolated.getFilesDir(), "EnvoisAndroid");
            String[] imported = Documents.importFiles(isolated, new Intent().setData(uri), outbox);
            check(imported.length == 1, "Sélection simple incorrecte");
            verify(new File(imported[0]).toPath(), FIRST);
            verify(Documents.importPhoto(isolated, uri).toPath(), FIRST);
            denyOpen(resolver, uri, "w");
            denyOpen(resolver, uri, "rw");
            denyOpen(resolver, uri.buildUpon().path("").appendPath("./" + source.getFileName()).build(), "r");
            rejected("Partage accepté hors de Recus", () -> Documents.shareFile(target, new File(imported[0])));
            verify(source, FIRST);
            Path partial = Files.createTempFile(inbox, ".filiroh-", ".part");
            try {
                rejected("Partage d’un transfert incomplet", () -> Documents.shareFile(target, partial.toFile()));
                denyOpen(resolver, uri.buildUpon().path("").appendPath(partial.getFileName().toString()).build(), "r");
            } finally {
                Files.delete(partial);
            }
        } finally {
            Files.delete(source);
        }
    }

    private static void viewing(Context target) throws IOException {
        ContentResolver resolver = target.getContentResolver();
        File folder = new File(Documents.downloads(), "Photos #été (1)");
        Intent view = Documents.viewFolder(folder);
        check(Intent.ACTION_VIEW.equals(view.getAction()) && Document.MIME_TYPE_DIR.equals(view.getType())
                && view.getFlags() == 0 && "com.android.externalstorage.documents".equals(view.getData().getAuthority())
                && "primary:Download/Filiroh/Photos #été (1)".equals(DocumentsContract.getDocumentId(view.getData())),
                "La cible du gestionnaire de fichiers est incorrecte");
        Path inbox = target.getFilesDir().toPath().resolve("Recus");
        Path root = Files.createTempDirectory(inbox, "interop-");
        try {
            Path folderPath = Files.createDirectory(root.resolve("Été & 100%"));
            Path image = Files.write(folderPath.resolve("photo #1.PNG"), SECOND);
            Uri tree = Documents.receivedUri(target, root.toFile(), true);
            Uri sub = tree.buildUpon().appendPath(folderPath.getFileName().toString()).build();
            Uri file = sub.buildUpon().appendPath(image.getFileName().toString()).build();
            check(ReceivedProvider.resolve(target, sub, true).equals(folderPath.toFile())
                    && "image/png".equals(Documents.viewFile(file).getType()),
                    "Nom du sous-dossier ou type perdu");
            try (DataInputStream in = new DataInputStream(resolver.openInputStream(file))) {
                byte[] actual = new byte[SECOND.length];
                in.readFully(actual);
                check(Arrays.equals(SECOND, actual) && in.read() == -1, "Fichier imbriqué incorrect");
            }
            denyOpen(resolver, file, "rw");
            denyOpen(resolver, tree, "r");
            denyOpen(resolver, sub, "r");
            denyOpen(resolver, sub.buildUpon().appendPath("../Été & 100%/photo #1.PNG").build(), "r");
            denyOpen(resolver, sub.buildUpon().appendPath("..").appendPath("Été & 100%").appendPath("photo #1.PNG").build(), "r");
            Files.createSymbolicLink(root.resolve("lien"), folderPath);
            denyOpen(resolver, tree.buildUpon().appendPath("lien").appendPath("photo #1.PNG").build(), "r");
            Files.delete(image);
            denyOpen(resolver, file, "r");
        } finally {
            remove(root);
        }
    }

    @SuppressWarnings("deprecation")
    private static void contactPaths(Context context) throws Exception {
        ContentResolver resolver = context.getContentResolver();
        File parent = new File(Documents.downloads(), "Marc & Éva (2)");
        File publicTree = new File(parent, "Photos #été (1)");
        Intent view = Documents.viewFolder(publicTree);
        check("primary:Download/Filiroh/Marc & Éva (2)/Photos #été (1)"
                        .equals(DocumentsContract.getDocumentId(view.getData())),
                "Sous-dossier public du contact perdu");
        check(!Documents.isPublic(new File(publicTree, "autre")), "Trop de niveaux publics autorisés");
        Path inbox = context.getFilesDir().toPath().resolve("Recus");
        Path contact = Files.createTempDirectory(inbox, "interop-Éva (1)-");
        try {
            Path file = Files.write(contact.resolve("photos #1.txt"), SECOND);
            Intent share = Documents.shareFile(context, file.toFile()).getParcelableExtra(Intent.EXTRA_INTENT);
            Uri uri = share.getParcelableExtra(Intent.EXTRA_STREAM);
            check(ReceivedProvider.resolve(context, uri, false).equals(file.toFile()), "Mauvais contact partagé");
            try (DataInputStream in = new DataInputStream(resolver.openInputStream(uri))) {
                byte[] actual = new byte[SECOND.length];
                in.readFully(actual);
                check(Arrays.equals(actual, SECOND) && in.read() == -1, "Contenu du contact incorrect");
            }
            denyOpen(resolver, uri, "rw");
            Path folder = Files.createDirectory(contact.resolve("Arbre"));
            Path child = Files.write(folder.resolve("notes.txt"), FIRST);
            Uri tree = Documents.receivedUri(context, Documents.received(context, folder.toFile(), true), true);
            Uri leaf = tree.buildUpon().appendPath("notes.txt").build();
            check(ReceivedProvider.resolve(context, leaf, false).equals(child.toFile()),
                    "Lecture imbriquée du contact incorrecte");
            rejected("Une réception sous deux niveaux de contact a été acceptée",
                    () -> Documents.received(context, child.toFile(), false));
            Path partial = Files.write(contact.resolve(".filiroh-test.part"), FIRST);
            denyOpen(resolver, Documents.receivedUri(context, partial.toFile(), false), "r");
        } finally {
            remove(contact);
        }
    }

    private static Intent multiple(String first, String second) {
        ClipData clip = ClipData.newRawUri("test", DocumentsContract.buildDocumentUri(AUTHORITY, first));
        clip.addItem(new ClipData.Item(DocumentsContract.buildDocumentUri(AUTHORITY, second)));
        Intent result = new Intent();
        result.setClipData(clip);
        return result;
    }

    private static void selectionResult() throws IOException {
        Uri expected = DocumentsContract.buildDocumentUri(AUTHORITY, "Sortie/été.txt");
        check(expected.equals(Documents.resultUri(new Intent().setData(expected))), "URI principale perdue");
        Intent single = new Intent();
        single.setClipData(ClipData.newRawUri("test", expected));
        check(expected.equals(Documents.resultUri(single)), "URI unique dans ClipData perdue");
        rejected("Plusieurs destinations acceptées", () ->
                Documents.resultUri(multiple("Sortie/a.txt", "Sortie/b.txt")));
    }

    private static void receivedPaths(Context isolated, Path root) throws IOException {
        Path files = isolated.getFilesDir().toPath();
        Path inbox = Files.createDirectory(files.resolve("Recus"));
        Path source = Files.write(inbox.resolve("original.bin"), FIRST);
        // Android peut présenter la racine privée sous un autre chemin que celui du moteur.
        File alias = Files.createSymbolicLink(root.resolve("alias-prive"), files).toFile();
        Context viaAlias = new ContextWrapper(isolated) {
            @Override public File getFilesDir() { return alias; }
        };
        File canonical = source.toFile().getCanonicalFile();
        File valid = Documents.received(viaAlias, canonical, false);
        check(valid.getCanonicalFile().equals(canonical), "Chemin canonique du fichier reçu perdu");
        Path link = Files.createSymbolicLink(inbox.resolve("lien.bin"), source);
        rejected("Lien symbolique accepté en réception", () ->
                Documents.received(isolated, link.toFile(), false));
        Path contact = Files.createDirectory(inbox.resolve("Éva"));
        File child = Files.write(contact.resolve("original.bin"), SECOND).toFile();
        check(Documents.received(viaAlias, child, false).getCanonicalFile().equals(child.getCanonicalFile()),
                "Alias de la racine du contact perdu");
        Path redirect = Files.createSymbolicLink(inbox.resolve("redirigé"), contact);
        rejected("Lien de dossier de contact accepté", () ->
                Documents.received(isolated, redirect.resolve("original.bin").toFile(), false));
        rejected("Traversée du dossier de contact acceptée", () ->
                Documents.received(isolated, contact.resolve("../original.bin").toFile(), false));
        Path partial = Files.createDirectory(inbox.resolve(".filiroh-arbre.part"));
        File item = Files.write(partial.resolve("partiel.txt"), FIRST).toFile();
        rejected("Dossier incomplet traité comme contact", () -> Documents.received(isolated, item, false));
        verify(source, FIRST);
    }

    private static void verifyTree(Path dir) throws IOException {
        verify(dir.resolve("notes.txt"), FIRST);
        verify(dir.resolve("Été/notes.txt"), SECOND);
        verify(dir.resolve("zéro.bin"), new byte[0]);
        check(Files.isDirectory(dir.resolve("vide")), "Dossier vide absent");
    }

    @TargetApi(29)
    private static void selection(Context isolated, Path saf) throws Exception {
        // Fournisseur local, jamais enregistré ni accessible à un autre processus.
        TestProvider provider = new TestProvider(saf);
        ProviderInfo info = new ProviderInfo();
        info.authority = AUTHORITY;
        info.exported = info.grantUriPermissions = true;
        info.readPermission = info.writePermission = Manifest.permission.MANAGE_DOCUMENTS;
        provider.attachInfo(isolated, info);
        ContentResolver resolver = ContentResolver.wrap(provider);
        Context context = new ContextWrapper(isolated) {
            @Override public ContentResolver getContentResolver() { return resolver; }
        };
        Path input = Files.createDirectory(saf.resolve("Source"));
        Files.createDirectory(input.resolve("Été"));
        Files.createDirectory(input.resolve("vide"));
        Files.createFile(input.resolve("zéro.bin"));
        Files.write(input.resolve("notes.txt"), FIRST);
        Files.write(input.resolve("Été/notes.txt"), SECOND);
        File outbox = new File(context.getFilesDir(), "EnvoisAndroid");
        String[] files = Documents.importFiles(context, multiple("Source/notes.txt", "Source/Été/notes.txt"), outbox);
        check(files.length == 2 && !files[0].equals(files[1]), "Fichiers homonymes écrasés");
        verify(new File(files[0]).toPath(), FIRST);
        verify(new File(files[1]).toPath(), SECOND);
        Uri tree = DocumentsContract.buildTreeDocumentUri(AUTHORITY, "Source");
        Path imported = new File(Documents.importTree(context, tree, outbox)).toPath();
        verifyTree(imported);
        Path inbox = Files.createDirectories(context.getFilesDir().toPath().resolve("Recus"));
        Path received = Files.move(imported, inbox.resolve("Source"));
        Path destination = Files.createDirectory(saf.resolve("Sortie"));
        Path attachment = Files.write(inbox.resolve("pièce jointe.txt"), SECOND);
        Path saved = Files.write(destination.resolve("copie.txt"), FIRST);
        Uri saveAs = DocumentsContract.buildDocumentUri(AUTHORITY, "Sortie/copie.txt");
        Documents.exportFile(context, attachment.toFile(), saveAs);
        verify(saved, SECOND);
        verify(attachment, SECOND);
        rejected("Export accepté hors de Recus", () -> Documents.exportFile(context, new File(files[0]), saveAs));
        verify(saved, SECOND);
        Path empty = Files.createFile(inbox.resolve("vide.bin"));
        Documents.exportFile(context, empty.toFile(), saveAs);
        verify(saved, new byte[0]);
        Path fallback = Files.createFile(destination.resolve("simple.txt"));
        Documents.exportFile(context, attachment.toFile(),
                DocumentsContract.buildDocumentUri(AUTHORITY, "Sortie/simple.txt"));
        check(provider.rejectedTruncate && provider.simpleWrites == 1, "Repli de wt vers w incorrect");
        verify(fallback, SECOND);
        Files.createFile(destination.resolve("incomplet.txt"));
        Uri incomplete = DocumentsContract.buildDocumentUri(AUTHORITY, "Sortie/incomplet.txt");
        rejected("Copie tronquée annoncée comme terminée", () ->
                Documents.exportFile(context, attachment.toFile(), incomplete));
        check(provider.reportedTruncation, "Taille de la copie absente du contrôle final");
        verify(attachment, SECOND);
        Files.createDirectory(destination.resolve("Source"));
        Path old = Files.write(destination.resolve("Source/existant.txt"), FIRST);
        Documents.exportTree(context, received.toFile(), DocumentsContract.buildTreeDocumentUri(AUTHORITY, "Sortie"));
        verifyTree(destination.resolve("Source (1)"));
        verifyTree(received);
        verify(old, FIRST);
        String prefs = "test-contact-" + java.util.UUID.randomUUID();
        Context test = new ContextWrapper(context) {
            @Override public SharedPreferences getSharedPreferences(String name, int mode) {
                return super.getSharedPreferences(prefs, mode);
            }
        };
        try {
            Path contact = Files.createDirectory(inbox.resolve("Léo"));
            Path original = Files.createDirectory(destination.resolve("Léo"));
            Path preserved = Files.write(original.resolve("ancien.txt"), SECOND);
            File note = Files.write(contact.resolve("notes.txt"), FIRST).toFile();
            File album = Files.move(received, contact.resolve("Album")).toFile();
            Uri target = DocumentsContract.buildDocumentUriUsingTree(
                    DocumentsContract.buildTreeDocumentUri(AUTHORITY, "Sortie"), "Sortie");
            check("Léo (1)/notes.txt".equals(new Documents(test, inbox.toFile()).exportByContact(test, note, target)),
                    "Fusion avec un ancien dossier du même nom");
            check("Léo (1)/Album".equals(new Documents(test, inbox.toFile()).exportByContact(test, album, target)),
                    "Le dossier du contact n’a pas été réutilisé");
            check("Léo (1)/notes (1).txt".equals(new Documents(test, inbox.toFile()).exportByContact(test, note, target)),
                    "Doublon mal nommé dans le sous-dossier");
            verify(preserved, SECOND);
            verifyTree(destination.resolve("Léo (1)/Album"));
            verify(destination.resolve("Léo (1)/notes.txt"), FIRST);
            verify(destination.resolve("Léo (1)/notes (1).txt"), FIRST);
            Documents.exportFile(test, note, saveAs);
            verify(saved, FIRST);
        } finally {
            context.deleteSharedPreferences(prefs);
        }

        String[] batches = batches(outbox);
        Files.write(saf.resolve("tronqué.bin"), FIRST);
        rejected("Fichier tronqué accepté", () ->
                Documents.importFiles(context, multiple("Source/notes.txt", "tronqué.bin"), outbox));
        Files.createFile(input.resolve("CON.txt"));
        rejected("Nom réservé Windows accepté", () -> Documents.importTree(context, tree, outbox));
        check(Arrays.equals(batches, batches(outbox)), "Import incomplet laissé dans EnvoisAndroid");
        verify(new File(files[0]).toPath(), FIRST);
    }

    private static String[] batches(File outbox) throws IOException {
        String[] names = outbox.list();
        if (names == null) throw new IOException("Sélections inaccessibles");
        Arrays.sort(names);
        return names;
    }

    /** Chaque identifiant est un chemin relatif à la racine éphémère. */
    private static final class TestProvider extends DocumentsProvider {
        private final Path root;
        private boolean rejectedTruncate;
        private int simpleWrites;
        private boolean reportedTruncation;
        TestProvider(Path root) { this.root = root; }
        @Override public boolean onCreate() { return true; }
        @Override public Cursor queryRoots(String[] projection) {
            return new MatrixCursor(projection == null ? new String[]{DocumentsContract.Root.COLUMN_ROOT_ID} : projection);
        }
        @Override public boolean isChildDocument(String parent, String child) {
            return child.startsWith(parent + "/");
        }

        private Path path(String id) throws FileNotFoundException {
            Path file = root.resolve(id).normalize();
            if (!file.startsWith(root)) throw new FileNotFoundException(id);
            return file;
        }

        private void add(MatrixCursor cursor, Path file) throws FileNotFoundException {
            String id = root.relativize(file).toString();
            if (!Files.exists(file)) throw new FileNotFoundException(id);
            boolean folder = Files.isDirectory(file);
            MatrixCursor.RowBuilder row = cursor.newRow();
            for (String column : cursor.getColumnNames()) {
                switch (column) {
                    case Document.COLUMN_DOCUMENT_ID: row.add(id); break;
                    case Document.COLUMN_DISPLAY_NAME: row.add(file.getFileName().toString()); break;
                    case Document.COLUMN_MIME_TYPE: row.add(folder ? Document.MIME_TYPE_DIR : "application/octet-stream"); break;
                    case Document.COLUMN_SIZE:
                        if (folder || id.contains("/Été/")) row.add(null);
                        else if (id.equals("Sortie/incomplet.txt") && file.toFile().length() > 0) {
                            // Le fournisseur annonce un octet manquant après la fermeture du flux.
                            reportedTruncation = true;
                            row.add(file.toFile().length() - 1);
                        }
                        else row.add(file.toFile().length() + (id.equals("tronqué.bin") ? 1 : 0));
                        break;
                    default: row.add(null);
                }
            }
        }

        @Override public Cursor queryDocument(String id, String[] projection) throws FileNotFoundException {
            MatrixCursor cursor = new MatrixCursor(projection != null ? projection : new String[]{
                    Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
                    Document.COLUMN_SIZE, Document.COLUMN_FLAGS});
            add(cursor, path(id));
            return cursor;
        }

        @Override public Cursor queryChildDocuments(String id, String[] projection, String order)
                throws FileNotFoundException {
            File[] files = path(id).toFile().listFiles();
            if (files == null) throw new FileNotFoundException(id);
            MatrixCursor cursor = new MatrixCursor(projection);
            for (File file : files) add(cursor, file.toPath());
            return cursor;
        }

        @Override public ParcelFileDescriptor openDocument(String id, String mode, CancellationSignal signal)
                throws FileNotFoundException {
            if (id.equals("Sortie/simple.txt") && !"r".equals(mode)) {
                if ("wt".equals(mode)) {
                    rejectedTruncate = true;
                    throw new FileNotFoundException("Ce fournisseur accepte uniquement le mode w.");
                }
                check(rejectedTruncate && "w".equals(mode), "Le mode wt doit être essayé en premier");
                simpleWrites++;
            } else {
                check("r".equals(mode) || "wt".equals(mode), "Mode de copie incorrect — " + mode);
            }
            return ParcelFileDescriptor.open(path(id).toFile(), ParcelFileDescriptor.parseMode(mode));
        }

        @Override public String createDocument(String parent, String type, String label) throws FileNotFoundException {
            String id = parent + "/" + label;
            File file = path(id).toFile();
            try {
                if (Document.MIME_TYPE_DIR.equals(type) ? file.mkdir() : file.createNewFile()) return id;
            } catch (IOException error) {
                throw new FileNotFoundException(error.getMessage());
            }
            throw new FileNotFoundException("Élément déjà présent — " + id);
        }
    }
}
