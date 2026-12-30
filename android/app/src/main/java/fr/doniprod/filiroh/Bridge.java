package fr.doniprod.filiroh;

import android.content.Context;
import android.os.Build;
import android.util.Log;

import org.json.JSONArray;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;

import java.io.File;
import java.io.IOException;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import java.util.Arrays;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** Accès natif réservé à l'application, jamais exposé directement à la page. */
final class Bridge {
    private static final String ALIAS = "Filiroh.identity.v1";
    private static File active;
    static { System.loadLibrary("filiroh"); }

    private static native String init(Context context, String root, String downloads, boolean legacy);
    private static native String nextSave(String previous, String name);
    static native String command(String json);
    static native String preparePhoto(String path);
    static native byte[] photo(String hash);

    static synchronized void start(Context context, File root) throws IOException {
        File publicFolder = Build.VERSION.SDK_INT >= 30 && root.equals(context.getFilesDir())
                ? Documents.downloads() : null;
        start(context, root, publicFolder);
    }

    static synchronized void start(Context context, File root, File publicFolder) throws IOException {
        if (root.equals(active)) return;
        if (active != null) throw new IOException("Un autre profil est en cours d’utilisation.");
        if (!root.isDirectory() && !root.mkdirs()) throw new IOException("Dossier privé inaccessible.");
        boolean legacy = Build.VERSION.SDK_INT < 30 && root.equals(context.getFilesDir());
        Context app = context.getApplicationContext();
        String error = init(app, root.getAbsolutePath(),
                publicFolder == null ? "" : publicFolder.getAbsolutePath(), legacy);
        if (!error.isEmpty()) throw new IOException(error);
        active = root;
        if (legacy) {
            Thread worker = new Thread(() -> saveReceived(app), "Filiroh-Documents");
            worker.setDaemon(true);
            worker.start();
        }
    }

    // Sur Android 8 à 10, le moteur reçoit dans son espace privé, puis ce
    // travailleur unique écrit dans le dossier préalablement autorisé.
    private static void saveReceived(Context app) {
        String previous = "", saved = "";
        while (true) {
            String result = nextSave(previous, saved);
            if (result.isEmpty()) {
                Log.e("Filiroh", "File d’enregistrement indisponible.");
                return;
            }
            File source;
            try {
                JSONArray job = new JSONArray(result);
                previous = job.getString(0);
                source = new File(job.getString(1));
            } catch (org.json.JSONException invalid) {
                Log.e("Filiroh", "Demande d’enregistrement incorrecte.");
                return;
            }
            try {
                saved = Documents.exportLegacy(app, source);
            } catch (IOException | RuntimeException failure) {
                // L’erreur reste visible sur le message et l’original est conservé.
                saved = "";
            }
        }
    }

    /** Le chiffrement de la clé Iroh est lié au coffre de cette installation. */
    private static byte[] protect(byte[] input, boolean encrypt) throws GeneralSecurityException, IOException {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        SecretKey key = (SecretKey) store.getKey(ALIAS, null);
        if (key == null && encrypt) {
            KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
            generator.init(new KeyGenParameterSpec.Builder(ALIAS,
                    KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256).build());
            key = generator.generateKey();
        }
        if (key == null) throw new GeneralSecurityException("Clé locale indisponible.");
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        if (encrypt) {
            try {
                cipher.init(Cipher.ENCRYPT_MODE, key);
                byte[] nonce = cipher.getIV();
                if (nonce.length != 12) throw new GeneralSecurityException("IV invalide.");
                byte[] data = cipher.doFinal(input);
                byte[] blob = Arrays.copyOf(nonce, nonce.length + data.length);
                System.arraycopy(data, 0, blob, nonce.length, data.length);
                return blob;
            } finally {
                Arrays.fill(input, (byte) 0);
            }
        }
        if (input.length != 60) throw new GeneralSecurityException("Identité invalide.");
        cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, input, 0, 12));
        return cipher.doFinal(input, 12, input.length - 12);
    }
}
