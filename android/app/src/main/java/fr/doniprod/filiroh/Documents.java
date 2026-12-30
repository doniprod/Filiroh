package fr.doniprod.filiroh;

import android.content.ClipData;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.InterruptedIOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.regex.Pattern;

/** Passerelle SAF. Toutes les copies sont exécutées hors du thread d'affichage. */
final class Documents {
    private static final long MIB = 1024L * 1024;
    private static final long PHOTO_LIMIT = 20 * MIB;
    private static final int MAX_ENTRIES = 100_000, MAX_DEPTH = 64;
    private static final Pattern UNSAFE = Pattern.compile(
            "[\\p{Cc}/\\\\:*?\"<>|\\x{061C}\\x{200E}\\x{200F}\\x{2028}-\\x{202E}\\x{2066}-\\x{2069}]");
    private static final Pattern DEVICE = Pattern.compile(
            "(?:con|conin\\$|conout\\$|prn|aux|nul|(?:com|lpt)[0-9¹²³])\\s*(?:\\..*)?");
    private static final String[] DETAIL = {
            Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME,
            Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE
    };

    private final ContentResolver resolver;
    private final byte[] buffer = new byte[256 * 1024];
    private final Set<String> ancestors = new HashSet<>();
    private long remaining;
    private int entries;
    private long nameBytes;

    private Documents(Context context, File storage) {
        resolver = context.getContentResolver();
        // Le fichier peut être distant, de taille inconnue ou en cours de modification.
        // Ne pas consommer les derniers blocs nécessaires à la base locale.
        remaining = Math.max(0, storage.getUsableSpace() - 8 * MIB);
    }

    private static Uri document(Uri uri) throws IOException {
        if (uri == null || !ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())
                || uri.getAuthority() == null) {
            throw new IOException("Sélection Android invalide.");
        }
        return uri;
    }

    private static Uri root(Uri tree) throws IOException {
        if (!DocumentsContract.isTreeUri(document(tree))) {
            throw new IOException("Choisissez un dossier dans le sélecteur Android.");
        }
        return DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree));
    }

    // Un nom SAF provient d'un fournisseur de documents, jamais d'un chemin fiable.
    // Refuser plutôt que renommer silencieusement les caractères interdits par Windows.
    private static String name(String raw) throws IOException {
        if (raw != null && !raw.isEmpty() && raw.length() <= 240
                && raw.getBytes(StandardCharsets.UTF_8).length <= 255
                && !raw.startsWith(" ") && !raw.endsWith(" ") && !raw.endsWith(".")
                && !UNSAFE.matcher(raw).find() && StandardCharsets.UTF_8.newEncoder().canEncode(raw)) {
            String lower = raw.toLowerCase(Locale.ROOT);
            if (!DEVICE.matcher(lower).matches()
                    && !(lower.startsWith(".filiroh-") && lower.endsWith(".part"))) return raw;
        }
        throw new IOException("Nom incompatible avec Windows ou Android. Renommez l’élément puis réessayez.");
    }

    private Cursor query(Uri uri, String... columns) throws IOException {
        Cursor c = resolver.query(uri, columns, null, null, null);
        if (c == null) throw new IOException("Le fournisseur de fichiers ne répond pas.");
        if (c.getExtras().getBoolean(DocumentsContract.EXTRA_LOADING)
                || c.getExtras().getString(DocumentsContract.EXTRA_ERROR) != null) {
            c.close();
            throw new IOException("Le dossier n’est pas encore entièrement disponible.");
        }
        return c;
    }

    private static File batch(Context context, File outbox) throws IOException {
        File expected = new File(context.getFilesDir(), "EnvoisAndroid");
        if (!expected.equals(outbox.getAbsoluteFile()) || Files.isSymbolicLink(outbox.toPath())) {
            throw new IOException("Emplacement d’import invalide.");
        }
        Files.createDirectories(outbox.toPath());
        return Files.createTempDirectory(outbox.toPath(), "selection-").toFile();
    }

    // Appelé uniquement sur le répertoire privé neuf de la sélection ayant échoué.
    private static void discardBatch(File item) {
        if (Files.isDirectory(item.toPath(), LinkOption.NOFOLLOW_LINKS)) {
            File[] files = item.listFiles();
            if (files != null) for (File child : files) discardBatch(child);
        }
        item.delete();
    }

    private long copy(InputStream input, OutputStream output, long limit, String error) throws IOException {
        if (input == null || output == null) throw new IOException("Le fichier n’est pas accessible.");
        long count = 0;
        for (int n; (n = input.read(buffer)) != -1;) {
            if (Thread.currentThread().isInterrupted()) throw new InterruptedIOException("Copie interrompue.");
            if (n > limit - count) throw new IOException(error);
            output.write(buffer, 0, n);
            count += n;
        }
        return count;
    }

    private void save(Uri uri, File local, long declared) throws IOException {
        String full = "Espace insuffisant pour préparer la sélection sur ce téléphone.";
        if (declared > remaining) throw new IOException(full);
        try (InputStream in = resolver.openInputStream(uri);
             OutputStream out = Files.newOutputStream(local.toPath(), StandardOpenOption.CREATE_NEW)) {
            long copied = copy(in, out, remaining, full);
            if (declared >= 0 && declared != copied) {
                throw new IOException("Le fichier a changé pendant sa lecture. Sélectionnez-le à nouveau.");
            }
            remaining -= copied;
        }
    }

    static File importPhoto(Context context, Uri uri) throws IOException {
        Documents importer = new Documents(context, context.getCacheDir());
        File photo = File.createTempFile("photo-", ".tmp", context.getCacheDir());
        boolean ok = false;
        try {
            try (InputStream in = importer.resolver.openInputStream(document(uri));
                 OutputStream out = Files.newOutputStream(photo.toPath())) {
                importer.copy(in, out, PHOTO_LIMIT, "La photo doit faire au maximum 20 Mio.");
            }
            ok = true;
            return photo;
        } finally {
            if (!ok) photo.delete();
        }
    }

    static String[] importFiles(Context context, Intent result, File outbox) throws IOException {
        ClipData clip = result.getClipData();
        int count = clip == null ? 1 : clip.getItemCount();
        if (count < 1 || count > 32) throw new IOException("Choisissez de 1 à 32 fichiers.");
        File batch = batch(context, outbox);
        boolean ok = false;
        try {
            Documents importer = new Documents(context, batch);
            String[] paths = new String[count];
            for (int i = 0; i < count; i++) {
                Uri uri = document(clip == null ? result.getData() : clip.getItemAt(i).getUri());
                String label;
                long size;
                try (Cursor c = importer.query(uri, OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)) {
                    if (!c.moveToFirst()) throw new IOException("Fichier indisponible.");
                    label = name(c.getString(c.getColumnIndexOrThrow(OpenableColumns.DISPLAY_NAME)));
                    int column = c.getColumnIndex(OpenableColumns.SIZE);
                    size = column < 0 || c.isNull(column) ? -1 : c.getLong(column);
                }
                // Deux sélections distinctes peuvent porter exactement le même nom.
                Path parent = Files.createDirectory(batch.toPath().resolve(Integer.toString(i)));
                File local = parent.resolve(label).toFile();
                importer.save(uri, local, size);
                paths[i] = local.getAbsolutePath();
            }
            ok = true;
            return paths;
        } finally {
            if (!ok) discardBatch(batch);
        }
    }

    static String importTree(Context context, Uri tree, File outbox) throws IOException {
        Uri selected = root(tree);
        File batch = batch(context, outbox);
        boolean ok = false;
        try {
            Documents importer = new Documents(context, batch);
            String label;
            try (Cursor c = importer.query(selected, Document.COLUMN_DISPLAY_NAME)) {
                if (!c.moveToFirst()) throw new IOException("Dossier indisponible.");
                label = name(c.getString(0));
            }
            File local = Files.createDirectory(batch.toPath().resolve(label)).toFile();
            importer.readTree(tree, DocumentsContract.getTreeDocumentId(tree), local, 0, 0);
            ok = true;
            return local.getAbsolutePath();
        } finally {
            if (!ok) discardBatch(batch);
        }
    }

    private void readTree(Uri tree, String parent, File local, int depth, int prefix) throws IOException {
        if (!ancestors.add(parent)) throw new IOException("Boucle détectée dans le dossier sélectionné.");
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, parent);
        Set<String> names = new HashSet<>();
        List<String[]> folders = new ArrayList<>();
        try (Cursor c = query(children, DETAIL)) {
            int idColumn = c.getColumnIndexOrThrow(Document.COLUMN_DOCUMENT_ID);
            int nameColumn = c.getColumnIndexOrThrow(Document.COLUMN_DISPLAY_NAME);
            int mimeColumn = c.getColumnIndexOrThrow(Document.COLUMN_MIME_TYPE);
            int sizeColumn = c.getColumnIndex(Document.COLUMN_SIZE);
            while (c.moveToNext()) {
                if (++entries > MAX_ENTRIES || depth >= MAX_DEPTH) {
                    throw new IOException("Dossier trop grand. Limite de 100 000 éléments et 64 niveaux.");
                }
                String id = c.getString(idColumn);
                String label = name(c.getString(nameColumn));
                File file = new File(local, label);
                nameBytes += prefix + label.getBytes(StandardCharsets.UTF_8).length;
                if (nameBytes > 16 * MIB || file.getAbsolutePath().getBytes(StandardCharsets.UTF_8).length >= 4096) {
                    throw new IOException("Chemins trop longs. Envoyez les sous-dossiers séparément.");
                }
                if (!names.add(label.toLowerCase(Locale.ROOT))) {
                    throw new IOException("Deux éléments du dossier portent le même nom sous Windows.");
                }
                if (id == null || id.isEmpty()) throw new IOException("Fichier sans identifiant.");
                if (Document.MIME_TYPE_DIR.equals(c.getString(mimeColumn))) {
                    Files.createDirectory(file.toPath());
                    folders.add(new String[]{id, label});
                } else {
                    long size = sizeColumn < 0 || c.isNull(sizeColumn) ? -1 : c.getLong(sizeColumn);
                    save(DocumentsContract.buildDocumentUriUsingTree(tree, id), file, size);
                }
            }
        }
        // Fermer le curseur avant la descente, même pour les dossiers profonds.
        for (String[] folder : folders) {
            readTree(tree, folder[0], new File(local, folder[1]), depth + 1,
                    prefix + folder[1].getBytes(StandardCharsets.UTF_8).length + 1);
        }
        ancestors.remove(parent);
    }

    static String mime(String filename) {
        int dot = filename.lastIndexOf('.');
        String type = dot < 0 ? null : MimeTypeMap.getSingleton()
                .getMimeTypeFromExtension(filename.substring(dot + 1).toLowerCase(Locale.ROOT));
        return type == null ? "application/octet-stream" : type;
    }

    // Le moteur ne publie que des fichiers ou dossiers de premier niveau.
    static File received(Context context, File source, boolean folder) throws IOException {
        File root = new File(context.getFilesDir(), "Recus");
        String lower = source.getName().toLowerCase(Locale.ROOT);
        if (!root.equals(source.getAbsoluteFile().getParentFile())
                || (lower.startsWith(".filiroh-") && lower.endsWith(".part"))
                || Files.isSymbolicLink(root.toPath()) || Files.isSymbolicLink(source.toPath())
                || !source.getCanonicalFile().getParentFile().equals(root.getCanonicalFile())
                || !(folder ? source.isDirectory() : source.isFile())) {
            throw new IOException("Cet élément reçu n’est plus disponible.");
        }
        return source;
    }

    static Intent shareFile(Context context, File source) throws IOException {
        File file = received(context, source, false);
        Uri uri = new Uri.Builder().scheme(ContentResolver.SCHEME_CONTENT)
                .authority(context.getPackageName() + ".received").appendPath(file.getName()).build();
        Intent send = new Intent(Intent.ACTION_SEND).setType(mime(file.getName()))
                .putExtra(Intent.EXTRA_STREAM, uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        send.setClipData(ClipData.newRawUri(file.getName(), uri));
        return Intent.createChooser(send, "Partager ou enregistrer le fichier");
    }

    static void exportFile(Context context, File source, Uri destination) throws IOException {
        Documents exporter = new Documents(context, context.getFilesDir());
        exporter.writeFile(received(context, source, false), document(destination));
    }

    static void exportTree(Context context, File source, Uri targetTree) throws IOException {
        File folder = received(context, source, true);
        Uri target = root(targetTree);
        Documents exporter = new Documents(context, context.getFilesDir());
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(
                targetTree, DocumentsContract.getTreeDocumentId(targetTree));
        Set<String> existing = new HashSet<>();
        try (Cursor c = exporter.query(children, Document.COLUMN_DISPLAY_NAME)) {
            while (c.moveToNext()) {
                if (!c.isNull(0)) existing.add(c.getString(0).toLowerCase(Locale.ROOT));
            }
        }
        String label = folder.getName();
        for (int i = 1; existing.contains(label.toLowerCase(Locale.ROOT)); i++) {
            label = folder.getName() + " (" + i + ")";
        }
        try {
            exporter.writeTree(folder, target, label, 0);
        } catch (IOException e) {
            // Aucun effacement récursif dans une destination gérée par un tiers.
            throw new IOException("Export interrompu. Vérifiez la copie de « " + label
                    + " ». Le dossier reçu reste dans Filiroh.", e);
        }
    }

    private void writeTree(File source, Uri parent, String label, int depth) throws IOException {
        if (depth > MAX_DEPTH || ++entries > MAX_ENTRIES + 1 || Files.isSymbolicLink(source.toPath())) {
            throw new IOException("Arborescence de réception incorrecte.");
        }
        boolean folder = source.isDirectory();
        if (!folder && !source.isFile()) throw new IOException("Fichier reçu introuvable.");
        String type = folder ? Document.MIME_TYPE_DIR : mime(label);
        Uri created = DocumentsContract.createDocument(resolver, parent, type, label);
        if (created == null || created.equals(parent)) throw new IOException("Création impossible dans ce dossier.");
        if (folder) {
            File[] children = source.listFiles();
            if (children == null) throw new IOException("Lecture du dossier reçu impossible.");
            for (File child : children) writeTree(child, created, child.getName(), depth + 1);
        } else {
            writeFile(source, created);
        }
    }

    private void writeFile(File source, Uri destination) throws IOException {
        try (InputStream in = Files.newInputStream(source.toPath());
             OutputStream out = resolver.openOutputStream(destination, "wt")) {
            String error = "Le fichier reçu a changé pendant l’export.";
            long size = source.length();
            if (copy(in, out, size, error) != size) throw new IOException(error);
        }
    }
}
