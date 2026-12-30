package fr.doniprod.filiroh;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.graphics.Color;
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Bundle;
import android.os.SystemClock;
import android.webkit.JavascriptInterface;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.util.Collections;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Une page locale, les sélections et les partages restent pilotés par Android. */
public final class MainActivity extends Activity {
    private static final String ORIGIN = "https://filiroh.invalid";
    private static final int PICK = 42;
    private static final int GRANT_DOWNLOADS = 44;
    private static final String EXPORT_NAME = "filiroh.export.name";
    private static final String EXPORT_CONTACT = "filiroh.export.contact";
    private static final String EXPORT_PUBLIC = "filiroh.export.public";
    private static final ExecutorService COMMANDS = Executors.newSingleThreadExecutor();
    private static final ExecutorService COPIES = Executors.newSingleThreadExecutor();
    private static final ExecutorService UPDATES = Executors.newSingleThreadExecutor();
    private WebView page;
    private WifiManager.MulticastLock multicast;
    private JSONObject pending;
    private final UpdateInstaller installer = new UpdateInstaller(this, UPDATES);
    private final ReceivedViewer viewer = new ReceivedViewer(this, COPIES);
    private File exporting;
    private String selected;
    private long selectedAt;

    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        // Android peut recréer l'activité pendant que le sélecteur est ouvert.
        // Ne pas réutiliser l'identifiant de requête de l'ancienne WebView.
        String name = saved == null ? null : saved.getString(EXPORT_NAME);
        String contact = saved == null ? null : saved.getString(EXPORT_CONTACT);
        if (Documents.validPart(name) && (contact == null || Documents.validPart(contact))) {
            File folder = saved.getBoolean(EXPORT_PUBLIC) ? Documents.downloads() : new File(getFilesDir(), "Recus");
            if (contact != null) folder = new File(folder, contact);
            exporting = new File(folder, name);
        }
        FrameLayout screen = new FrameLayout(this);
        screen.setBackgroundColor(Color.rgb(16, 87, 80));
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            screen.setOnApplyWindowInsetsListener((view, insets) -> {
                android.graphics.Insets edges = insets.getInsets(
                        android.view.WindowInsets.Type.systemBars() |
                        android.view.WindowInsets.Type.displayCutout() |
                        android.view.WindowInsets.Type.ime());
                view.setPadding(edges.left, edges.top, edges.right, edges.bottom);
                return android.view.WindowInsets.CONSUMED;
            });
        }
        TextView loading = new TextView(this);
        loading.setGravity(android.view.Gravity.CENTER);
        loading.setTextColor(Color.WHITE);
        loading.setTextSize(20);
        loading.setText(R.string.app_name);
        screen.addView(loading);
        setContentView(screen);
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::goBack);
        }
        COMMANDS.execute(() -> {
            try {
                Bridge.start(this, getFilesDir());
                runOnUiThread(() -> {
                    if (!isDestroyed() && !isFinishing()) showPage(screen);
                });
            } catch (Exception | LinkageError e) {
                runOnUiThread(() -> loading.setText(getString(R.string.startup_error, message(e))));
            }
        });
    }

    @SuppressLint("SetJavaScriptEnabled")
    private void showPage(FrameLayout screen) {
        page = new WebView(this);
        WebSettings settings = page.getSettings();
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setDomStorageEnabled(true);
        settings.setJavaScriptEnabled(true);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        page.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest req) {
                return true;
            }
            @Override public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest req) {
                return resource(req.getUrl());
            }
        });
        Ipc ipc = new Ipc();
        page.addJavascriptInterface(ipc, "FilirohAndroid");
        page.addJavascriptInterface(ipc, "ipc");
        screen.removeAllViews();
        screen.addView(page);
        page.loadUrl(ORIGIN + "/index.html");
    }

    private WebResourceResponse resource(Uri url) {
        try {
            String path = url.getPath();
            if ("https".equals(url.getScheme()) && "filiroh.invalid".equals(url.getAuthority())
                    && path != null) {
                if (path.matches("/photo/[0-9a-f]{64}")) {
                    byte[] data = Bridge.photo(path.substring(7));
                    if (data.length > 0) return new WebResourceResponse("image/jpeg", null,
                            new ByteArrayInputStream(data));
                }
                if (path.matches("/(index[.]html|app[.]js|themes[.]js|themes[.]css|style[.]css)")) {
                    String mime = path.endsWith("html") ? "text/html" :
                            path.endsWith("js") ? "application/javascript" : "text/css";
                    InputStream data = getAssets().open(path.substring(1));
                    return new WebResourceResponse(mime, "utf-8", 200, "OK",
                            Collections.singletonMap("Content-Security-Policy",
                                    "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; " +
                                    "img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-src 'none'"), data);
                }
            }
        } catch (IOException ignored) { }
        return new WebResourceResponse("text/plain", "utf-8", 404, "Not Found",
                Collections.emptyMap(), new ByteArrayInputStream(new byte[0]));
    }

    @Override public void onStart() {
        super.onStart();
        // La découverte mDNS est facultative. Le code Wi-Fi fonctionne sans multicast.
        try {
            WifiManager wifi = getApplicationContext().getSystemService(WifiManager.class);
            if (wifi != null) {
                multicast = wifi.createMulticastLock("Filiroh:mdns");
                multicast.setReferenceCounted(false);
                multicast.acquire();
            }
        } catch (SecurityException ignored) { multicast = null; }
    }

    @Override public void onStop() {
        if (multicast != null && multicast.isHeld()) multicast.release();
        multicast = null;
        super.onStop();
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        if (exporting != null) {
            state.putString(EXPORT_NAME, exporting.getName());
            state.putString(EXPORT_CONTACT, Documents.contactFolder(this, exporting));
            state.putBoolean(EXPORT_PUBLIC, Documents.isPublic(exporting));
        }
    }

    @Override public void onDestroy() {
        installer.close();
        viewer.close();
        if (page != null) {
            ((FrameLayout) page.getParent()).removeView(page);
            page.destroy();
            page = null;
        }
        super.onDestroy();
    }

    // Android 8 à 12. Dès Android 13, onCreate installe OnBackInvokedDispatcher.
    @SuppressLint("GestureBackNavigation")
    @Override public void onBackPressed() { goBack(); }

    private void goBack() {
        if (page == null) { moveTaskToBack(true); return; }
        page.evaluateJavascript("window.filirohBack?.() === true", result -> {
            if (!"true".equals(result)) moveTaskToBack(true);
        });
    }

    private static String message(Throwable e) {
        String text = e.getMessage();
        return text == null || text.isEmpty() ? "Action impossible sur cet appareil." : text;
    }

    private void reply(JSONObject request, String result) {
        int seq = request.optInt("seq");
        runOnUiThread(() -> {
            if (page != null) page.evaluateJavascript(
                    "window.reply(" + seq + ",...JSON.parse(" + JSONObject.quote(result) + "))", null);
        });
    }

    private void error(JSONObject request, Exception e) {
        reply(request, new JSONArray().put(JSONObject.NULL).put(message(e)).toString());
    }

    private final class Ipc {
        @JavascriptInterface public void postMessage(String raw) {
            COMMANDS.execute(() -> {
                JSONObject request;
                try { request = new JSONObject(raw); }
                catch (Exception invalid) { return; }
                try { handle(request); }
                catch (Exception e) { error(request, e); }
            });
        }
    }

    private void handle(JSONObject request) throws Exception {
        String cmd = request.getString("cmd");
        switch (cmd) {
            case "download": case "room_download":
                if (Build.VERSION.SDK_INT < 30 && Documents.savedDownloads(this) == null) {
                    requestDownloads(request);
                    return;
                }
                break;
            case "check_updates": case "download_update":
                // L’attente de GitHub ne doit bloquer ni la messagerie ni les sélections.
                UPDATES.execute(() -> {
                    try { reply(request, Bridge.command(request.toString())); }
                    catch (Exception e) { error(request, e); }
                });
                return;
            case "install_update":
                runOnUiThread(() -> installer.start(request, failure -> {
                    if (failure == null) reply(request, "[null,null]");
                    else error(request, failure);
                }));
                return;
            case "open_release":
                // Le moteur valide le numéro et construit lui-même l’adresse GitHub.
                JSONArray release = new JSONArray(Bridge.command(request.toString()));
                if (!release.isNull(1)) { reply(request, release.toString()); return; }
                launchExternal(request, new Intent(Intent.ACTION_VIEW, Uri.parse(release.getString(0)))
                        .addCategory(Intent.CATEGORY_BROWSABLE));
                return;
            case "copy":
                String text = request.getString("text");
                runOnUiThread(() -> {
                    getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("Filiroh", text));
                    reply(request, "[null,null]");
                });
                return;
            case "choose_photo": case "pick": case "group_pick": case "directory_pick":
                choose(request, null);
                return;
            case "reveal": case "room_reveal":
                JSONArray response = new JSONArray(Bridge.command(request.toString()));
                if (!response.isNull(1)) { reply(request, response.toString()); return; }
                File path = new File(response.getString(0));
                boolean folder = path.isDirectory();
                File received = Documents.received(this, path, folder);
                if (request.optBoolean("open")) {
                    runOnUiThread(() -> {
                        if (page == null || isFinishing()) return;
                        try {
                            viewer.open(received, folder);
                            reply(request, "[null,null]");
                        } catch (IOException failure) { error(request, failure); }
                    });
                } else if (folder) choose(request, received);
                else if (request.optBoolean("save")) saveFile(request, received);
                else launchExternal(request, Documents.shareFile(this, received));
                return;
            case "offer": case "group_send": case "room_send":
                if ("offer".equals(cmd) || request.has("paths")) {
                    String allowed = selected;
                    selected = null;
                    if (allowed == null || !allowed.equals(request.getJSONArray("paths").toString())
                            || SystemClock.elapsedRealtime() - selectedAt > 300000)
                        throw new IOException("Sélection expirée. Choisissez à nouveau les fichiers.");
                }
                break;
        }
        reply(request, Bridge.command(request.toString()));
    }

    private void launchExternal(JSONObject request, Intent intent) {
        runOnUiThread(() -> {
            if (page == null || isFinishing()) return;
            try {
                startActivity(intent);
                reply(request, "[null,null]");
            } catch (Exception e) {
                error(request, "open_release".equals(request.optString("cmd"))
                        ? new IOException("Impossible d’ouvrir GitHub. Vérifiez votre navigateur par défaut.", e)
                        : e);
            }
        });
    }

    private void requestDownloads(JSONObject request) {
        runOnUiThread(() -> {
            if (page == null || isFinishing()) return;
            if (pending != null || exporting != null) {
                error(request, new IOException("Une sélection est déjà en cours."));
                return;
            }
            new AlertDialog.Builder(this)
                    .setTitle("Autoriser l’enregistrement automatique")
                    .setMessage("Dans Téléchargements, créez ou sélectionnez Filiroh, puis autorisez l’accès. Ce choix sera conservé pour les prochaines réceptions.")
                    .setPositiveButton("Choisir le dossier", (dialog, which) -> {
                        pending = request;
                        try { startActivityForResult(Documents.chooseDownloads(), GRANT_DOWNLOADS); }
                        catch (Exception failure) { pending = null; error(request, failure); }
                    })
                    .setNegativeButton("Annuler", (dialog, which) -> reply(request, "[null,null]"))
                    .setOnCancelListener(dialog -> reply(request, "[null,null]"))
                    .show();
        });
    }

    private String downloadsLabel(File source) {
        String contact = Documents.publicContact(this, source);
        return "Téléchargements / Filiroh" + (contact == null ? "" : " / " + contact);
    }

    private void saveFile(JSONObject request, File source) {
        if (Build.VERSION.SDK_INT < 29 || Documents.isPublic(source)) {
            choose(request, source);
            return;
        }
        runOnUiThread(() -> {
            if (page == null || isFinishing()) return;
            new AlertDialog.Builder(this)
                    .setTitle("Enregistrer le fichier")
                    .setItems(new String[]{downloadsLabel(source), "Choisir l’emplacement…"},
                            (dialog, index) -> {
                                if (index == 0) export(request, source, null);
                                else choose(request, source);
                            })
                    .setNegativeButton("Annuler", (dialog, which) -> reply(request, "[null,null]"))
                    .setOnCancelListener(dialog -> reply(request, "[null,null]"))
                    .show();
        });
    }

    private void export(JSONObject request, File source, Intent result) {
        COPIES.execute(() -> {
            String success;
            try {
                if (result == null && Build.VERSION.SDK_INT >= 29) {
                    Documents.exportDownloads(this, source);
                    success = "Fichier enregistré dans " + downloadsLabel(source) + ".";
                } else if (source.isDirectory()) {
                    Documents.exportTree(this, source, Documents.resultUri(result));
                    success = "Dossier enregistré.";
                } else {
                    Documents.exportFile(this, source, Documents.resultUri(result));
                    success = "Fichier enregistré.";
                }
            } catch (Exception e) {
                IOException failure = new IOException(e instanceof SecurityException
                        ? "Écriture refusée. Choisissez un autre emplacement. L’original reste dans Filiroh."
                        : e instanceof IOException ? message(e)
                        : "Enregistrement impossible. Vérifiez l’espace libre ou choisissez un autre emplacement.", e);
                runOnUiThread(() -> {
                    if (request != null && page != null) error(request, failure);
                    else Toast.makeText(getApplicationContext(), message(failure), Toast.LENGTH_LONG).show();
                });
                return;
            }
            runOnUiThread(() -> {
                Toast.makeText(getApplicationContext(), success, Toast.LENGTH_LONG).show();
                if (request != null) reply(request, "[null,null]");
            });
        });
    }

    private void choose(JSONObject request, File source) {
        runOnUiThread(() -> {
            if (page == null) return;
            if (pending != null || exporting != null) {
                error(request, new IOException("Une sélection est déjà en cours."));
                return;
            }
            pending = request;
            exporting = source;
            String cmd = request.optString("cmd");
            boolean photo = "choose_photo".equals(cmd);
            Intent intent;
            if (source != null && source.isFile()) {
                intent = new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                        .setType(Documents.mime(source.getName())).putExtra(Intent.EXTRA_TITLE, source.getName());
            } else if (source != null || "directory_pick".equals(cmd)) {
                intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
            } else {
                intent = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                        .setType(photo ? "image/*" : "*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, !photo);
            }
            try { startActivityForResult(intent, PICK); }
            catch (Exception e) { pending = null; exporting = null; error(request, e); }
        });
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        if (code == UpdateInstaller.ACCESS) {
            installer.afterSettings();
            return;
        }
        if (code == GRANT_DOWNLOADS) {
            JSONObject transfer = pending;
            pending = null;
            if (result != RESULT_OK || data == null) {
                if (transfer != null) reply(transfer, "[null,null]");
                return;
            }
            COPIES.execute(() -> {
                try {
                    Documents.allowDownloads(this, data);
                    if (transfer != null) {
                        COMMANDS.execute(() -> reply(transfer, Bridge.command(transfer.toString())));
                    } else {
                        runOnUiThread(() -> Toast.makeText(this, "Dossier autorisé. Relancez la réception.", Toast.LENGTH_LONG).show());
                    }
                } catch (Exception e) {
                    if (transfer != null) error(transfer, e);
                    else runOnUiThread(() -> Toast.makeText(this, message(e), Toast.LENGTH_LONG).show());
                }
            });
            return;
        }
        if (code != PICK || (pending == null && exporting == null)) return;
        JSONObject request = pending;
        File source = exporting;
        pending = null;
        exporting = null;
        if (result != RESULT_OK || data == null) {
            if (request != null) reply(request, "[null,null]");
            return;
        }
        if (source != null) {
            export(request, source, data);
            return;
        }
        COPIES.execute(() -> {
            try {
                String cmd = request.getString("cmd");
                if ("choose_photo".equals(cmd)) {
                    File photo = Documents.importPhoto(this, data.getData());
                    try { reply(request, Bridge.preparePhoto(photo.getAbsolutePath())); }
                    finally { photo.delete(); }
                    return;
                }
                File outbox = new File(getFilesDir(), "EnvoisAndroid");
                String[] files = "directory_pick".equals(cmd)
                        ? new String[] { Documents.importTree(this, data.getData(), outbox) }
                        : Documents.importFiles(this, data, outbox);
                JSONArray paths = new JSONArray(files);
                if ("pick".equals(cmd)) {
                    JSONObject offer = new JSONObject().put("cmd", "offer")
                            .put("peer", request.getString("peer")).put("paths", paths);
                    COMMANDS.execute(() -> reply(request, Bridge.command(offer.toString())));
                } else {
                    COMMANDS.execute(() -> {
                        selected = paths.toString();
                        selectedAt = SystemClock.elapsedRealtime();
                        reply(request, new JSONArray().put(paths).put(JSONObject.NULL).toString());
                    });
                }
            } catch (Exception e) { error(request, e); }
        });
    }
}
