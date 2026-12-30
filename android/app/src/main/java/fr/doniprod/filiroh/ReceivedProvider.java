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
import java.util.List;

/** Une application choisie dans le menu Partager reçoit la lecture d'une seule URI. */
public final class ReceivedProvider extends ContentProvider {
    @Override public boolean onCreate() {
        return true;
    }

    private File resolve(Uri uri) throws FileNotFoundException {
        Context context = getContext();
        List<String> path = uri.getPathSegments();
        boolean shared = path.size() == 2 && "downloads".equals(path.get(0));
        String name = uri.getLastPathSegment();
        if (context == null || !ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())
                || !(context.getPackageName() + ".received").equals(uri.getAuthority())
                || (!shared && path.size() != 1) || name == null || name.contains("/") || name.contains("\\")
                || uri.getQuery() != null || uri.getFragment() != null) {
            throw new FileNotFoundException("Adresse de partage invalide.");
        }
        try {
            File root = shared ? Documents.downloads() : new File(context.getFilesDir(), "Recus");
            File source = new File(root, name);
            return Documents.received(context, source, false);
        } catch (IOException e) {
            throw new FileNotFoundException("Fichier indisponible.");
        }
    }

    @Override public String getType(Uri uri) {
        // Une demande de type MIME ne doit pas révéler la présence d'un fichier.
        String label = uri.getLastPathSegment();
        return label == null ? null : Documents.mime(label);
    }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!"r".equals(mode)) throw new FileNotFoundException("Lecture seule.");
        return ParcelFileDescriptor.open(resolve(uri), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override public Cursor query(Uri uri, String[] projection, String selection,
            String[] selectionArgs, String sortOrder) {
        String[] columns = projection != null ? projection
                : new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
        MatrixCursor cursor = new MatrixCursor(columns, 1);
        try {
            File file = resolve(uri);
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
