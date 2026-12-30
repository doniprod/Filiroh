package fr.doniprod.filiroh;

import android.content.ContentProvider;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.nio.file.Files;
import java.util.List;

/** L'application de lecture ou de partage reçoit une seule URI de fichier. */
public final class ReceivedProvider extends ContentProvider {
    @Override public boolean onCreate() {
        return true;
    }

    // Les URI de dossiers restent internes. Revérifier chaque composant au
    // moment de l'ouverture, même si l'élément figurait dans la liste.
    static File resolve(Context context, Uri uri, boolean directory) throws FileNotFoundException {
        List<String> path = uri.getPathSegments();
        boolean tree = path.size() >= 3 && "tree".equals(path.get(0));
        boolean shared = tree ? "downloads".equals(path.get(1))
                : path.size() == 2 && "downloads".equals(path.get(0));
        boolean validPath = tree ? (shared || "private".equals(path.get(1)))
                : !directory && (shared || path.size() == 1);
        if (context == null || !validPath || !ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())
                || !(context.getPackageName() + ".received").equals(uri.getAuthority())
                || uri.getQuery() != null || uri.getFragment() != null) {
            throw new FileNotFoundException("Adresse de fichier invalide.");
        }
        for (String part : path) {
            if (part.isEmpty() || ".".equals(part) || "..".equals(part) || part.contains("/")
                    || part.contains("\\") || part.indexOf(0) >= 0)
                throw new FileNotFoundException("Nom de fichier invalide.");
        }
        try {
            File root = shared ? Documents.downloads() : new File(context.getFilesDir(), "Recus");
            int first = tree ? 2 : path.size() - 1;
            File source = Documents.received(context, new File(root, path.get(first)), tree);
            for (int i = first + 1; i < path.size(); i++) {
                source = new File(source, path.get(i));
                if (Files.isSymbolicLink(source.toPath())) throw new IOException("Lien refusé.");
            }
            if (directory ? !source.isDirectory() : !source.isFile()) throw new IOException();
            return source;
        } catch (IOException e) {
            throw new FileNotFoundException("Cet élément a été déplacé ou supprimé.");
        }
    }

    @Override public String getType(Uri uri) {
        // Une demande de type MIME ne doit pas révéler la présence d'un fichier.
        String label = uri.getLastPathSegment();
        return label == null ? null : Documents.mime(label);
    }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!"r".equals(mode)) throw new FileNotFoundException("Lecture seule.");
        return ParcelFileDescriptor.open(resolve(getContext(), uri, false), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override public Cursor query(Uri uri, String[] projection, String selection,
            String[] selectionArgs, String sortOrder) {
        String[] columns = projection != null ? projection
                : new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
        MatrixCursor cursor = new MatrixCursor(columns, 1);
        try {
            File file = resolve(getContext(), uri, false);
            MatrixCursor.RowBuilder row = cursor.newRow();
            for (String column : columns) {
                if (OpenableColumns.DISPLAY_NAME.equals(column)) row.add(file.getName());
                else if (OpenableColumns.SIZE.equals(column)) row.add(file.length());
                else row.add(null);
            }
        } catch (FileNotFoundException ignored) {
            // Une URI peut ne plus désigner de fichier après l'affichage du menu.
        }
        return cursor;
    }

    @Override public Uri insert(Uri uri, ContentValues values) {
        throw new UnsupportedOperationException("Lecture seule.");
    }

    @Override public int update(Uri uri, ContentValues values, String selection, String[] args) {
        throw new UnsupportedOperationException("Lecture seule.");
    }

    @Override public int delete(Uri uri, String selection, String[] args) {
        throw new UnsupportedOperationException("Lecture seule.");
    }
}
