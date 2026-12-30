package fr.doniprod.filiroh;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Context;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.SystemClock;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.StandardOpenOption;
import java.util.Arrays;
import java.util.UUID;

/**
 * Avec Windows : -e peer <code de examples/interop_android.rs>.
 * Entre Android : -e host yes, puis -e peer <FILIROH_CODE> -e hostAndroid yes sur le second.
 * Ajouter -e local yes de chaque côté pour imposer la connexion directe sur le LAN.
 * Android 11+ : -e public yes vérifie Téléchargements/Filiroh dans un dossier de test neuf.
 * Ajouter -e groupFiles yes pour les pièces jointes de groupe avec le banc Windows adapté.
 */
public final class InteropTest extends Instrumentation {
    private static final int FILE_LEN = 524_325;
    private static final int NESTED_LEN = 262_157;
    private static final String HOST_LABEL = "Android hôte";
    private static final byte[] SENTINEL = {17, 0, 29, 71};
    private String code;
    private String peer = "";
    private String mine, remote;
    private boolean host, bothAndroid;
    private boolean local;
    private boolean publicTest, groupFiles;
    private File publicFolder;
    private long started;

    @Override public void onCreate(Bundle args) {
        super.onCreate(args);
        code = args == null ? "" : args.getString("peer", "").trim();
        local = args != null && "yes".equals(args.getString("local"));
        publicTest = args != null && "yes".equals(args.getString("public"));
        groupFiles = args != null && "yes".equals(args.getString("groupFiles"));
        host = args != null && "yes".equals(args.getString("host"));
        bothAndroid = host || (args != null && "yes".equals(args.getString("hostAndroid")));
        mine = host ? HOST_LABEL : "Android";
        remote = host ? "Android" : (bothAndroid ? HOST_LABEL : "Windows");
        start();
    }

    @Override public void onStart() {
        File root = null;
        int result = Activity.RESULT_CANCELED;
        Bundle report = new Bundle();
        started = SystemClock.elapsedRealtime();
        try {
            require(host || code.length() >= 12, "Argument requis — -e peer <code> ou -e host yes");
            Context context = getTargetContext();
            DocumentTest.run(context);
            File dir = new File(context.getCacheDir(), "test-" + UUID.randomUUID());
            Files.createDirectory(dir.toPath());
            root = dir;
            if (publicTest) {
                require(Build.VERSION.SDK_INT >= 30, "Le test public requiert Android 11 ou plus récent.");
                File parent = publicParent();
                Files.createDirectories(parent.toPath());
                require(!Files.isSymbolicLink(parent.toPath()), "Dossier de test redirigé");
                File fresh = new File(parent, "interop-" + UUID.randomUUID());
                Files.createDirectory(fresh.toPath());
                publicFolder = fresh;
                Bridge.start(context, root, publicFolder);
            } else {
                Bridge.start(context, root);
            }
            exchange(root);
            report.putString(REPORT_KEY_STREAMRESULT,
                    "\nINTEROP OK — " + mine + " ↔ " + remote
                            + ", messages, fichiers, arborescences et discussion vérifiés dans les deux sens ("
                            + (SystemClock.elapsedRealtime() - started) + " ms).\n");
            result = Activity.RESULT_OK;
        } catch (Throwable error) {
            report.putString(REPORT_KEY_STREAMRESULT, "\nINTEROP ÉCHEC\n" + Log.getStackTraceString(error));
        } finally {
            if (publicFolder != null) {
                try {
                    File parent = publicParent();
                    require(publicFolder.getParentFile().equals(parent)
                                    && publicFolder.getName().matches("interop-[0-9a-f-]{36}")
                                    && !Files.isSymbolicLink(parent.toPath())
                                    && !Files.isSymbolicLink(publicFolder.toPath())
                                    && publicFolder.getCanonicalFile().getParentFile().equals(parent.getCanonicalFile()),
                            "Nettoyage refusé hors du dossier d’essai");
                    removeTestData(publicFolder);
                    require(!publicFolder.exists(), "Le dossier d’essai subsiste");
                } catch (Exception | AssertionError error) {
                    result = Activity.RESULT_CANCELED;
                    report.putString(REPORT_KEY_STREAMRESULT, report.getString(REPORT_KEY_STREAMRESULT, "")
                            + "\nÉCHEC du nettoyage public\n" + Log.getStackTraceString(error));
                }
            }
            if (root != null) removeTestData(root);
            finish(result, report);
        }
    }

    @SuppressWarnings("deprecation")
    private static File publicParent() {
        return new File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "Filiroh");
    }

    private static void removeTestData(File entry) {
        if (entry.isDirectory() && !Files.isSymbolicLink(entry.toPath())) {
            File[] files = entry.listFiles();
            if (files != null) for (File child : files) removeTestData(child);
        }
        if (!entry.delete() && entry.exists()) Log.w("InteropTest", "Résidu en cache — " + entry);
    }

    private static void require(boolean valid, String message) {
        if (!valid) throw new AssertionError(message);
    }

    private static Object command(String cmd, Object... fields) throws Exception {
        JSONObject request = new JSONObject().put("cmd", cmd);
        for (int i = 0; i < fields.length; i += 2) {
            request.put((String) fields[i], fields[i + 1]);
        }
        JSONArray response = new JSONArray(Bridge.command(request.toString()));
        require(response.length() == 2, "Réponse JNI inattendue — " + cmd);
        if (!response.isNull(1)) throw new IOException(cmd + " — " + response.getString(1));
        return response.get(0);
    }

    private interface Condition {
        boolean ready(JSONObject state, JSONArray messages) throws Exception;
    }

    private JSONObject await(String stage, Condition condition) throws Exception {
        return awaitRoom("", stage, condition);
    }

    private void status(String message) {
        Bundle report = new Bundle();
        report.putString(REPORT_KEY_STREAMRESULT, "\n" + message + "\n");
        sendStatus(1, report);
    }

    private JSONObject awaitRoom(String room, String stage, Condition condition) throws Exception {
        status("[" + (SystemClock.elapsedRealtime() - started) + " ms] Attente — " + stage);
        long deadline = SystemClock.elapsedRealtime() + (peer.isEmpty() ? 240_000 : 90_000);
        while (true) {
            JSONObject state = (JSONObject) command("state", "peer", room.isEmpty() ? peer : "", "room", room);
            JSONArray messages = state.getJSONArray("messages");
            for (int i = 0; i < messages.length(); i++) {
                JSONObject message = messages.getJSONObject(i);
                switch (message.getString("status")) {
                    case "failed": case "paused": case "cancelled": case "declined":
                        throw new IOException(stage + " — " + message);
                }
            }
            if (condition.ready(state, messages)) return state;
            if (SystemClock.elapsedRealtime() >= deadline) {
                throw new IOException(stage + " — délai dépassé, contacts " + state.getJSONArray("contacts")
                        + ", messages " + messages + ", relais " + state.getJSONObject("me").getBoolean("relay"));
            }
            Thread.sleep(150);
        }
    }

    private JSONObject contact(JSONObject state) throws Exception {
        JSONArray contacts = state.getJSONArray("contacts");
        for (int i = 0; i < contacts.length(); i++) {
            JSONObject contact = contacts.getJSONObject(i);
            if (peer.equals(contact.getString("id"))) return contact;
        }
        throw new AssertionError("Contact absent — " + remote);
    }

    private static boolean hasText(JSONArray messages, String text, boolean mine) throws Exception {
        for (int i = 0; i < messages.length(); i++) {
            JSONObject m = messages.getJSONObject(i);
            if (m.getBoolean("mine") == mine && text.equals(m.getString("text"))
                    && (!mine || "sent".equals(m.getString("status")))) return true;
        }
        return false;
    }

    private static int count(JSONArray messages, String status, boolean mine) throws Exception {
        int n = 0;
        for (int i = 0; i < messages.length(); i++) {
            JSONObject m = messages.getJSONObject(i);
            if (m.getBoolean("mine") == mine && status.equals(m.getString("status"))) n++;
        }
        return n;
    }

    private String download(String room, JSONArray messages, String name) throws Exception {
        for (int i = 0; i < messages.length(); i++) {
            JSONObject m = messages.getJSONObject(i);
            if (m.getBoolean("mine") || !"offered".equals(m.getString("status"))) continue;
            JSONObject file = m.getJSONObject("file");
            if (!name.equals(file.getString("name"))) continue;
            require(file.getLong("size") <= 1_048_576, "Offre de test trop volumineuse");
            if (room.isEmpty()) command("download", "peer", peer, "id", m.getString("id"));
            else command("room_download", "room", room, "id", m.getString("id"));
            return m.getString("id");
        }
        throw new AssertionError("Offre absente — " + name);
    }

    private static byte[] bytes(int length, int seed) {
        byte[] data = new byte[length];
        for (int i = 0; i < length; i++) data[i] = (byte) ((i * 31 + i / 257 + seed) % 251);
        return data;
    }

    private static JSONArray prepare(File root, String label, int seed) throws IOException {
        File outbox = new File(root, "EnvoisAndroid");
        File file = new File(outbox, label + ".bin");
        File tree = new File(outbox, "Dossier " + label);
        Files.createDirectories(new File(tree, "Été").toPath());
        Files.createDirectory(new File(tree, "vide").toPath());
        Files.write(file.toPath(), bytes(FILE_LEN, seed));
        Files.write(new File(tree, "Été/vue 01.bin").toPath(), bytes(NESTED_LEN, seed + 1));
        Files.createFile(new File(tree, "zéro.txt").toPath());
        return new JSONArray().put(file.getAbsolutePath()).put(tree.getAbsolutePath());
    }

    private static void verifyChildren(File dir, int count) {
        String[] children = dir.list();
        require(children != null && children.length == count, "Contenu du dossier inattendu — " + dir);
    }

    private static void verify(File file, File tree, String label, int seed) throws IOException {
        require(Arrays.equals(Files.readAllBytes(file.toPath()),
                bytes(FILE_LEN, seed)), "Fichier différent — " + label);
        require(Arrays.equals(Files.readAllBytes(new File(tree, "Été/vue 01.bin").toPath()),
                bytes(NESTED_LEN, seed + 1)), "Fichier imbriqué différent — " + label);
        require(Files.readAllBytes(new File(tree, "zéro.txt").toPath()).length == 0,
                "zéro.txt devrait être vide");
        verifyChildren(new File(tree, "vide"), 0);
        verifyChildren(new File(tree, "Été"), 1);
        verifyChildren(tree, 3);
    }

    private File saved(String room, JSONArray messages, String id, String expected) throws Exception {
        for (int i = 0; i < messages.length(); i++) {
            JSONObject message = messages.getJSONObject(i);
            if (message.getBoolean("mine") || !id.equals(message.getString("id"))) continue;
            String name = message.getString("saved_as");
            require(expected.equals(name), "Emplacement attendu " + expected + ", obtenu " + name);
            File local = new File(publicFolder, name);
            Object path = room.isEmpty() ? command("reveal", "peer", peer, "id", id)
                    : command("room_reveal", "room", room, "id", id);
            require(!Files.isSymbolicLink(local.getParentFile().toPath())
                    && !Files.isSymbolicLink(local.toPath()) && local.getCanonicalFile().equals(
                    new File((String) path).getCanonicalFile()), "Chemin de réception incorrect — " + name);
            return local;
        }
        throw new AssertionError("Pièce reçue absente — " + id);
    }

    private static String greeting(String label) {
        return ("Windows".equals(label) ? "Bonjour de " : "Bonjour d’") + label + " 👋";
    }

    private static JSONObject pending(JSONObject state, String expected) throws Exception {
        JSONArray contacts = state.getJSONArray("contacts");
        for (int i = 0; i < contacts.length(); i++) {
            JSONObject c = contacts.getJSONObject(i);
            if ("incoming".equals(c.getString("kind")) && expected.equals(c.getString("name"))) return c;
        }
        return null;
    }

    private void connect() throws Exception {
        String name = host ? HOST_LABEL + " (test)" : "Android-" + code.substring(0, 12);
        command("profile", "name", name, "internet", !local);
        JSONObject me = ((JSONObject) command("state")).getJSONObject("me");
        require(me.getBoolean("internet") != local, "Mode réseau incorrect");
        // Iroh peut publier ses adresses locales après le retour de la commande profile.
        long deadline = SystemClock.elapsedRealtime() + 5_000;
        while ((host || local) && me.getString("lan").isEmpty() && SystemClock.elapsedRealtime() < deadline) {
            Thread.sleep(100);
            me = ((JSONObject) command("state")).getJSONObject("me");
        }
        if (local) {
            require(me.getString("lan").contains("@"), "Adresse Wi-Fi Android absente");
            require(!me.getBoolean("relay"), "Un relais est actif en mode local");
        }
        if (host) {
            String id = me.getString("id");
            String lan = me.getString("lan");
            status("FILIROH_CODE=" + (lan.isEmpty() ? id : lan));
            String expected = "Android-" + id.substring(0, 12);
            JSONObject request = await("invitation Android", (view, list) -> pending(view, expected) != null);
            peer = pending(request, expected).getString("id");
            command("accept", "peer", peer);
            await("premier message du client", (view, list) -> hasText(list, greeting(remote), false));
        } else {
            peer = (String) command("invite", "peer", code);
            JSONObject accepted = await("acceptation par " + remote, (state, messages) ->
                    "friend".equals(contact(state).getString("kind")));
            require((remote + " (test)").equals(contact(accepted).getString("name")), "Profil hôte inattendu");
        }
    }

    private void transfer(File root, String room) throws Exception {
        boolean direct = room.isEmpty();
        String prefix = direct ? "" : "Groupe ";
        int offset = direct ? 0 : 11;
        JSONArray paths = prepare(root, prefix + mine, (host ? 21 : 71) + offset);
        if (direct) command("offer", "peer", peer, "paths", paths);
        else command("room_send", "room", room, "paths", paths);
        JSONObject offered = awaitRoom(room, "deux offres de " + remote, (state, messages) ->
                (!direct || hasText(messages, greeting(remote), false)) && count(messages, "offered", false) == 2);
        JSONArray messages = offered.getJSONArray("messages");
        String label = prefix + remote;
        File inbox = new File(root, "Recus");
        String sender = host ? "Android-" + offered.getJSONObject("me").getString("id").substring(0, 12)
                : remote + " (test)";
        require(sender.equals(contact(offered).getString("name")), "Nom du contact inattendu");
        File destination = new File(publicTest ? publicFolder : inbox, sender);
        File file = new File(destination, label + ".bin");
        File tree = new File(destination, "Dossier " + label);
        File marker = new File(tree, "sentinelle.txt");
        // La première réception privée réserve le dossier du contact.
        // Le même auteur dans la discussion doit le réutiliser sans écraser ses fichiers.
        if (publicTest && !direct) {
            require(destination.isDirectory() && !Files.isSymbolicLink(destination.toPath()),
                    "Dossier du contact absent après la réception privée");
            Files.write(file.toPath(), SENTINEL, StandardOpenOption.CREATE_NEW);
            Files.createDirectory(tree.toPath());
            Files.write(marker.toPath(), SENTINEL, StandardOpenOption.CREATE_NEW);
        }
        String fileId = download(room, messages, file.getName());
        String treeId = download(room, messages, tree.getName());
        // Une offre de groupe reste disponible pour les autres membres. Seuls
        // les envois individuels deviennent « done » après l'accusé du lecteur.
        JSONObject done = awaitRoom(room, direct ? "deux réceptions et deux accusés" : "réceptions de groupe",
                (state, list) -> count(list, "done", false) == 2 && (!direct || count(list, "done", true) == 2));
        if (publicTest) {
            String suffix = direct ? "" : " (1)";
            File savedFile = saved(room, done.getJSONArray("messages"), fileId,
                    sender + "/" + label + suffix + ".bin");
            File savedTree = saved(room, done.getJSONArray("messages"), treeId,
                    sender + "/Dossier " + label + suffix);
            if (!direct) {
                require(!savedFile.equals(file) && !savedTree.equals(tree), "Nom en double non ajusté");
                require(Arrays.equals(Files.readAllBytes(file.toPath()), SENTINEL)
                        && Arrays.equals(Files.readAllBytes(marker.toPath()), SENTINEL),
                        "Un original a été écrasé");
                verifyChildren(tree, 1);
            }
            file = savedFile;
            tree = savedTree;
            if (inbox.exists()) verifyChildren(inbox, 0);
            status("Réception publique vérifiée dans " + sender + " — " + file.getName() + " et " + tree.getName());
        }
        verify(file, tree, label, (host ? 71 : 21) + offset);
        String route = contact(done).getString("route");
        if (local) require("direct".equals(route) && !done.getJSONObject("me").getBoolean("relay"),
                "Trajet local inattendu — " + route);
        status((direct ? "Échange privé" : "Échange de groupe") + " vérifié, route Iroh " + route);
    }

    private void discussion(File root) throws Exception {
        String room;
        if (host) {
            room = (String) command("room_create", "name", "Essai Android", "members", new JSONArray().put(peer));
            awaitRoom(room, "message du membre dans la discussion", (state, list) ->
                    hasText(list, "Discussion depuis " + remote, false));
        } else {
            JSONObject invitation = await("invitation de groupe de " + remote, (state, list) ->
                    state.getJSONArray("rooms").length() == 1
                            && "invited".equals(state.getJSONArray("rooms").getJSONObject(0).getString("kind")));
            room = invitation.getJSONArray("rooms").getJSONObject(0).getString("id");
            command("room_accept", "room", room);
            awaitRoom(room, "adhésion au groupe", (state, list) ->
                    "joined".equals(state.getJSONArray("rooms").getJSONObject(0).getString("kind")));
        }
        command("room_send", "room", room, "text", "Discussion depuis " + mine);
        if (!host) awaitRoom(room, "réponse au groupe", (state, list) ->
                hasText(list, "Discussion depuis " + remote, false));
        if (bothAndroid || (publicTest && groupFiles)) transfer(root, room);
    }

    private void exchange(File root) throws Exception {
        connect();
        command("send", "peer", peer, "text", greeting(mine));
        transfer(root, "");
        discussion(root);
        command("send", "peer", peer, "text", mine + " OK");
        await("confirmation de " + remote, (state, list) ->
                hasText(list, remote + " OK", false) && hasText(list, mine + " OK", true));
        // La lecture modifie les badges, mais aucune ligne de l’historique.
        JSONObject before = (JSONObject) command("state", "peer", peer, "since", "",
                "progressOnly", true, "historyDelta", true);
        command("read", "peer", peer);
        JSONObject after = (JSONObject) command("state", "peer", peer, "since", before.getString("revision"),
                "progressOnly", true, "historyDelta", true);
        require(contact(after).getInt("unread") == 0, "Compteur de lecture incorrect");
        if ("0.6.2".equals(before.getJSONObject("me").getString("version"))) {
            // Le client historique renvoie toujours le fil intégral.
            require(after.getJSONArray("messages").toString().equals(before.getJSONArray("messages").toString()),
                    "Historique 0.6.2 incohérent après lecture");
        } else {
            require(after.getJSONObject("reuse").getInt("from") == 0
                    && after.getJSONObject("reuse").getInt("count") == before.getJSONArray("messages").length()
                    && after.getJSONArray("messages").length() == 0, "Historique incohérent après lecture");
        }
        Thread.sleep(500);
    }
}
