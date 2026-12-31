package app.cocinametu.localocr

import android.app.Activity
import android.graphics.BitmapFactory
import android.net.Uri
import android.util.Base64
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import java.io.File

@InvokeArg
class RecognizeArgs {
    var imageBase64: String? = null
    var imagePath: String? = null
    var languageHints: List<String>? = null
}

@TauriPlugin
class LocalOcrPlugin(private val activity: Activity) : Plugin(activity) {
    private val recognizer = TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)

    @Command
    fun status(invoke: Invoke) {
        val ret = JSObject()
        ret.put("available", true)
        invoke.resolve(ret)
    }

    @Command
    fun recognizeText(invoke: Invoke) {
        val args = invoke.parseArgs(RecognizeArgs::class.java)
        val image = loadInputImage(args)
        if (image == null) {
            invoke.reject("No se pudo cargar la imagen para ML Kit Text Recognition v2")
            return
        }

        recognizer.process(image)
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
        args.imageBase64?.let { b64 ->
            val bytes = Base64.decode(b64, Base64.DEFAULT)
            val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: return null
            return InputImage.fromBitmap(bitmap, 0)
        }
        args.imagePath?.let { path ->
            val file = File(path)
            if (file.exists()) {
                return InputImage.fromFilePath(activity, Uri.fromFile(file))
            }
        }
        return null
    }
}
