import Foundation
import Tauri

#if canImport(FoundationModels)
import FoundationModels
#endif

struct StructureOcrArgs: Decodable {
    let cleanOcrText: String
}

struct PolishTipsArgs: Decodable {
    let recipeTitle: String
    let ruleHints: [String]
}

struct OrganizeBookArgs: Decodable {
    let compactCatalog: String
    let userTheme: String
}

/// Puente iOS hacia Apple FoundationModels (iOS 26+ con salida estructurada `@Generable` / JSON local).
/// En dispositivos iOS anteriores a iOS 26 o con Apple Intelligence desactivado, informa `available: false`
/// para que Rust degrade transparentemente a `crates/heuristic-nlp`.
final class LocalAiPlugin: Plugin {
    private let maxOcrChars = 2500

    @objc public func capability(_ invoke: Invoke) {
        #if canImport(FoundationModels)
        if #available(iOS 26.0, *) {
            let model = SystemLanguageModel.default
            switch model.availability {
            case .available:
                invoke.resolve(["available": true])
            default:
                invoke.resolve([
                    "available": false,
                    "reason": "Apple FoundationModels no disponible o desactivado en ajustes"
                ])
            }
            return
        }
        #endif
        invoke.resolve([
            "available": false,
            "reason": "Requiere iOS 26+ con Apple Intelligence activo"
        ])
    }

    @objc public func structureOcrRecipe(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(StructureOcrArgs.self)
        if args.cleanOcrText.count > maxOcrChars {
            invoke.reject("context_window_exceeded")
            return
        }

        #if canImport(FoundationModels)
        if #available(iOS 26.0, *) {
            Task {
                do {
                    let session = LanguageModelSession(
                        instructions: """
                        Convierte el texto OCR de una receta casera española en JSON válido acorde a RecipeDocV1 \
                        (schema_version=1, title, servings_base, prep_minutes, cook_minutes, difficulty, category, \
                        flavors, ingredients, steps). No inventes ingredientes ni añadas comentarios fuera del JSON.
                        """
                    )
                    let response = try await session.respond(to: args.cleanOcrText)
                    guard let data = response.content.data(using: .utf8),
                          let jsonObj = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                        invoke.reject("schema_validation_failed: JSON inválido")
                        return
                    }
                    invoke.resolve(jsonObj)
                } catch {
                    let msg = error.localizedDescription.lowercased()
                    if msg.contains("context") || msg.contains("token") {
                        invoke.reject("context_window_exceeded")
                    } else {
                        invoke.reject("schema_validation_failed: \(error.localizedDescription)")
                    }
                }
            }
            return
        }
        #endif
        invoke.reject("not_supported")
    }

    @objc public func polishImprovementTips(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(PolishTipsArgs.self)
        #if canImport(FoundationModels)
        if #available(iOS 26.0, *) {
            Task {
                do {
                    let session = LanguageModelSession(
                        instructions: "Redacta en español cercano y breve cada hecho culinario verificado sin alterar porcentajes ni gramos. Devuelve JSON {\"tips\": [\"...\"]}."
                    )
                    let joined = args.ruleHints.joined(separator: "\n")
                    let response = try await session.respond(to: "Plato: \(args.recipeTitle)\n\(joined)")
                    guard let data = response.content.data(using: .utf8),
                          let jsonObj = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                        invoke.reject("schema_validation_failed")
                        return
                    }
                    invoke.resolve(jsonObj)
                } catch {
                    invoke.reject("schema_validation_failed: \(error.localizedDescription)")
                }
            }
            return
        }
        #endif
        invoke.reject("not_supported")
    }

    @objc public func organizeBookChapters(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(OrganizeBookArgs.self)
        if args.compactCatalog.split(separator: "\n").count > 60 {
            invoke.reject("context_window_exceeded")
            return
        }
        #if canImport(FoundationModels)
        if #available(iOS 26.0, *) {
            Task {
                do {
                    let session = LanguageModelSession(
                        instructions: "Agrupa todas las líneas 'id|título|categoría' en capítulos cálidos devolviendo JSON BookOutline {\"book_title_suggestion\": \"...\", \"chapters\": [{\"title\": \"...\", \"subtitle\": \"...\", \"recipe_ids\": [\"...\"]}]} sin omitir ningún id."
                    )
                    let response = try await session.respond(to: "Tema: \(args.userTheme)\n\(args.compactCatalog)")
                    guard let data = response.content.data(using: .utf8),
                          let jsonObj = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                        invoke.reject("schema_validation_failed")
                        return
                    }
                    invoke.resolve(jsonObj)
                } catch {
                    invoke.reject("schema_validation_failed: \(error.localizedDescription)")
                }
            }
            return
        }
        #endif
        invoke.reject("not_supported")
    }
}

@_cdecl("init_plugin_local_ai")
func initPlugin() -> Plugin {
    return LocalAiPlugin()
}
