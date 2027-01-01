package app.cocinametu.localocr

import android.app.Activity
import android.graphics.BitmapFactory
import android.net.Uri
import android.util.Base64
import androidx.exifinterface.media.ExifInterface
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.TextRecognizer
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import java.io.ByteArrayInputStream
import java.io.File

private const val MAX_OCR_IMAGE_DIMENSION = 2048

@InvokeArg
class RecognizeArgs {
    var imageBase64: String? = null
    var imagePath: String? = null
    var languageHints: List<String>? = null
}

@TauriPlugin
class LocalOcrPlugin(private val activity: Activity) : Plugin(activity) {
    @Volatile
    private var recognizer: TextRecognizer? = null

    @Synchronized
    private fun getOrCreateRecognizer(): Result<TextRecognizer> {
        recognizer?.let { return Result.success(it) }
        return try {
            val client = TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)
            recognizer = client
            Result.success(client)
        } catch (e: Exception) {
            Result.failure(e)
        }
    }

    @Synchronized
    override fun onDestroy() {
        recognizer?.close()
        recognizer = null
        super.onDestroy()
    }

    @Command
    fun status(invoke: Invoke) {
        val ret = JSObject()
        getOrCreateRecognizer().fold(
            onSuccess = {
                ret.put("available", true)
            },
            onFailure = { error ->
                ret.put("available", false)
                ret.put(
                    "reason",
                    error.localizedMessage ?: "No se pudo inicializar ML Kit Text Recognition"
                )
            }
        )
        invoke.resolve(ret)
    }

    @Command
    fun recognizeText(invoke: Invoke) {
        val args = invoke.parseArgs(RecognizeArgs::class.java)
        val activeRecognizer = getOrCreateRecognizer().getOrElse { error ->
            invoke.reject(
                "ML Kit Text Recognition no disponible: ${error.localizedMessage ?: error.javaClass.simpleName}"
            )
            return
        }
        val image = loadInputImage(args)
        if (image == null) {
            invoke.reject("No se pudo cargar la imagen para ML Kit Text Recognition v2")
            return
        }

        activeRecognizer.process(image)
            .addOnSuccessListener { visionText ->
                val blocksArray = JSArray()
                for (block in visionText.textBlocks) {
                    for (line in block.lines) {
                        val box = line.boundingBox
                        val item = JSObject()
                        item.put("text", line.text)
                        item.put("x", (box?.left ?: 0).toFloat())
                        item.put("y", (box?.top ?: 0).toFloat())
                        item.put("width", (box?.width() ?: 0).toFloat())
                        item.put("height", (box?.height() ?: 0).toFloat())
                        item.put("confidence", line.confidence ?: 0.9f)
                        blocksArray.put(item)
                    }
                }
                val ret = JSObject()
                ret.put("blocks", blocksArray)
                invoke.resolve(ret)
            }
            .addOnFailureListener { e ->
                invoke.reject("Fallo en ML Kit Text Recognition: ${e.localizedMessage}")
            }
    }

    private fun loadInputImage(args: RecognizeArgs): InputImage? {
        args.imageBase64?.let { rawB64 ->
            val cleanB64 = rawB64.substringAfter("base64,", rawB64)
            val bytes = try {
                Base64.decode(cleanB64, Base64.DEFAULT)
            } catch (_: IllegalArgumentException) {
                return null
            }
            val boundsOptions = BitmapFactory.Options().apply {
                inJustDecodeBounds = true
            }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, boundsOptions)
            val decodeOptions = BitmapFactory.Options().apply {
                inSampleSize = computeInSampleSize(
                    boundsOptions.outWidth,
                    boundsOptions.outHeight,
                    MAX_OCR_IMAGE_DIMENSION
                )
            }
            val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, decodeOptions)
                ?: return null
            val rotationDegrees = readExifRotationDegrees(bytes)
            return InputImage.fromBitmap(bitmap, rotationDegrees)
        }
        args.imagePath?.let { path ->
            val file = File(path)
            if (file.exists()) {
                return InputImage.fromFilePath(activity, Uri.fromFile(file))
            }
        }
        return null
    }

    private fun readExifRotationDegrees(bytes: ByteArray): Int {
        return try {
            val exif = ExifInterface(ByteArrayInputStream(bytes))
            val orientation = exif.getAttributeInt(
                ExifInterface.TAG_ORIENTATION,
                ExifInterface.ORIENTATION_NORMAL
            )
            exifOrientationToDegrees(orientation)
        } catch (_: Exception) {
            0
        }
    }
}

internal fun exifOrientationToDegrees(orientation: Int): Int =
    when (orientation) {
        ExifInterface.ORIENTATION_ROTATE_90 -> 90
        ExifInterface.ORIENTATION_ROTATE_180 -> 180
        ExifInterface.ORIENTATION_ROTATE_270 -> 270
        else -> 0
    }

internal fun computeInSampleSize(width: Int, height: Int, maxDimension: Int): Int {
    if (width <= 0 || height <= 0 || maxDimension <= 0) {
        return 1
    }
    var sampleSize = 1
    while ((width / sampleSize) > maxDimension || (height / sampleSize) > maxDimension) {
        sampleSize *= 2
    }
    return sampleSize
}
