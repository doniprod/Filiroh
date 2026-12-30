package fr.doniprod.filiroh;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.net.Uri;
import android.widget.Toast;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Executor;

/** Ouvre une réception validée par le moteur, sans passer de chemin à la page. */
final class ReceivedViewer {
    private final Activity host;
    private final Executor worker;
    private final ArrayDeque<Uri> folders = new ArrayDeque<>();
    private AlertDialog dialog;
    private int generation;

    ReceivedViewer(Activity host, Executor worker) {
        this.host = host;
        this.worker = worker;
    }

    void open(File received, boolean folder) throws IOException {
        close();
        if (!folder) {
            viewFile(Documents.receivedUri(host, received, false));
            return;
        }
        if (Documents.isPublic(received)) {
            try {
                host.startActivity(Documents.viewFolder(received));
                return;
            } catch (ActivityNotFoundException | SecurityException unavailable) {
                // Certains gestionnaires ne savent pas ouvrir un dossier précis.
            }
        }
        // Android 8 à 10 et les anciennes réceptions gardent un original privé.
        // Parcourir uniquement cet arbre, sans l'exporter ni le partager en bloc.
        folders.push(Documents.receivedUri(host, received, true));
        browse();
    }

    private void viewFile(Uri file) throws IOException {
        try {
            host.startActivity(Documents.viewFile(file));
        } catch (ActivityNotFoundException e) {
            throw new IOException("Aucune application installée ne peut ouvrir ce type de fichier.", e);
        } catch (SecurityException e) {
            throw new IOException("Android a refusé l’ouverture de ce fichier.", e);
        }
    }

    void close() {
        generation++;
        if (dialog != null) dialog.dismiss();
        dialog = null;
        folders.clear();
    }

    private void back() {
        folders.pop();
        if (folders.isEmpty()) close();
        else browse();
    }

    private void browse() {
        int ticket = ++generation;
        Uri folder = folders.element();
        if (dialog != null) dialog.dismiss();
        worker.execute(() -> {
            try {
                File dir = ReceivedProvider.resolve(host, folder, true);
                File[] children = dir.listFiles();
                if (children == null) throw new IOException("Dossier inaccessible.");
                List<String> dirs = new ArrayList<>(), files = new ArrayList<>();
                for (File child : children) {
                    if (Files.isDirectory(child.toPath(), LinkOption.NOFOLLOW_LINKS)) dirs.add(child.getName());
                    else if (Files.isRegularFile(child.toPath(), LinkOption.NOFOLLOW_LINKS)) files.add(child.getName());
                }
                dirs.sort(String.CASE_INSENSITIVE_ORDER);
                files.sort(String.CASE_INSENSITIVE_ORDER);
                host.runOnUiThread(() -> {
                    if (ticket == generation && !host.isFinishing()) show(folder, dirs, files);
                });
            } catch (IOException | SecurityException failure) {
                host.runOnUiThread(() -> {
                    if (ticket != generation) return;
                    close();
                    Toast.makeText(host, "Ce dossier n’est plus accessible.", Toast.LENGTH_LONG).show();
                });
            }
        });
    }

    private void show(Uri folder, List<String> dirs, List<String> files) {
        String[] rows = new String[dirs.size() + files.size()];
        int i = 0;
        for (String name : dirs) rows[i++] = "📁  " + name;
        for (String name : files) rows[i++] = "📄  " + name;
        AlertDialog.Builder builder = new AlertDialog.Builder(host)
                .setTitle(folder.getLastPathSegment())
                .setNegativeButton("Fermer", (d, which) -> close())
                .setOnCancelListener(d -> back());
        if (folders.size() > 1) builder.setNeutralButton("Dossier parent", (d, which) -> back());
        if (rows.length == 0) builder.setMessage("Ce dossier est vide.");
        else builder.setItems(rows, null);
        dialog = builder.show();
        // Laisser le dossier visible au retour de l’application de lecture.
        if (rows.length > 0) dialog.getListView().setOnItemClickListener((parent, view, index, id) -> {
            if (index < dirs.size()) {
                folders.push(folder.buildUpon().appendPath(dirs.get(index)).build());
                browse();
            } else {
                Uri item = folder.buildUpon().appendPath(files.get(index - dirs.size())).build();
                try { viewFile(item); }
                catch (IOException error) { Toast.makeText(host, error.getMessage(), Toast.LENGTH_LONG).show(); }
            }
        });
    }
}
