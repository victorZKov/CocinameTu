import Foundation
import Tauri
import UIKit
import Vision

struct RecognizeArgs: Decodable {
    let imageBase64: String?
    let imagePath: String?
    let languageHints: [String]?
}

final class LocalOcrPlugin: Plugin {
    @objc public func status(_ invoke: Invoke) {
        invoke.resolve(["available": true])
    }

    @objc public func recognizeText(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(RecognizeArgs.self)
        guard let cgImage = try loadCGImage(args: args) else {
            invoke.reject("No se pudo decodificar la imagen para VisionKit")
            return
        }

        let request = VNRecognizeTextRequest { req, err in
            if let err = err {
                invoke.reject("Error en VNRecognizeTextRequest: \(err.localizedDescription)")
                return
            }

            let observations = (req.results as? [VNRecognizedTextObservation]) ?? []
            var blocks: [[String: Any]] = []
            blocks.reserveCapacity(observations.count)

            for obs in observations {
                guard let top = obs.topCandidates(1).first else { continue }
                let box = obs.boundingBox
                // Convertir origen inferior-izquierdo de Vision a origen superior-izquierdo
                let topLeftY = 1.0 - box.origin.y - box.size.height
                blocks.append([
                    "text": top.string,
                    "x": Float(box.origin.x * 1000.0),
                    "y": Float(topLeftY * 1000.0),
                    "width": Float(box.size.width * 1000.0),
                    "height": Float(box.size.height * 1000.0),
                    "confidence": top.confidence
                ])
            }

            invoke.resolve(["blocks": blocks])
        }

        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = true
        request.recognitionLanguages = args.languageHints ?? ["es-ES", "en-US"]

        let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                try handler.perform([request])
            } catch {
                invoke.reject("Fallo ejecutando VisionKit OCR: \(error.localizedDescription)")
            }
        }
    }

    private func loadCGImage(args: RecognizeArgs) throws -> CGImage? {
        if let b64 = args.imageBase64,
           let data = Data(base64Encoded: b64),
           let img = UIImage(data: data) {
            return img.cgImage
        }
        if let path = args.imagePath,
           let img = UIImage(contentsOfFile: path) {
            return img.cgImage
        }
        return nil
    }
}

@_cdecl("init_plugin_local_ocr")
func initPlugin() -> Plugin {
    return LocalOcrPlugin()
}
