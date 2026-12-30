package fr.doniprod.filiroh;

import android.content.ClipData;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.UriPermission;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;

import java.io.File;
import java.io.FileNotFoundException;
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
    private static final String STORAGE = "com.android.externalstorage.documents";
    private static final String DOWNLOAD_PROVIDER = "com.android.providers.downloads.documents";
    private static final String DOWNLOAD_ID = "primary:" + Environment.DIRECTORY_DOWNLOADS;
    private static final String FILIROH_ID = DOWNLOAD_ID + "/Filiroh";
    private static final int READ_WRITE = Intent.FLAG_GRANT_READ_URI_PERMISSION
            | Intent.FLAG_GRANT_WRITE_URI_PERMISSION;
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

    Documents(Context context, File storage) {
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

    static Uri resultUri(Intent data) throws IOException {
        Uri uri = data == null ? null : data.getData();
        if (uri == null && data != null) {
            ClipData clip = data.getClipData();
            if (clip != null && clip.getItemCount() == 1) uri = clip.getItemAt(0).getUri();
        }
        return document(uri);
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

    @SuppressWarnings("deprecation")
    static File downloads() {
        return new File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "Filiroh");
    }

    static boolean isPublic(File source) {
        File parent = source.getParentFile();
        File root = downloads();
        return parent != null && (root.equals(parent) || root.equals(parent.getParentFile()));
    }

    // Appelé sur les chemins reconstruits par received(). Les anciennes
    // réceptions restent directement à la racine.
    static String contactFolder(Context context, File source) {
        File root = isPublic(source) ? downloads() : new File(context.getFilesDir(), "Recus");
        File parent = source.getParentFile();
        return root.equals(parent) ? null : parent.getName();
    }

    private static SharedPreferences exportedFolders(Context context) {
        return context.getSharedPreferences("filiroh.contactFolders", Context.MODE_PRIVATE);
    }

    static String publicContact(Context context, File source) {
        String contact = contactFolder(context, source);
        if (contact == null || isPublic(source)) return contact;
        String saved = exportedFolders(context).getString(contact, null);
        return validPart(saved) ? saved : contact;
    }

    static boolean validPart(String part) {
        if (part == null || part.isEmpty() || ".".equals(part) || "..".equals(part)
                || part.contains("/") || part.contains("\\") || part.indexOf(0) >= 0) return false;
        String lower = part.toLowerCase(Locale.ROOT);
        return !(lower.startsWith(".filiroh-") && lower.endsWith(".part"));
    }

    // Android 8 à 10. Seuls les deux fournisseurs locaux du système peuvent
    // identifier le dossier public. Un simple nom d'affichage ne suffit pas.
    private static String downloadId(Uri tree) {
        if (!ContentResolver.SCHEME_CONTENT.equals(tree.getScheme())
                || !DocumentsContract.isTreeUri(tree) || tree.getPathSegments().size() != 2) return "";
        String id = DocumentsContract.getTreeDocumentId(tree);
        if (STORAGE.equals(tree.getAuthority())) return id;
        if (DOWNLOAD_PROVIDER.equals(tree.getAuthority())) {
            if ("downloads".equals(id) || id.equals("raw:" + downloads().getParent())) return DOWNLOAD_ID;
            if (id.equals("raw:" + downloads().getPath())) return FILIROH_ID;
        }
        return "";
    }

    static Uri savedDownloads(Context context) {
        Uri parent = null;
        for (UriPermission grant : context.getContentResolver().getPersistedUriPermissions()) {
            if (!grant.isReadPermission() || !grant.isWritePermission()) continue;
            String id = downloadId(grant.getUri());
            if (FILIROH_ID.equals(id)) return grant.getUri();
            if (DOWNLOAD_ID.equals(id)) parent = grant.getUri();
        }
        return parent;
    }

    static Intent chooseDownloads() {
        return new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
                .addFlags(READ_WRITE | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
                        | Intent.FLAG_GRANT_PREFIX_URI_PERMISSION)
                .putExtra(DocumentsContract.EXTRA_INITIAL_URI,
                        DocumentsContract.buildDocumentUri(STORAGE, FILIROH_ID));
    }

    static void allowDownloads(Context context, Intent data) throws IOException {
        Uri tree = resultUri(data);
        if ((data.getFlags() & READ_WRITE) != READ_WRITE) {
            throw new IOException("Autorisez la lecture et l’écriture dans Téléchargements / Filiroh.");
        }
        Documents exporter = new Documents(context, context.getFilesDir());
        try {
            exporter.downloadFolder(tree);
            exporter.resolver.takePersistableUriPermission(tree, READ_WRITE);
        } catch (SecurityException e) {
            throw new IOException("Accès durable refusé. Sélectionnez Téléchargements / Filiroh.", e);
        }
    }

    private Uri downloadFolder(Uri tree) throws IOException {
        String id = downloadId(tree);
        if (FILIROH_ID.equals(id)) {
            Uri folder = root(tree);
            try (Cursor c = query(folder, Document.COLUMN_MIME_TYPE)) {
                if (c.moveToFirst() && Document.MIME_TYPE_DIR.equals(c.getString(0))) return folder;
            }
            throw new IOException("Téléchargements / Filiroh est introuvable. Autorisez à nouveau ce dossier.");
        }
        if (!DOWNLOAD_ID.equals(id)) {
            throw new IOException("Choisissez Téléchargements / Filiroh ou Téléchargements dans le stockage interne.");
        }
        return ensureFolder(root(tree), "Filiroh");
    }

    private Uri ensureFolder(Uri parent, String label) throws IOException {
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(parent, DocumentsContract.getDocumentId(parent));
        String folded = label.toLowerCase(Locale.ROOT);
        try (Cursor c = query(children, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
                Document.COLUMN_DOCUMENT_ID)) {
            while (c.moveToNext()) {
                if (c.isNull(0) || !folded.equals(c.getString(0).toLowerCase(Locale.ROOT))) continue;
                if (!Document.MIME_TYPE_DIR.equals(c.getString(1))) {
                    throw new IOException("Un fichier nommé « " + label + " » empêche la création du dossier.");
                }
                return DocumentsContract.buildDocumentUriUsingTree(parent, c.getString(2));
            }
        }
        return createFolder(parent, label);
    }

    private Uri createFolder(Uri parent, String label) throws IOException {
        Uri folder = DocumentsContract.createDocument(resolver, parent, Document.MIME_TYPE_DIR, label);
        if (folder == null || folder.equals(parent) || !label.equals(displayName(folder))) {
            throw new IOException("Impossible de créer le dossier « " + label + " ».");
        }
        return folder;
    }

    // Le moteur attribue à chaque contact un dossier privé distinct. Un ancien
    // envoi ou un dossier personnel peut déjà porter ce nom côté public.
    // La file d'export sérialise la réservation, persistée avant la première copie.
    private Uri contactDestination(Context context, Uri parent, String contact) throws IOException {
        SharedPreferences mapping = exportedFolders(context);
        String assigned = mapping.getString(contact, null);
        if (validPart(assigned)) return ensureFolder(parent, assigned);
        Set<String> used = existingNames(parent);
        for (Object value : mapping.getAll().values()) {
            if (value instanceof String label) used.add(label.toLowerCase(Locale.ROOT));
        }
        String label = uniqueLabel(used, contact, false);
        Uri folder = createFolder(parent, label);
        if (!mapping.edit().putString(contact, label).commit()) {
            throw new IOException("Impossible de mémoriser le dossier du contact.");
        }
        return folder;
    }

    private String displayName(Uri uri) throws IOException {
        try (Cursor c = query(uri, Document.COLUMN_DISPLAY_NAME)) {
            if (c.moveToFirst() && !c.isNull(0) && !c.getString(0).isEmpty()) return c.getString(0);
        }
        throw new IOException("Nom du fichier enregistré indisponible.");
    }

    static String exportLegacy(Context context, File source) throws IOException {
        Uri tree = savedDownloads(context);
        if (tree == null) throw new IOException("Autorisez le dossier Téléchargements / Filiroh.");
        Documents exporter = new Documents(context, context.getFilesDir());
        try {
            return exporter.exportByContact(context, source, exporter.downloadFolder(tree));
        } catch (SecurityException e) {
            throw new IOException("Autorisez à nouveau le dossier Téléchargements / Filiroh.", e);
        }
    }

    String exportByContact(Context context, File source, Uri destination) throws IOException {
        if (isPublic(source)) throw new IOException("Cet élément est déjà dans Téléchargements / Filiroh.");
        File local = received(context, source, source.isDirectory());
        String contact = contactFolder(context, local);
        if (contact != null) {
            destination = contactDestination(context, destination, contact);
            contact = displayName(destination);
        }
        String saved = displayName(writeUnique(local, destination));
        return contact == null ? saved : contact + "/" + saved;
    }

    // Une réception peut être à la racine (ancienne version) ou dans un
    // unique sous-dossier de contact. Seuls les navigateurs descendent plus bas.
    static File received(Context context, File source, boolean folder) throws IOException {
        File root = isPublic(source) ? downloads() : new File(context.getFilesDir(), "Recus");
        // Android peut désigner les mêmes données par /data/data et /data/user/0.
        // Comparer les deux parents résolus, puis ouvrir depuis notre propre racine.
        File parent = source.getParentFile();
        if (!source.isAbsolute() || parent == null || !validPart(source.getName())
                || !source.toPath().normalize().equals(source.toPath())
                || Files.isSymbolicLink(root.toPath()) || Files.isSymbolicLink(parent.toPath())) {
            throw new IOException("Emplacement de réception incorrect.");
        }
        File base = root.getCanonicalFile();
        if (!base.equals(parent.getCanonicalFile())) {
            if (parent.getParentFile() == null || !validPart(parent.getName())
                    || Files.isSymbolicLink(parent.getParentFile().toPath())
                    || !base.equals(parent.getParentFile().getCanonicalFile())) {
                throw new IOException("Dossier de contact incorrect.");
            }
            root = new File(root, parent.getName());
        }
        File local = new File(root, source.getName());
        if (Files.isSymbolicLink(local.toPath())
                || !(folder ? local.isDirectory() : local.isFile())) {
            throw new IOException("Cet élément reçu n’est plus disponible.");
        }
        return local;
    }

    // Le gestionnaire Android possède ses propres droits sur le stockage public.
    // Ne jamais lui donner l'URI privée d'une arborescence.
    static Intent viewFolder(File folder) {
        if (!isPublic(folder)) throw new IllegalArgumentException("Dossier privé.");
        String relative = downloads().toPath().relativize(folder.toPath()).toString();
        Uri uri = DocumentsContract.buildDocumentUri(STORAGE, FILIROH_ID + "/" + relative);
        return new Intent(Intent.ACTION_VIEW).setDataAndType(uri, Document.MIME_TYPE_DIR);
    }

    static Uri receivedUri(Context context, File file, boolean folder) {
        Uri.Builder address = new Uri.Builder().scheme(ContentResolver.SCHEME_CONTENT)
                .authority(context.getPackageName() + ".received");
        String contact = contactFolder(context, file);
        if (folder || contact != null) address.appendPath("tree").appendPath(isPublic(file) ? "downloads" : "private");
        else if (isPublic(file)) address.appendPath("downloads");
        if (contact != null) address.appendPath(contact);
        return address.appendPath(file.getName()).build();
    }

    static Intent viewFile(Uri uri) {
        return new Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime(uri.getLastPathSegment()))
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
    }

    static Intent shareFile(Context context, File source) throws IOException {
        File file = received(context, source, false);
        Uri uri = receivedUri(context, file, false);
        Intent send = new Intent(Intent.ACTION_SEND).setType(mime(file.getName()))
                .putExtra(Intent.EXTRA_STREAM, uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        send.setClipData(ClipData.newRawUri(file.getName(), uri));
        return Intent.createChooser(send, "Partager ou enregistrer le fichier");
    }

    static void exportFile(Context context, File source, Uri destination) throws IOException {
        Documents exporter = new Documents(context, context.getFilesDir());
        exporter.writeFile(received(context, source, false), document(destination));
    }

    // La copie ne devient visible qu'après fermeture et contrôle du fichier.
    // Seule l'entrée que nous venons de créer peut être supprimée en cas d'échec.
    static void exportDownloads(Context context, File source) throws IOException {
        if (Build.VERSION.SDK_INT < 29) throw new IOException("Utilisez le sélecteur de fichiers Android.");
        File file = received(context, source, false);
        Documents exporter = new Documents(context, context.getFilesDir());
        ContentResolver resolver = exporter.resolver;
        ContentValues info = new ContentValues();
        info.put(MediaStore.Downloads.DISPLAY_NAME, file.getName());
        info.put(MediaStore.Downloads.MIME_TYPE, mime(file.getName()));
        String contact = publicContact(context, file);
        info.put(MediaStore.Downloads.RELATIVE_PATH,
                Environment.DIRECTORY_DOWNLOADS + "/Filiroh" + (contact == null ? "" : "/" + contact));
        info.put(MediaStore.Downloads.IS_PENDING, 1);
        Uri destination = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, info);
        if (destination == null) throw new IOException("Impossible de créer le fichier dans Téléchargements.");
        try {
            long expected = exporter.copyFile(file, destination);
            // Tant que IS_PENDING vaut 1, la colonne SIZE peut encore valoir zéro.
            try (ParcelFileDescriptor fd = resolver.openFileDescriptor(destination, "r")) {
                if (fd == null || fd.getStatSize() != expected) throw incomplete();
            }
            info.clear();
            info.put(MediaStore.Downloads.IS_PENDING, 0);
            if (resolver.update(destination, info, null, null) != 1) throw incomplete();
        } catch (IOException | RuntimeException error) {
            try { resolver.delete(destination, null, null); }
            catch (RuntimeException cleanup) { error.addSuppressed(cleanup); }
            throw error;
        }
    }

    static void exportTree(Context context, File source, Uri targetTree) throws IOException {
        File folder = received(context, source, true);
        Uri target = root(targetTree);
        if (isPublic(folder)) {
            String id = DocumentsContract.getTreeDocumentId(targetTree);
            File selected = null;
            if (STORAGE.equals(targetTree.getAuthority()) && id.startsWith("primary:")) {
                selected = new File(downloads().getParentFile().getParentFile(), id.substring("primary:".length()));
            } else if (DOWNLOAD_PROVIDER.equals(targetTree.getAuthority())) {
                if (id.startsWith("raw:")) selected = new File(id.substring(4));
                else if (!"downloads".equals(id)) {
                    throw new IOException("Sélectionnez la destination depuis le stockage interne.");
                }
            }
            if (selected != null && (selected.getCanonicalPath() + "/").toLowerCase(Locale.ROOT)
                    .startsWith((folder.getCanonicalPath() + "/").toLowerCase(Locale.ROOT))) {
                throw new IOException("Choisissez une destination en dehors du dossier reçu.");
            }
        }
        new Documents(context, context.getFilesDir()).writeUnique(folder, target);
    }

    private Set<String> existingNames(Uri target) throws IOException {
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(target, DocumentsContract.getDocumentId(target));
        Set<String> existing = new HashSet<>();
        try (Cursor c = query(children, Document.COLUMN_DISPLAY_NAME)) {
            while (c.moveToNext()) {
                if (!c.isNull(0)) existing.add(c.getString(0).toLowerCase(Locale.ROOT));
            }
        }
        return existing;
    }

    private static String uniqueLabel(Set<String> existing, String original, boolean file) {
        int dot = file ? original.lastIndexOf('.') : -1;
        String stem = dot > 0 ? original.substring(0, dot) : original;
        String extension = dot > 0 ? original.substring(dot) : "";
        String label = original;
        for (int i = 1; existing.contains(label.toLowerCase(Locale.ROOT)); i++) {
            label = stem + " (" + i + ")" + extension;
        }
        return label;
    }

    private Uri writeUnique(File source, Uri target) throws IOException {
        String label = uniqueLabel(existingNames(target), source.getName(), source.isFile());
        try {
            return writeTree(source, target, label, 0);
        } catch (IOException e) {
            // Aucun effacement récursif dans une destination gérée par un tiers.
            throw new IOException("Export interrompu. Vérifiez la copie de « " + label
                    + " ». L’original est conservé.", e);
        }
    }

    private Uri writeTree(File source, Uri parent, String label, int depth) throws IOException {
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
        return created;
    }

    private OutputStream openDestination(Uri destination) throws IOException {
        try {
            return resolver.openOutputStream(destination, "wt");
        } catch (FileNotFoundException | IllegalArgumentException | UnsupportedOperationException rejected) {
            // Certains fournisseurs acceptent uniquement le mode standard. Ne
            // réessayer qu'à l'ouverture, jamais après le début de l'écriture.
            return resolver.openOutputStream(destination, "w");
        }
    }

    private long copyFile(File source, Uri destination) throws IOException {
        long size = Files.size(source.toPath());
        try (InputStream in = Files.newInputStream(source.toPath());
             OutputStream out = openDestination(destination)) {
            String error = "Le fichier reçu a changé pendant l’export.";
            if (copy(in, out, size, error) != size) throw new IOException(error);
        }
        return size;
    }

    private static IOException incomplete() {
        return new IOException("Copie incomplète. L’original reste dans Filiroh. Essayez un autre emplacement.");
    }

    private void writeFile(File source, Uri destination) throws IOException {
        long expected = copyFile(source, destination);
        // Les fournisseurs distants ou accessibles en écriture seule ne
        // communiquent pas toujours de taille. Dans ce cas le flux fait foi.
        long actual = -1;
        try (Cursor c = resolver.query(destination, new String[]{OpenableColumns.SIZE}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int index = c.getColumnIndex(OpenableColumns.SIZE);
                if (index >= 0 && !c.isNull(index)) actual = c.getLong(index);
            }
        } catch (SecurityException | IllegalArgumentException | UnsupportedOperationException ignored) {
            return;
        }
        if (actual >= 0 && actual != expected) throw incomplete();
    }
}
