package app.cocinametu.localspeech

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.speech.ModelDownloadListener
import android.speech.RecognitionListener
import android.speech.RecognitionSupport
import android.speech.RecognitionSupportCallback
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer as PlatformSpeechRecognizer
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.appcompat.app.AppCompatActivity
import app.tauri.PermissionState
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.mlkit.genai.common.DownloadStatus
import com.google.mlkit.genai.common.FeatureStatus
import com.google.mlkit.genai.common.audio.AudioSource
import com.google.mlkit.genai.speechrecognition.SpeechRecognition
import com.google.mlkit.genai.speechrecognition.SpeechRecognizer as MlKitSpeechRecognizer
import com.google.mlkit.genai.speechrecognition.SpeechRecognizerOptions
import com.google.mlkit.genai.speechrecognition.SpeechRecognizerResponse
import com.google.mlkit.genai.speechrecognition.speechRecognizerOptions
import com.google.mlkit.genai.speechrecognition.speechRecognizerRequest
import java.util.Locale
import kotlin.coroutines.resume
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.firstOrNull
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull

private const val TAG = "LocalSpeech"
private const val MICROPHONE = "microphone"
private const val DEFAULT_LANGUAGE_TAG = "es-ES"

// Mismos textos que `SpeechEngineKind` y los códigos de error del lado Rust.
private const val ENGINE_MLKIT = "android_mlkit_genai"
private const val ENGINE_PLATFORM = "android_on_device_recognizer"
private const val CODE_PERMISSION_DENIED = "permission_denied"
private const val CODE_MODEL_MISSING = "model_missing"
private const val CODE_UNSUPPORTED = "unsupported"
private const val CODE_ENGINE_FAILURE = "engine_failure"

/** Tiempo máximo de cada consulta de disponibilidad a un motor. */
private const val CHECK_TIMEOUT_MS = 2_500L

/** Tiempo que `startCapture` espera a que el motor confirme que escucha o avise de un fallo. */
private const val PLATFORM_START_CONFIRM_MS = 1_500L
private const val MLKIT_START_CONFIRM_MS = 600L

/** Tiempo que `stopCapture` espera el texto definitivo del audio que el motor ya tiene. */
private const val FINAL_TEXT_WAIT_MS = 1_200L

/** Separación mínima entre dos avisos de nivel de sonido. */
private const val LEVEL_INTERVAL_MS = 80L

/** Espera antes de arrancar otra sesión de reconocimiento del sistema tras cerrarse la anterior. */
private const val RESTART_DELAY_MS = 120L

/** Tiempo que ML Kit tiene para cerrar una sesión de reconocimiento antes de arrancar la siguiente. */
private const val RUN_CLOSE_WAIT_MS = 1_000L

/** Tiempo máximo que `prepareModel` espera la descarga del modelo antes de devolver el estado. */
private const val DOWNLOAD_WAIT_MS = 5 * 60_000L
private const val DOWNLOAD_POLL_MS = 2_000L
private const val DOWNLOAD_POLL_TOTAL_MS = 60_000L

@InvokeArg
class LocaleArgs {
    var locale: String = DEFAULT_LANGUAGE_TAG
}

@InvokeArg
class StartCaptureArgs {
    var locale: String = DEFAULT_LANGUAGE_TAG
    var captureId: Long = 0
    lateinit var channel: Channel
}

@InvokeArg
class ContinueRecognitionArgs {
    var captureId: Long = 0
}

@InvokeArg
class StopCaptureArgs {
    var finalize: Boolean = false
}

/** Motor de transcripción elegido para un idioma. `ready` es `false` si falta descargar el modelo. */
private sealed class Engine {
    abstract val kind: String
    abstract val languageTag: String
    abstract val ready: Boolean

    data class MlKit(
        val mode: Int,
        override val languageTag: String,
        override val ready: Boolean,
    ) : Engine() {
        override val kind: String = ENGINE_MLKIT
    }

    data class Platform(
        override val languageTag: String,
        override val ready: Boolean,
    ) : Engine() {
        override val kind: String = ENGINE_PLATFORM
    }
}

/** `stopCapture` pendiente de responder. Acumula el texto definitivo que el motor entrega al cerrar. */
private class PendingStop(private val invoke: Invoke) {
    private val text = StringBuilder()
    private var confidence: Float? = null

    fun add(segment: String, segmentConfidence: Float?) {
        if (text.isNotEmpty()) {
            text.append(' ')
        }
        text.append(segment.trim())
        confidence = segmentConfidence
    }

    fun resolve() {
        val result = JSObject()
        if (text.isNotEmpty()) {
            result.put("finalText", text.toString())
            confidence?.let { result.put("confidence", it.toDouble()) }
        }
        invoke.resolve(result)
    }
}

/**
 * Dictado con transcripción en el dispositivo.
 *
 * Solo abre el micrófono y entrega lo que reconoce el motor. Las reglas de la sesión (encadenar,
 * pausar por silencio, detener, cancelar) están en Rust, en `session.rs`.
 *
 * Motores, por orden de preferencia:
 * 1. ML Kit GenAI Speech Recognition (`com.google.mlkit:genai-speech-recognition`), Android 12 o posterior.
 * 2. `SpeechRecognizer.createOnDeviceSpeechRecognizer`, Android 12 o posterior.
 *
 * No se usa nunca `SpeechRecognizer.createSpeechRecognizer`: el reconocedor por defecto puede enviar
 * el audio a servidores. Tampoco se usa `EXTRA_PREFER_OFFLINE`, que no garantiza nada.
 *
 * El audio no se guarda ni se copia: este código no recibe las muestras, solo el texto y el nivel.
 * Los registros de Logcat llevan códigos de error, nunca el texto dictado.
 */
@TauriPlugin(
    permissions = [Permission(strings = [Manifest.permission.RECORD_AUDIO], alias = MICROPHONE)]
)
class LocalSpeechPlugin(private val activity: Activity) : Plugin(activity) {
    // Todo el estado se toca solo desde el hilo principal: los comandos llegan por él, las
    // corrutinas usan `Dispatchers.Main` y `SpeechRecognizer` exige ese hilo.
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val mainHandler = Handler(Looper.getMainLooper())
    private var capture: Capture? = null

    /** Idiomas que el reconocedor del sistema rechazó al arrancar, cuando no se puede consultar antes. */
    private val languagesRejectedByPlatform = mutableSetOf<String>()

    // ---------------------------------------------------------------------------------------------
    // Comandos que invoca Rust
    // ---------------------------------------------------------------------------------------------

    /** Estado del dictado para un idioma. No muestra ningún diálogo de permisos. */
    @Command
    fun status(invoke: Invoke) {
        val args = invoke.parseArgs(LocaleArgs::class.java)
        launchCommand(invoke) {
            invoke.resolve(statusOf(args.locale, resolveEngine(args.locale)))
        }
    }

    /** Pide al sistema que descargue el modelo del idioma y devuelve el estado posterior. */
    @Command
    fun prepareModel(invoke: Invoke) {
        val args = invoke.parseArgs(LocaleArgs::class.java)
        launchCommand(invoke) {
            val engine = resolveEngine(args.locale)
            if (engine != null && !engine.ready) {
                when (engine) {
                    is Engine.MlKit -> downloadMlKitModel(engine)
                    is Engine.Platform ->
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                            downloadPlatformModel(engine, candidateTags(args.locale))
                        }
                }
            }
            invoke.resolve(statusOf(args.locale, resolveEngine(args.locale)))
        }
    }

    /** Pide el permiso de micrófono si el usuario no ha decidido, abre el micrófono y empieza a transcribir. */
    @Command
    fun startCapture(invoke: Invoke) {
        val args = invoke.parseArgs(StartCaptureArgs::class.java)
        launchCommand(invoke) { openCapture(invoke, args, mayAskPermission = true) }
    }

    /** Continúa `startCapture` cuando el usuario responde al diálogo del permiso de micrófono. */
    @PermissionCallback
    fun microphonePermissionResult(invoke: Invoke) {
        val args = invoke.parseArgs(StartCaptureArgs::class.java)
        launchCommand(invoke) { openCapture(invoke, args, mayAskPermission = false) }
    }

    /** Arranca otra sesión de reconocimiento con la misma captura, cuando el sistema cerró la anterior. */
    @Command
    fun continueRecognition(invoke: Invoke) {
        val args = invoke.parseArgs(ContinueRecognitionArgs::class.java)
        launchCommand(invoke) {
            // Si la captura ya se cerró, Rust lo sabrá por la señal `interrupted` o `failure` que
            // se envió antes de cerrarla. Aquí no hay nada que hacer.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                val current = capture
                if (current != null && current.id == args.captureId) {
                    current.continueRun()
                }
            }
            invoke.resolve()
        }
    }

    /**
     * Cierra el reconocimiento y suelta el micrófono. Con `finalize`, espera como mucho
     * [FINAL_TEXT_WAIT_MS] el texto definitivo del audio ya recibido y lo devuelve en `finalText`.
     * Siempre responde.
     */
    @Command
    fun stopCapture(invoke: Invoke) {
        val args = invoke.parseArgs(StopCaptureArgs::class.java)
        launchCommand(invoke) {
            val current = capture
            if (current == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
                invoke.resolve(JSObject())
            } else {
                current.stop(args.finalize, invoke)
            }
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Ciclo de vida
    // ---------------------------------------------------------------------------------------------

    /** La app deja de verse: no se sigue escuchando en segundo plano. */
    override fun onStop(activity: AppCompatActivity) {
        if (activity === this.activity) {
            interruptCapture()
        }
    }

    override fun onDestroy(activity: AppCompatActivity) {
        if (activity === this.activity) {
            interruptCapture()
        }
    }

    private fun interruptCapture() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            capture?.interrupt()
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Estado y elección de motor
    // ---------------------------------------------------------------------------------------------

    private fun launchCommand(invoke: Invoke, block: suspend () -> Unit) {
        scope.launch {
            try {
                block()
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                Log.e(TAG, "fallo en el comando ${invoke.command}", error)
                invoke.reject(error.toString(), CODE_ENGINE_FAILURE)
            }
        }
    }

    private fun statusOf(requestedLocale: String, engine: Engine?): JSObject {
        val result = JSObject()
        if (engine == null) {
            result.put("availability", "unsupported")
            result.put("locale", requestedLocale)
            result.put("onDevice", false)
            return result
        }
        // Mismo orden que en Rust: denegado > falta el modelo > falta pedir permiso > disponible.
        val permission = getPermissionState(MICROPHONE)
        val availability = when {
            permission == PermissionState.DENIED -> "permission_denied"
            !engine.ready -> "model_download_required"
            permission != PermissionState.GRANTED -> "permission_required"
            else -> "available"
        }
        result.put("availability", availability)
        result.put("locale", engine.languageTag)
        result.put("engine", engine.kind)
        result.put("onDevice", true)
        return result
    }

    /**
     * Elige el motor para un idioma. Prefiere un motor que ya pueda transcribir; si ninguno puede,
     * devuelve uno cuyo modelo se pueda descargar, con `ready = false`. Entre los que necesitan
     * descarga, el paquete de idioma (modo básico) va antes que el modelo generativo, que ocupa
     * mucho más.
     */
    private suspend fun resolveEngine(requestedLocale: String): Engine? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            return null
        }
        if (!activity.packageManager.hasSystemFeature(PackageManager.FEATURE_MICROPHONE)) {
            return null
        }
        val tags = candidateTags(requestedLocale)

        val advanced = mlKitEngine(tags, SpeechRecognizerOptions.Mode.MODE_ADVANCED)
        if (advanced?.ready == true) {
            return advanced
        }
        val basic = mlKitEngine(tags, SpeechRecognizerOptions.Mode.MODE_BASIC)
        if (basic?.ready == true) {
            return basic
        }
        val platform = platformEngine(tags)
        if (platform?.ready == true) {
            return platform
        }
        return basic ?: platform ?: advanced
    }

    /** Etiquetas de idioma que se prueban, en orden: la pedida y, para el español, `es-ES`. */
    private fun candidateTags(requestedLocale: String): List<String> {
        val tag = requestedLocale.trim().replace('_', '-').ifEmpty { DEFAULT_LANGUAGE_TAG }
        val spanish = Locale.forLanguageTag(tag).language == "es"
        return if (spanish && !tag.equals(DEFAULT_LANGUAGE_TAG, ignoreCase = true)) {
            listOf(tag, DEFAULT_LANGUAGE_TAG)
        } else {
            listOf(tag)
        }
    }

    // ---------------------------------------------------------------------------------------------
    // ML Kit GenAI Speech Recognition
    // ---------------------------------------------------------------------------------------------

    private fun mlKitOptions(languageTag: String, mode: Int): SpeechRecognizerOptions =
        speechRecognizerOptions {
            locale = Locale.forLanguageTag(languageTag)
            preferredMode = mode
        }

    private suspend fun mlKitEngine(tags: List<String>, mode: Int): Engine.MlKit? {
        var downloadable: Engine.MlKit? = null
        for (tag in tags) {
            when (mlKitStatus(tag, mode)) {
                FeatureStatus.AVAILABLE -> return Engine.MlKit(mode, tag, ready = true)
                FeatureStatus.DOWNLOADABLE, FeatureStatus.DOWNLOADING ->
                    if (downloadable == null) {
                        downloadable = Engine.MlKit(mode, tag, ready = false)
                    }
            }
        }
        return downloadable
    }

    private suspend fun mlKitStatus(languageTag: String, mode: Int): Int {
        var client: MlKitSpeechRecognizer? = null
        return try {
            val created = SpeechRecognition.getClient(mlKitOptions(languageTag, mode))
            client = created
            withTimeoutOrNull(CHECK_TIMEOUT_MS) { created.checkStatus() } ?: FeatureStatus.UNAVAILABLE
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Log.w(TAG, "ML Kit no puede dar su estado (modo $mode): ${error.javaClass.simpleName}")
            FeatureStatus.UNAVAILABLE
        } catch (error: LinkageError) {
            // Falta en el dispositivo un componente del que depende ML Kit.
            Log.w(TAG, "ML Kit no está disponible: ${error.javaClass.simpleName}")
            FeatureStatus.UNAVAILABLE
        } finally {
            closeQuietly(client)
        }
    }

    private suspend fun downloadMlKitModel(engine: Engine.MlKit) {
        var client: MlKitSpeechRecognizer? = null
        try {
            val created = SpeechRecognition.getClient(mlKitOptions(engine.languageTag, engine.mode))
            client = created
            val last = withTimeoutOrNull(DOWNLOAD_WAIT_MS) {
                created.download().firstOrNull { status ->
                    status is DownloadStatus.DownloadCompleted || status is DownloadStatus.DownloadFailed
                }
            }
            if (last is DownloadStatus.DownloadFailed) {
                Log.w(TAG, "ML Kit no pudo descargar el modelo: código ${last.e.errorCode}")
            }
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Log.w(TAG, "fallo al descargar el modelo de ML Kit: ${error.javaClass.simpleName}")
        } finally {
            closeQuietly(client)
        }
    }

    private fun closeQuietly(resource: AutoCloseable?) {
        try {
            resource?.close()
        } catch (error: Exception) {
            Log.w(TAG, "fallo al cerrar un recurso de voz: ${error.javaClass.simpleName}")
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Reconocedor en el dispositivo del sistema
    // ---------------------------------------------------------------------------------------------

    /**
     * Único punto donde se crea el reconocedor del sistema. `createOnDeviceSpeechRecognizer` lanza
     * `UnsupportedOperationException` si el dispositivo no tiene reconocimiento local; no hay
     * reconocedor alternativo.
     */
    @RequiresApi(Build.VERSION_CODES.S)
    @Suppress("DEPRECATION")
    private fun createPlatformRecognizer(): PlatformSpeechRecognizer =
        PlatformSpeechRecognizer.createOnDeviceSpeechRecognizer(activity.applicationContext)

    @RequiresApi(Build.VERSION_CODES.S)
    @Suppress("DEPRECATION")
    private fun platformRecognizerAvailable(): Boolean =
        try {
            PlatformSpeechRecognizer.isOnDeviceRecognitionAvailable(activity.applicationContext)
        } catch (error: Exception) {
            false
        }

    private fun recognizerIntent(languageTag: String): Intent =
        Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
            putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            putExtra(RecognizerIntent.EXTRA_LANGUAGE, languageTag)
            putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
            putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
        }

    @RequiresApi(Build.VERSION_CODES.S)
    private suspend fun platformEngine(tags: List<String>): Engine.Platform? {
        if (!platformRecognizerAvailable()) {
            return null
        }
        val requested = tags.first()
        // Android 12 no permite preguntar qué idiomas hay instalados, y la consulta de Android 13
        // puede fallar. En esos casos se da el idioma por bueno; si el reconocedor lo rechaza al
        // arrancar, queda anotado y no se vuelve a ofrecer.
        val unverified = if (requested in languagesRejectedByPlatform) {
            null
        } else {
            Engine.Platform(requested, ready = true)
        }
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            return unverified
        }
        val support = platformSupport(requested) ?: return unverified
        matchLanguage(tags, support.installedOnDeviceLanguages)?.let {
            return Engine.Platform(it, ready = true)
        }
        val downloadable = support.pendingOnDeviceLanguages + support.supportedOnDeviceLanguages
        matchLanguage(tags, downloadable)?.let {
            return Engine.Platform(it, ready = false)
        }
        return null
    }

    /** Idiomas que el reconocedor del sistema tiene instalados o puede descargar. `null` si no responde. */
    @RequiresApi(Build.VERSION_CODES.TIRAMISU)
    private suspend fun platformSupport(languageTag: String): RecognitionSupport? =
        withTimeoutOrNull(CHECK_TIMEOUT_MS) {
            suspendCancellableCoroutine<RecognitionSupport?> { continuation ->
                val recognizer = try {
                    createPlatformRecognizer()
                } catch (error: Exception) {
                    continuation.resume(null)
                    return@suspendCancellableCoroutine
                }
                var destroyed = false
                val destroy = Runnable {
                    if (!destroyed) {
                        destroyed = true
                        recognizer.destroy()
                    }
                }
                continuation.invokeOnCancellation { mainHandler.post(destroy) }
                try {
                    recognizer.checkRecognitionSupport(
                        recognizerIntent(languageTag),
                        activity.mainExecutor,
                        object : RecognitionSupportCallback {
                            override fun onSupportResult(recognitionSupport: RecognitionSupport) {
                                destroy.run()
                                if (continuation.isActive) {
                                    continuation.resume(recognitionSupport)
                                }
                            }

                            override fun onError(error: Int) {
                                destroy.run()
                                if (continuation.isActive) {
                                    continuation.resume(null)
                                }
                            }
                        },
                    )
                } catch (error: Exception) {
                    destroy.run()
                    if (continuation.isActive) {
                        continuation.resume(null)
                    }
                }
            }
        }

    /** Busca en `available` la etiqueta pedida o, si no está, otra variante del mismo idioma. */
    private fun matchLanguage(tags: List<String>, available: List<String>): String? {
        for (tag in tags) {
            available.firstOrNull { it.replace('_', '-').equals(tag, ignoreCase = true) }?.let {
                return it
            }
        }
        val language = Locale.forLanguageTag(tags.first()).language
        return available.firstOrNull {
            Locale.forLanguageTag(it.replace('_', '-')).language == language
        }
    }

    @RequiresApi(Build.VERSION_CODES.TIRAMISU)
    private suspend fun downloadPlatformModel(engine: Engine.Platform, tags: List<String>) {
        val recognizer = try {
            createPlatformRecognizer()
        } catch (error: Exception) {
            return
        }
        try {
            val intent = recognizerIntent(engine.languageTag)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                withTimeoutOrNull(DOWNLOAD_WAIT_MS) {
                    suspendCancellableCoroutine<Unit> { continuation ->
                        val finish = {
                            if (continuation.isActive) {
                                continuation.resume(Unit)
                            }
                        }
                        recognizer.triggerModelDownload(
                            intent,
                            activity.mainExecutor,
                            object : ModelDownloadListener {
                                override fun onProgress(completedPercent: Int) {}

                                override fun onSuccess() = finish()

                                // El sistema descargará el modelo más tarde: no se espera.
                                override fun onScheduled() = finish()

                                override fun onError(error: Int) {
                                    Log.w(TAG, "el sistema no pudo descargar el idioma: error $error")
                                    finish()
                                }
                            },
                        )
                    }
                }
            } else {
                // Android 13 no avisa del final de la descarga: se consulta cada poco.
                recognizer.triggerModelDownload(intent)
                withTimeoutOrNull(DOWNLOAD_POLL_TOTAL_MS) {
                    while (platformEngine(tags)?.ready != true) {
                        delay(DOWNLOAD_POLL_MS)
                    }
                }
            }
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Log.w(TAG, "fallo al pedir la descarga del idioma: ${error.javaClass.simpleName}")
        } finally {
            recognizer.destroy()
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Captura
    // ---------------------------------------------------------------------------------------------

    private suspend fun openCapture(invoke: Invoke, args: StartCaptureArgs, mayAskPermission: Boolean) {
        // Mismo orden que en Rust: sin motor > permiso denegado > falta el modelo > pedir permiso.
        val engine = resolveEngine(args.locale)
        if (engine == null) {
            invoke.reject("no hay transcripción local para ${args.locale}", CODE_UNSUPPORTED)
            return
        }
        val permission = getPermissionState(MICROPHONE)
        if (permission == PermissionState.DENIED) {
            invoke.reject("permiso de micrófono denegado", CODE_PERMISSION_DENIED)
            return
        }
        if (!engine.ready) {
            invoke.reject("falta descargar el modelo de ${engine.languageTag}", CODE_MODEL_MISSING)
            return
        }
        if (permission != PermissionState.GRANTED) {
            if (mayAskPermission) {
                requestPermissionForAlias(MICROPHONE, invoke, "microphonePermissionResult")
            } else {
                invoke.reject("permiso de micrófono denegado", CODE_PERMISSION_DENIED)
            }
            return
        }
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            invoke.reject("no hay transcripción local en esta versión de Android", CODE_UNSUPPORTED)
            return
        }
        if (isCallMode(audioManager()?.mode)) {
            invoke.reject("el audio está ocupado por una llamada", CODE_ENGINE_FAILURE)
            return
        }

        capture?.release()
        val next = try {
            when (engine) {
                is Engine.MlKit -> MlKitCapture(args.captureId, args.channel, engine)
                is Engine.Platform -> PlatformCapture(args.captureId, args.channel, engine)
            }
        } catch (error: Exception) {
            Log.e(TAG, "no se pudo crear el motor de voz", error)
            invoke.reject(error.toString(), CODE_ENGINE_FAILURE)
            return
        }
        capture = next
        next.open(invoke)
    }

    private fun audioManager(): AudioManager? =
        activity.getSystemService(Context.AUDIO_SERVICE) as? AudioManager

    /**
     * `true` si el modo de audio del sistema indica que suena o está en curso una llamada.
     * `MODE_CALL_SCREENING` existe desde Android 11; en versiones anteriores la comparación nunca se cumple.
     */
    @SuppressLint("InlinedApi")
    private fun isCallMode(mode: Int?): Boolean =
        mode == AudioManager.MODE_RINGTONE ||
            mode == AudioManager.MODE_IN_CALL ||
            mode == AudioManager.MODE_IN_COMMUNICATION ||
            mode == AudioManager.MODE_CALL_SCREENING

    /**
     * Micrófono abierto con un motor concreto. Envía a Rust, por el canal, lo que el motor reconoce:
     * `partial`, `final`, `level`, `run_ended`, `interrupted` y `failure`, siempre con `captureId`.
     */
    @RequiresApi(Build.VERSION_CODES.S)
    private abstract inner class Capture(
        val id: Long,
        private val channel: Channel,
        protected val engine: Engine,
        private val startConfirmMs: Long,
    ) {
        private var pendingStart: Invoke? = null
        private var pendingStop: PendingStop? = null
        private var lastLevelAt = 0L
        protected var released = false
            private set

        private val confirmStart = Runnable { confirmStarted() }
        private val stopTimeout = Runnable { finishStop() }

        /** Una llamada cambia el modo de audio del sistema. No hace falta ningún permiso para saberlo. */
        private val modeListener = AudioManager.OnModeChangedListener { mode ->
            if (isCallMode(mode)) {
                interrupt()
            }
        }

        /** Arranca la primera sesión de reconocimiento. */
        protected abstract fun startRun()

        /** Arranca otra sesión de reconocimiento con la misma captura. */
        abstract fun continueRun()

        /** Pide al motor que termine de procesar el audio que ya tiene. */
        protected abstract fun requestFinalText()

        /** Suelta el micrófono y los recursos del motor. */
        protected abstract fun releaseEngine()

        fun open(invoke: Invoke) {
            pendingStart = invoke
            audioManager()?.addOnModeChangedListener(activity.mainExecutor, modeListener)
            mainHandler.postDelayed(confirmStart, startConfirmMs)
            try {
                startRun()
            } catch (error: Exception) {
                fail(CODE_ENGINE_FAILURE, error.toString())
            }
        }

        /** Responde a `startCapture`: el motor ya escucha. */
        protected fun confirmStarted() {
            val start = pendingStart ?: return
            pendingStart = null
            mainHandler.removeCallbacks(confirmStart)
            val result = JSObject()
            result.put("engine", engine.kind)
            start.resolve(result)
        }

        private fun signal(type: String, fill: (JSObject) -> Unit = {}) {
            if (released || pendingStop != null) {
                return
            }
            confirmStarted()
            val message = JSObject()
            message.put("captureId", id)
            message.put("type", type)
            fill(message)
            channel.send(message)
        }

        protected fun partial(text: String) {
            if (text.isNotBlank()) {
                signal("partial") { it.put("text", text) }
            }
        }

        protected fun finalText(text: String, confidence: Float?) {
            if (text.isBlank()) {
                return
            }
            val stop = pendingStop
            if (stop != null) {
                // Rust ya ha pedido cerrar: el texto viaja en la respuesta de `stopCapture`.
                stop.add(text, confidence)
                return
            }
            signal("final") {
                it.put("text", text)
                if (confidence != null) {
                    it.put("confidence", confidence.toDouble())
                }
            }
        }

        protected fun level(value: Float) {
            val now = SystemClock.elapsedRealtime()
            if (now - lastLevelAt < LEVEL_INTERVAL_MS) {
                return
            }
            lastLevelAt = now
            val clean = if (value.isFinite()) value.coerceIn(0f, 1f) else 0f
            signal("level") { it.put("level", clean.toDouble()) }
        }

        /** El sistema cerró la sesión de reconocimiento por silencio o por duración máxima. */
        protected fun runEnded() {
            if (pendingStop != null) {
                finishStop()
            } else {
                signal("run_ended")
            }
        }

        /** Una llamada u otra causa externa cortó el audio. Se avisa a Rust y se suelta el micrófono. */
        fun interrupt() {
            if (pendingStop != null) {
                finishStop()
                return
            }
            signal("interrupted")
            release()
        }

        /** El motor no puede seguir. `detail` va solo a Logcat. */
        protected fun fail(code: String, detail: String) {
            if (released) {
                return
            }
            Log.w(TAG, "captura $id: $code: $detail")
            val start = pendingStart
            when {
                start != null -> {
                    pendingStart = null
                    release()
                    start.reject(detail, code)
                }
                pendingStop != null -> finishStop()
                else -> {
                    signal("failure") { it.put("code", code) }
                    release()
                }
            }
        }

        fun stop(finalize: Boolean, invoke: Invoke) {
            confirmStarted()
            if (!finalize || released || pendingStop != null) {
                release()
                invoke.resolve(JSObject())
                return
            }
            pendingStop = PendingStop(invoke)
            mainHandler.postDelayed(stopTimeout, FINAL_TEXT_WAIT_MS)
            try {
                requestFinalText()
            } catch (error: Exception) {
                finishStop()
            }
        }

        protected fun finishStop() {
            val stop = pendingStop ?: return
            pendingStop = null
            release()
            stop.resolve()
        }

        fun release() {
            if (released) {
                return
            }
            released = true
            mainHandler.removeCallbacks(confirmStart)
            mainHandler.removeCallbacks(stopTimeout)
            audioManager()?.removeOnModeChangedListener(modeListener)
            if (capture === this) {
                capture = null
            }
            try {
                releaseEngine()
            } catch (error: Exception) {
                Log.w(TAG, "fallo al soltar el motor de voz: ${error.javaClass.simpleName}")
            }
            // `startCapture` y `stopCapture` siempre reciben respuesta.
            pendingStart?.reject("la captura se cerró antes de empezar", CODE_ENGINE_FAILURE)
            pendingStart = null
            pendingStop?.resolve()
            pendingStop = null
        }
    }

    /** Captura con `SpeechRecognizer.createOnDeviceSpeechRecognizer`. */
    @RequiresApi(Build.VERSION_CODES.S)
    private inner class PlatformCapture(id: Long, channel: Channel, engine: Engine.Platform) :
        Capture(id, channel, engine, PLATFORM_START_CONFIRM_MS), RecognitionListener {
        private var recognizer: PlatformSpeechRecognizer? = null

        /** Tras un error de cliente o de reconocedor ocupado, la siguiente sesión usa un reconocedor nuevo. */
        private var recreate = false

        private val restart = Runnable {
            if (!released) {
                try {
                    listen()
                } catch (error: Exception) {
                    fail(CODE_ENGINE_FAILURE, error.toString())
                }
            }
        }

        override fun startRun() = listen()

        override fun continueRun() {
            mainHandler.postDelayed(restart, RESTART_DELAY_MS)
        }

        private fun listen() {
            if (recreate) {
                recreate = false
                recognizer?.destroy()
                recognizer = null
            }
            val current = recognizer ?: createPlatformRecognizer().also {
                it.setRecognitionListener(this)
                recognizer = it
            }
            current.startListening(recognizerIntent(engine.languageTag))
        }

        override fun requestFinalText() {
            val current = recognizer
            if (current == null) {
                finishStop()
            } else {
                // El reconocedor responde con `onResults` o con `onError`.
                current.stopListening()
            }
        }

        override fun releaseEngine() {
            mainHandler.removeCallbacks(restart)
            recognizer?.destroy()
            recognizer = null
        }

        override fun onReadyForSpeech(params: Bundle?) = confirmStarted()

        override fun onBeginningOfSpeech() {}

        // `rmsdB` suele ir de -2 a 10 dB.
        override fun onRmsChanged(rmsdB: Float) = level((rmsdB + 2f) / 12f)

        // El audio no se usa ni se guarda.
        override fun onBufferReceived(buffer: ByteArray?) {}

        override fun onEndOfSpeech() {}

        override fun onEvent(eventType: Int, params: Bundle?) {}

        override fun onPartialResults(partialResults: Bundle?) = partial(bestText(partialResults))

        override fun onResults(results: Bundle?) {
            finalText(bestText(results), bestConfidence(results))
            runEnded()
        }

        override fun onError(error: Int) {
            when (error) {
                // Nadie ha hablado: es el final normal de una sesión de reconocimiento.
                PlatformSpeechRecognizer.ERROR_NO_MATCH,
                PlatformSpeechRecognizer.ERROR_SPEECH_TIMEOUT -> runEnded()

                PlatformSpeechRecognizer.ERROR_CLIENT,
                PlatformSpeechRecognizer.ERROR_RECOGNIZER_BUSY -> {
                    recreate = true
                    runEnded()
                }

                PlatformSpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS ->
                    fail(CODE_PERMISSION_DENIED, "SpeechRecognizer error $error")

                PlatformSpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED -> {
                    languagesRejectedByPlatform.add(engine.languageTag)
                    fail(CODE_UNSUPPORTED, "SpeechRecognizer error $error")
                }

                PlatformSpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE -> {
                    languagesRejectedByPlatform.add(engine.languageTag)
                    fail(CODE_MODEL_MISSING, "SpeechRecognizer error $error")
                }

                else -> fail(CODE_ENGINE_FAILURE, "SpeechRecognizer error $error")
            }
        }

        private fun bestText(results: Bundle?): String =
            results?.getStringArrayList(PlatformSpeechRecognizer.RESULTS_RECOGNITION)
                ?.firstOrNull()
                .orEmpty()

        private fun bestConfidence(results: Bundle?): Float? =
            results?.getFloatArray(PlatformSpeechRecognizer.CONFIDENCE_SCORES)
                ?.firstOrNull()
                ?.takeIf { it in 0f..1f }
    }

    /** Captura con ML Kit GenAI Speech Recognition y el micrófono como fuente de audio. */
    @RequiresApi(Build.VERSION_CODES.S)
    private inner class MlKitCapture(id: Long, channel: Channel, engine: Engine.MlKit) :
        Capture(id, channel, engine, MLKIT_START_CONFIRM_MS) {
        private val recognizer: MlKitSpeechRecognizer =
            SpeechRecognition.getClient(mlKitOptions(engine.languageTag, engine.mode))
        private var run: Job? = null

        override fun startRun() {
            val microphone = AudioSource.fromMic()
            val request = speechRecognizerRequest { audioSource = microphone }
            run = scope.launch {
                var ended = false
                try {
                    recognizer.startRecognition(request).collect { response ->
                        when (response) {
                            is SpeechRecognizerResponse.PartialTextResponse -> partial(response.text)
                            is SpeechRecognizerResponse.FinalTextResponse ->
                                finalText(response.text, null)
                            is SpeechRecognizerResponse.AudioLevelResponse ->
                                level(response.audioLevel / 100f)
                            is SpeechRecognizerResponse.ErrorResponse -> {
                                ended = true
                                fail(CODE_ENGINE_FAILURE, "ML Kit error ${response.e.errorCode}")
                            }
                            is SpeechRecognizerResponse.CompletedResponse -> {
                                ended = true
                                runEnded()
                            }
                        }
                    }
                    if (!ended) {
                        runEnded()
                    }
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    fail(CODE_ENGINE_FAILURE, error.toString())
                } finally {
                    closeQuietly(microphone)
                }
            }
        }

        override fun continueRun() {
            val previous = run
            scope.launch {
                if (previous != null) {
                    // `CompletedResponse` llega antes de que la sesión anterior termine de cerrarse.
                    withTimeoutOrNull(RUN_CLOSE_WAIT_MS) { previous.join() }
                    previous.cancel()
                }
                if (!released) {
                    try {
                        startRun()
                    } catch (error: Exception) {
                        fail(CODE_ENGINE_FAILURE, error.toString())
                    }
                }
            }
        }

        override fun requestFinalText() {
            scope.launch {
                try {
                    // El motor entrega el texto que falte y después `CompletedResponse`.
                    recognizer.stopRecognition()
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    finishStop()
                }
            }
        }

        override fun releaseEngine() {
            run?.cancel()
            run = null
            closeQuietly(recognizer)
        }
    }
}
