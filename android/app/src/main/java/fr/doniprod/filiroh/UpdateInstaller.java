package fr.doniprod.filiroh;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.util.UUID;
import java.util.concurrent.Executor;
import java.util.function.Consumer;

/** Une demande explicite de l'utilisateur, suivie de la confirmation d'Android. */
final class UpdateInstaller extends BroadcastReceiver {
    static final int ACCESS = 43;
    private final Activity host;
    private final Executor worker;
    private JSONObject request;
    private Consumer<Exception> reply;
    private int session = -1;
    private boolean listening;
    private PendingIntent result;

    UpdateInstaller(Activity host, Executor worker) {
        this.host = host;
        this.worker = worker;
    }

    void start(JSONObject input, Consumer<Exception> callback) {
        if (request != null) {
            callback.accept(new IOException("Une installation est déjà en cours."));
            return;
        }
        request = input;
        reply = callback;
        prepare(input);
    }

    private void prepare(JSONObject input) {
        worker.execute(() -> {
            try {
                // Le moteur choisit le fichier et vérifie à nouveau son intégrité.
                // Son chemin ne traverse jamais la WebView.
                JSONArray answer = new JSONArray(Bridge.command(input.toString()));
                if (!answer.isNull(1)) throw new IOException(answer.getString(1));
                File apk = verify(host, input.getString("tag"), new File(answer.getString(0)));
                if (!host.getPackageManager().canRequestPackageInstalls()) {
                    host.runOnUiThread(this::settings);
                    return;
                }
                int id = stage(apk);
                host.runOnUiThread(() -> commit(id));
            } catch (Exception e) {
                host.runOnUiThread(() -> finish(e));
            }
        });
    }

    private void settings() {
        if (request == null) return;
        try {
            host.startActivityForResult(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                    Uri.parse("package:" + host.getPackageName())), ACCESS);
        } catch (RuntimeException e) {
            finish(new IOException("Autorisez les installations depuis Filiroh dans les réglages Android.", e));
        }
    }

    void afterSettings() {
        if (request == null) return;
        if (host.getPackageManager().canRequestPackageInstalls()) prepare(request);
        else finish(new IOException("Installation annulée. Android n’a pas autorisé Filiroh à installer la mise à jour."));
    }

    @SuppressWarnings("deprecation") // Android 8 utilise les signatures et le code de version historiques.
    static File verify(Context context, String tag, File apk) throws Exception {
        String version = tag.startsWith("v") ? tag.substring(1) : tag;
        File expected = new File(context.getFilesDir().getCanonicalFile(),
                "Profil/MisesAJour/Filiroh-" + version + ".apk");
        if (!version.matches("[0-9]+[.][0-9]+[.][0-9]+") ||
                !expected.equals(apk.getCanonicalFile()) || !apk.isFile()) {
            throw new IOException("Le fichier de mise à jour est introuvable.");
        }
        PackageManager pm = context.getPackageManager();
        int flags = Build.VERSION.SDK_INT >= 28 ? PackageManager.GET_SIGNING_CERTIFICATES
                : PackageManager.GET_SIGNATURES;
        PackageInfo running = pm.getPackageInfo(context.getPackageName(), flags);
        PackageInfo next = pm.getPackageArchiveInfo(expected.getPath(), flags);
        if (next == null || !context.getPackageName().equals(next.packageName)
                || !version.equals(next.versionName)) {
            throw new IOException("Cet APK ne correspond pas à la version attendue de Filiroh.");
        }
        if (Build.VERSION.SDK_INT >= 28 ? next.getLongVersionCode() <= running.getLongVersionCode()
                : next.versionCode <= running.versionCode) {
            throw new IOException("Cette version n’est pas plus récente que votre application.");
        }
        Signature[] current = signers(running);
        Signature[] candidate = signers(next);
        if (current == null || candidate == null || current.length != 1 || candidate.length != 1
                || !current[0].equals(candidate[0])) {
            throw new IOException("Signature Android différente. Conservez votre installation et ses données.");
        }
        return expected;
    }

    @SuppressWarnings("deprecation")
    private static Signature[] signers(PackageInfo info) {
        if (Build.VERSION.SDK_INT < 28) return info.signatures;
        return info.signingInfo == null ? null : info.signingInfo.getApkContentsSigners();
    }

    private PackageInstaller installer() {
        return host.getPackageManager().getPackageInstaller();
    }

    private int stage(File apk) throws IOException {
        PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(
                PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setAppPackageName(host.getPackageName());
        params.setSize(apk.length());
        if (Build.VERSION.SDK_INT >= 31) {
            params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED);
        }
        int id = installer().createSession(params);
        try (PackageInstaller.Session writer = installer().openSession(id);
             OutputStream out = writer.openWrite("base.apk", 0, apk.length());
             InputStream in = Files.newInputStream(apk.toPath())) {
            byte[] buffer = new byte[128 * 1024];
            int n;
            while ((n = in.read(buffer)) != -1) out.write(buffer, 0, n);
            writer.fsync(out);
        } catch (IOException | RuntimeException e) {
            abandon(id);
            throw new IOException("Impossible de préparer l’installation. Vérifiez l’espace disponible.", e);
        }
        return id;
    }

    private void commit(int id) {
        if (request == null || host.isFinishing()) {
            abandon(id);
            return;
        }
        session = id;
        try (PackageInstaller.Session ready = installer().openSession(id)) {
            // Android doit pouvoir renseigner le résultat et l’intention de confirmation.
            // Le retour est limité à notre application et à cette seule demande.
            String action = host.getPackageName() + ".INSTALL." + UUID.randomUUID();
            IntentFilter filter = new IntentFilter(action);
            if (Build.VERSION.SDK_INT >= 33) host.registerReceiver(this, filter, Context.RECEIVER_NOT_EXPORTED);
            else host.registerReceiver(this, filter);
            listening = true;
            int flags = Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0;
            result = PendingIntent.getBroadcast(host, id,
                    new Intent(action).setPackage(host.getPackageName()), flags);
            ready.commit(result.getIntentSender());
        } catch (IOException | RuntimeException e) {
            finish(new IOException("Android n’a pas pu lancer l’installation.", e));
        }
    }

    @Override public void onReceive(Context context, Intent data) {
        if (session < 0 || data.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1) != session) return;
        int status = data.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        switch (status) {
            case PackageInstaller.STATUS_PENDING_USER_ACTION:
                try {
                    Intent prompt = data.getParcelableExtra(Intent.EXTRA_INTENT);
                    if (prompt == null) throw new IOException();
                    host.startActivity(prompt);
                    if (reply != null) reply.accept(null);
                    reply = null;
                } catch (Exception e) {
                    finish(new IOException("Impossible d’afficher la confirmation d’Android.", e));
                }
                break;
            case PackageInstaller.STATUS_SUCCESS:
                session = -1;
                finish(null);
                break;
            case PackageInstaller.STATUS_FAILURE_ABORTED:
                finish(new IOException("Installation annulée."));
                break;
            case PackageInstaller.STATUS_FAILURE_STORAGE:
                finish(new IOException("Espace insuffisant pour installer la mise à jour."));
                break;
            default:
                finish(new IOException("Android n’a pas installé la mise à jour. Vous pouvez réessayer."));
        }
    }

    private void finish(Exception failure) {
        if (request == null) return;
        if (reply != null) reply.accept(failure);
        else if (failure != null) Toast.makeText(host, failure.getMessage(), Toast.LENGTH_LONG).show();
        close();
    }

    private void abandon(int id) {
        try { installer().abandonSession(id); }
        catch (RuntimeException ignored) { /* Session déjà terminée par Android. */ }
    }

    void close() {
        if (listening) host.unregisterReceiver(this);
        if (result != null) result.cancel();
        if (session >= 0) abandon(session);
        listening = false;
        session = -1;
        result = null;
        request = null;
        reply = null;
    }
}
