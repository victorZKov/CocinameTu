package app.cocinametu.security

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Base64
import android.view.WindowManager
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.fragment.app.FragmentActivity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import javax.crypto.Cipher

@InvokeArg
class PromptArgs {
    var title: String = "Seguridad CocinameTu"
    var reason: String = "Confirma tu identidad"
}

@InvokeArg
class StoreSecretArgs {
    var keyId: String = ""
    var secret: String = ""
    var title: String = "Seguridad CocinameTu"
    var reason: String = "Guardar clave en bóveda local"
}

@InvokeArg
class ReadSecretArgs {
    var keyId: String = ""
    var title: String = "Seguridad CocinameTu"
    var reason: String = "Desbloquear clave de bóveda local"
}

@InvokeArg
class DeleteSecretArgs {
    var keyId: String = ""
}

@InvokeArg
class SetWakeLockArgs {
    var enabled: Boolean = false
}

@InvokeArg
class SetPrivacyScreenArgs {
    var enabled: Boolean = false
}

@InvokeArg
class ShareTextArgs {
    var text: String = ""
}

@InvokeArg
class ShareFileArgs {
    var path: String = ""
    var mimeType: String = "application/octet-stream"
}

@TauriPlugin
class MobileSecurityPlugin(private val activity: Activity) : Plugin(activity) {
    private val vaultKey = VaultKey()
    private val prefsName = "cocinametu_secure_vault_v2"

    @Volatile
    private var wakeLockActive = false

    @Command
    fun status(invoke: Invoke) {
        val manager = BiometricManager.from(activity)
        val authenticators = allowedAuthenticators(Build.VERSION.SDK_INT)
        val canAuth = manager.canAuthenticate(authenticators) == BiometricManager.BIOMETRIC_SUCCESS
        val hasBiometric = manager.canAuthenticate(
            authenticators and BiometricManager.Authenticators.DEVICE_CREDENTIAL.inv()
        ) == BiometricManager.BIOMETRIC_SUCCESS

        val ret = JSObject()
        ret.put("biometricsAvailable", canAuth)
        ret.put("biometricKind", if (hasBiometric) "android_biometric" else "none")
        ret.put("secureStorageAvailable", true)
        ret.put("wakeLockActive", wakeLockActive)
        invoke.resolve(ret)
    }

    @Command
    fun confirmBiometric(invoke: Invoke) {
        val args = invoke.parseArgs(PromptArgs::class.java)
        runBiometricPrompt(args.title, args.reason, null,
            onSuccess = { invoke.resolve() },
            onRejected = { invoke.reject("biometric_rejected") }
        )
    }

    @Command
    fun vaultStoreSecret(invoke: Invoke) {
        val args = invoke.parseArgs(StoreSecretArgs::class.java)
        if (!vaultIsAvailable()) {
            invoke.reject("not_available")
            return
        }
        val cipher = try {
            vaultKey.encryptCipher()
        } catch (e: Exception) {
            invoke.reject("keystore_error: ${e.javaClass.simpleName}")
            return
        }
        runBiometricPrompt(args.title, args.reason, cipher,
            onSuccess = { unlocked ->
                try {
                    val encrypted = unlocked!!.doFinal(args.secret.toByteArray(Charsets.UTF_8))
                    val packed = Base64.encodeToString(unlocked.iv, Base64.NO_WRAP) + ":" +
                        Base64.encodeToString(encrypted, Base64.NO_WRAP)
                    vaultPrefs().edit().putString(args.keyId, packed).apply()
                    invoke.resolve()
                } catch (e: Exception) {
                    invoke.reject("keystore_error: ${e.javaClass.simpleName}")
                }
            },
            onRejected = { invoke.reject("biometric_rejected") }
        )
    }

    @Command
    fun vaultReadSecret(invoke: Invoke) {
        val args = invoke.parseArgs(ReadSecretArgs::class.java)
        val packed = vaultPrefs().getString(args.keyId, null)
        if (packed == null) {
            val ret = JSObject()
            ret.put("secret", null)
            invoke.resolve(ret)
            return
        }
        if (!vaultIsAvailable()) {
            invoke.reject("not_available")
            return
        }
        val ciphertext: ByteArray
        val cipher: Cipher
        try {
            val parts = packed.split(":")
            ciphertext = Base64.decode(parts[1], Base64.NO_WRAP)
            cipher = vaultKey.decryptCipher(Base64.decode(parts[0], Base64.NO_WRAP))
        } catch (e: Exception) {
            invoke.reject("keystore_error: ${e.javaClass.simpleName}")
            return
        }
        runBiometricPrompt(args.title, args.reason, cipher,
            onSuccess = { unlocked ->
                try {
                    val ret = JSObject()
                    ret.put("secret", String(unlocked!!.doFinal(ciphertext), Charsets.UTF_8))
                    invoke.resolve(ret)
                } catch (e: Exception) {
                    invoke.reject("keystore_error: ${e.javaClass.simpleName}")
                }
            },
            onRejected = { invoke.reject("biometric_rejected") }
        )
    }

    @Command
    fun vaultDeleteSecret(invoke: Invoke) {
        val args = invoke.parseArgs(DeleteSecretArgs::class.java)
        val prefs = vaultPrefs()
        val existed = prefs.contains(args.keyId)
        prefs.edit().remove(args.keyId).apply()
        val ret = JSObject()
        ret.put("deleted", existed)
        invoke.resolve(ret)
    }

    @Command
    fun setWakeLock(invoke: Invoke) {
        val args = invoke.parseArgs(SetWakeLockArgs::class.java)
        activity.runOnUiThread {
            if (args.enabled) {
                activity.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            } else {
                activity.window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            }
            wakeLockActive = args.enabled
            val ret = JSObject()
            ret.put("enabled", args.enabled)
            invoke.resolve(ret)
        }
    }

    @Command
    fun setPrivacyScreen(invoke: Invoke) {
        val args = invoke.parseArgs(SetPrivacyScreenArgs::class.java)
        activity.runOnUiThread {
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    activity.setRecentsScreenshotEnabled(!args.enabled)
                } else if (args.enabled) {
                    // Antes de Android 13 la única forma impide también las capturas de pantalla.
                    activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
                } else {
                    activity.window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
                }
                invoke.resolve()
            } catch (e: Exception) {
                invoke.reject("privacy_screen_failed: ${e.javaClass.simpleName}")
            }
        }
    }

    @Command
    fun shareText(invoke: Invoke) {
        val args = invoke.parseArgs(ShareTextArgs::class.java)
        val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, args.text)
        openShareMenu(invoke, send)
    }

    @Command
    fun shareFile(invoke: Invoke) {
        val args = invoke.parseArgs(ShareFileArgs::class.java)
        try {
            val uri = FileProvider.getUriForFile(
                activity, "${activity.packageName}.fileprovider", File(args.path)
            )
            val send = Intent(Intent.ACTION_SEND)
                .setType(args.mimeType)
                .putExtra(Intent.EXTRA_STREAM, uri)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            openShareMenu(invoke, send)
        } catch (e: IllegalArgumentException) {
            invoke.reject("share_failed: ${e.localizedMessage}")
        }
    }

    private fun openShareMenu(invoke: Invoke, send: Intent) {
        activity.runOnUiThread {
            try {
                activity.startActivity(Intent.createChooser(send, null))
                invoke.resolve()
            } catch (e: Exception) {
                invoke.reject("share_failed: ${e.localizedMessage}")
            }
        }
    }

    private fun vaultPrefs() = activity.getSharedPreferences(prefsName, Context.MODE_PRIVATE)

    private fun vaultIsAvailable(): Boolean =
        BiometricManager.from(activity).canAuthenticate(vaultAuthenticators(Build.VERSION.SDK_INT)) ==
            BiometricManager.BIOMETRIC_SUCCESS

    /** Con `cipher`, la clave solo funciona si el sistema ha comprobado quién es la persona. */
    private fun runBiometricPrompt(
        title: String,
        reason: String,
        cipher: Cipher?,
        onSuccess: (Cipher?) -> Unit,
        onRejected: () -> Unit
    ) {
        val fragActivity = activity as? FragmentActivity
        if (fragActivity == null) {
            onRejected()
            return
        }
        fragActivity.runOnUiThread {
            val executor = ContextCompat.getMainExecutor(fragActivity)
            val prompt = BiometricPrompt(
                fragActivity,
                executor,
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        onSuccess(result.cryptoObject?.cipher)
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        onRejected()
                    }
                }
            )
            val sdk = Build.VERSION.SDK_INT
            val authenticators =
                if (cipher == null) allowedAuthenticators(sdk) else vaultAuthenticators(sdk)
            val info = BiometricPrompt.PromptInfo.Builder()
                .setTitle(title)
                .setSubtitle(reason)
                .setAllowedAuthenticators(authenticators)
            if (authenticators and BiometricManager.Authenticators.DEVICE_CREDENTIAL == 0) {
                info.setNegativeButtonText("Cancelar")
            }
            if (cipher == null) {
                prompt.authenticate(info.build())
            } else {
                prompt.authenticate(info.build(), BiometricPrompt.CryptoObject(cipher))
            }
        }
    }
}

internal fun allowedAuthenticators(sdkInt: Int): Int =
    if (sdkInt >= Build.VERSION_CODES.R) {
        BiometricManager.Authenticators.BIOMETRIC_STRONG or
            BiometricManager.Authenticators.DEVICE_CREDENTIAL
    } else {
        BiometricManager.Authenticators.BIOMETRIC_WEAK or
            BiometricManager.Authenticators.DEVICE_CREDENTIAL
    }

/** Antes de Android 11 una clave ligada a cada uso no admite el código del móvil, solo huella o cara. */
internal fun vaultAuthenticators(sdkInt: Int): Int =
    if (sdkInt >= Build.VERSION_CODES.R) {
        BiometricManager.Authenticators.BIOMETRIC_STRONG or
            BiometricManager.Authenticators.DEVICE_CREDENTIAL
    } else {
        BiometricManager.Authenticators.BIOMETRIC_STRONG
    }
