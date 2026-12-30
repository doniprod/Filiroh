package fr.doniprod.filiroh;

import android.content.Context;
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

    private static native String init(Context context, String root);
    static native String command(String json);
    static native String preparePhoto(String path);
    static native byte[] photo(String hash);

    static synchronized void start(Context context, File root) throws IOException {
        if (root.equals(active)) return;
        if (active != null) throw new IOException("Un autre profil est en cours d’utilisation.");
        if (!root.isDirectory() && !root.mkdirs()) throw new IOException("Dossier privé inaccessible.");
        String error = init(context.getApplicationContext(), root.getAbsolutePath());
        if (!error.isEmpty()) throw new IOException(error);
        active = root;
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
