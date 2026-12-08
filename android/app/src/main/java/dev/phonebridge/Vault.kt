package dev.phonebridge

import android.content.SharedPreferences
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The device token is encrypted with an AES-256-GCM key that lives in the Android Keystore
 * (hardware-backed where the phone has it) and can never be exported, so a copy of the app's
 * files is useless on another device.
 */
object Vault {
    private const val ALIAS = "phone-bridge-token"

    private fun key(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
            init(KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build())
        }.generateKey()
    }

    fun put(prefs: SharedPreferences, token: String) {
        putSecret(prefs, "token", token)
        prefs.edit().remove("token").apply()
    }

    fun get(prefs: SharedPreferences): String? {
        prefs.getString("token", null)?.let { put(prefs, it); return it } // migrate an old plain-text token
        return getSecret(prefs, "token")
    }

    /** Stores [value] encrypted under "<name>_enc" (the token, the Wi-Fi Direct passphrase). */
    fun putSecret(prefs: SharedPreferences, name: String, value: String) {
        val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()) }
        val blob = c.iv + c.doFinal(value.toByteArray())
        prefs.edit().putString("${name}_enc", Base64.encodeToString(blob, Base64.NO_WRAP)).apply()
    }

    fun getSecret(prefs: SharedPreferences, name: String): String? {
        val blob = Base64.decode(prefs.getString("${name}_enc", null) ?: return null, Base64.NO_WRAP)
        val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, blob, 0, 12)) }
        return String(c.doFinal(blob, 12, blob.size - 12))
    }
}
