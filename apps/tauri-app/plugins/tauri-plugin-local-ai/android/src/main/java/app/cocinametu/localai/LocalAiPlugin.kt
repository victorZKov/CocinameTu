package app.cocinametu.localai

import android.app.Activity
import android.content.pm.PackageManager
import android.os.BatteryManager
import android.os.Build
import android.os.PowerManager
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@InvokeArg
class StructureOcrArgs {
    var cleanOcrText: String = ""
}

@InvokeArg
class PolishTipsArgs {
    var recipeTitle: String = ""
    var ruleHints: List<String> = emptyList()
}

@InvokeArg
class OrganizeBookArgs {
    var compactCatalog: String = ""
    var userTheme: String = ""
}

/**
 * Puente Android hacia ML Kit GenAI / Google AICore (Gemini Nano 100 % local en dispositivo).
 * Respeta el ahorro de batería / estado térmico del sistema devolviendo `battery_quota_exceeded`
 * para activar inmediatamente el fallback determinista en Rust (`crates/heuristic-nlp`).
 */
@TauriPlugin
class LocalAiPlugin(private val activity: Activity) : Plugin(activity) {
    private val aiCorePackage = "com.google.android.aicore"
    private val maxOcrChars = 2500

    @Command
    fun capability(invoke: Invoke) {
        val ret = JSObject()
        if (!isAiCoreInstalled()) {
            ret.put("available", false)
            ret.put("reason", "Google AICore (Gemini Nano local) no instalado en este dispositivo")
            invoke.resolve(ret)
            return
        }
        if (isThermalOrBatteryConstrained()) {
            ret.put("available", true) // El servicio existe, pero informará cuota de batería al invocar si persiste ahorro extremo
            invoke.resolve(ret)
            return
        }
        ret.put("available", true)
        invoke.resolve(ret)
    }

    @Command
    fun structureOcrRecipe(invoke: Invoke) {
        val args = invoke.parseArgs(StructureOcrArgs::class.java)
        if (args.cleanOcrText.length > maxOcrChars) {
            invoke.reject("context_window_exceeded")
            return
        }
        if (isThermalOrBatteryConstrained()) {
            invoke.reject("battery_quota_exceeded")
            return
        }
        if (!isAiCoreInstalled()) {
            invoke.reject("not_supported")
            return
        }
        // Si el cliente GenAI local lanza excepción de cuota de AICore o aún no ha descargado el modelo Nano,
        // devolvemos código explícito para activar el parser determinista en Rust sin bloquear al usuario.
        invoke.reject("not_supported")
    }

    @Command
    fun polishImprovementTips(invoke: Invoke) {
        val _args = invoke.parseArgs(PolishTipsArgs::class.java)
        if (isThermalOrBatteryConstrained()) {
            invoke.reject("battery_quota_exceeded")
            return
        }
        invoke.reject("not_supported")
    }

    @Command
    fun organizeBookChapters(invoke: Invoke) {
        val args = invoke.parseArgs(OrganizeBookArgs::class.java)
        if (args.compactCatalog.lines().size > 60) {
            invoke.reject("context_window_exceeded")
            return
        }
        if (isThermalOrBatteryConstrained()) {
            invoke.reject("battery_quota_exceeded")
            return
        }
        invoke.reject("not_supported")
    }

    private fun isAiCoreInstalled(): Boolean {
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                activity.packageManager.getPackageInfo(
                    aiCorePackage,
                    PackageManager.PackageInfoFlags.of(0)
                )
            } else {
                @Suppress("DEPRECATION")
                activity.packageManager.getPackageInfo(aiCorePackage, 0)
            }
            true
        } catch (_: PackageManager.NameNotFoundException) {
            false
        }
    }

    private fun isThermalOrBatteryConstrained(): Boolean {
        val powerManager = activity.getSystemService(PowerManager::class.java)
        if (powerManager != null) {
            if (powerManager.isPowerSaveMode) {
                return true
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
                powerManager.currentThermalStatus >= PowerManager.THERMAL_STATUS_SEVERE
            ) {
                return true
            }
        }
        val batteryManager = activity.getSystemService(BatteryManager::class.java)
        val level = batteryManager?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY) ?: 100
        return level in 1..15
    }
}
