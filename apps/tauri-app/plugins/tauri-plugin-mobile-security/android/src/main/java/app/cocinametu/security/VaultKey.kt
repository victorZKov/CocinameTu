package app.cocinametu.security

import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Clave de AndroidKeyStore que el sistema solo deja usar después de identificarse, y una vez por cada
 * identificación. Los `Cipher` que devuelve no cifran ni descifran hasta pasar por `BiometricPrompt`.
 */
internal class VaultKey(private val alias: String = "cocinametu_vault_aes256_v2") {
    private val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    fun encryptCipher(): Cipher {
        // La clave anterior no exigía identificarse. Ninguna versión publicada guardó nada con ella.
        if (keyStore.containsAlias(LEGACY_ALIAS)) keyStore.deleteEntry(LEGACY_ALIAS)
        return try {
            newCipher().apply { init(Cipher.ENCRYPT_MODE, existing() ?: create()) }
        } catch (_: KeyPermanentlyInvalidatedException) {
            // Ha cambiado la huella, la cara o el código: lo cifrado antes ya no se puede abrir.
            delete()
            newCipher().apply { init(Cipher.ENCRYPT_MODE, create()) }
        }
    }

    fun decryptCipher(iv: ByteArray): Cipher {
        val key = checkNotNull(existing()) { "no vault key" }
        return newCipher().apply { init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv)) }
    }

    fun delete() = keyStore.deleteEntry(alias)

    private fun newCipher() = Cipher.getInstance("AES/GCM/NoPadding")

    private fun existing(): SecretKey? = keyStore.getKey(alias, null) as SecretKey?

    private fun create(): SecretKey {
        val spec = KeyGenParameterSpec.Builder(
            alias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            spec.setUserAuthenticationParameters(
                0,
                KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL
            )
        }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            .apply { init(spec.build()) }
            .generateKey()
    }

    private companion object {
        const val LEGACY_ALIAS = "cocinametu_vault_aes256"
    }
}
