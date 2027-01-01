package app.cocinametu.security

import android.security.keystore.UserNotAuthenticatedException
import androidx.biometric.BiometricManager.Authenticators
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import javax.crypto.Cipher
import javax.crypto.IllegalBlockSizeException
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Necesita Android 11 o posterior, con código y huella puestos. `vaultRoundTripAfterAuthentication`
 * enseña dos avisos del sistema y hay que poner la huella en cada uno
 * (en el emulador: `adb emu finger touch 1`).
 */
@RunWith(AndroidJUnit4::class)
class VaultKeyTest {
    private val key = VaultKey("cocinametu_vault_test")

    @After
    fun cleanUp() = key.delete()

    @Test
    fun keyDoesNotWorkWithoutAuthentication() {
        val cipher = key.encryptCipher()
        val error = assertThrows(Exception::class.java) { cipher.doFinal("secreto".toByteArray()) }
        assertTrue(
            "$error / ${error.cause}",
            error is UserNotAuthenticatedException ||
                (error is IllegalBlockSizeException && "${error.cause}".contains("not authenticated"))
        )
    }

    @Test
    fun vaultRoundTripAfterAuthentication() {
        ActivityScenario.launch(VaultTestActivity::class.java).use { scenario ->
            val locked = authenticate(scenario, key.encryptCipher())
            val encrypted = locked.doFinal("secreto".toByteArray())
            val opened = authenticate(scenario, key.decryptCipher(locked.iv))
            assertEquals("secreto", String(opened.doFinal(encrypted)))
        }
    }

    private fun authenticate(scenario: ActivityScenario<VaultTestActivity>, cipher: Cipher): Cipher {
        val unlocked = CompletableFuture<Cipher>()
        scenario.onActivity { activity ->
            val callback = object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    unlocked.complete(result.cryptoObject?.cipher)
                }

                override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                    unlocked.completeExceptionally(IllegalStateException("$errorCode $errString"))
                }
            }
            val info = BiometricPrompt.PromptInfo.Builder()
                .setTitle("Prueba")
                .setAllowedAuthenticators(
                    Authenticators.BIOMETRIC_STRONG or Authenticators.DEVICE_CREDENTIAL
                )
                .build()
            BiometricPrompt(activity, ContextCompat.getMainExecutor(activity), callback)
                .authenticate(info, BiometricPrompt.CryptoObject(cipher))
        }
        return unlocked.get(40, TimeUnit.SECONDS)
    }
}
