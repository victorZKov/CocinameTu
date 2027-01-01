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

/// Puente iOS hacia Apple FoundationModels (iOS 26+ con generación guiada mediante `@Generable`).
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
                        Extrae la receta casera española del texto OCR sin inventar ingredientes \
                        ni pasos y respetando las unidades originales.
                        """
                    )
                    let response = try await session.respond(
                        to: args.cleanOcrText,
                        generating: GeneratedRecipe.self
                    )
                    invoke.resolve(response.content.toBridgeDictionary())
                } catch {
                    rejectGenerationError(error, on: invoke)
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
                        instructions: """
                        Redacta en español cercano y breve cada hecho culinario verificado \
                        sin alterar porcentajes ni gramos.
                        """
                    )
                    let joined = args.ruleHints.joined(separator: "\n")
                    let response = try await session.respond(
                        to: "Plato: \(args.recipeTitle)\n\(joined)",
                        generating: GeneratedTips.self
                    )
                    invoke.resolve(response.content.toBridgeDictionary())
                } catch {
                    rejectGenerationError(error, on: invoke)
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
                        instructions: """
                        Agrupa todas las líneas 'id|título|categoría' en capítulos cálidos \
                        sin omitir ni duplicar ningún id.
                        """
                    )
                    let response = try await session.respond(
                        to: "Tema: \(args.userTheme)\n\(args.compactCatalog)",
                        generating: GeneratedBookOutline.self
                    )
                    invoke.resolve(response.content.toBridgeDictionary())
                } catch {
                    rejectGenerationError(error, on: invoke)
                }
            }
            return
        }
        #endif
        invoke.reject("not_supported")
    }

    #if canImport(FoundationModels)
    @available(iOS 26.0, *)
    private func rejectGenerationError(_ error: Error, on invoke: Invoke) {
        guard let genError = error as? LanguageModelSession.GenerationError else {
            invoke.reject("schema_validation_failed")
            return
        }
        switch genError {
        case .exceededContextWindowSize:
            invoke.reject("context_window_exceeded")
        case .assetsUnavailable, .unsupportedLanguageOrLocale:
            invoke.reject("not_supported")
        case .rateLimited, .concurrentRequests:
            invoke.reject("battery_quota_exceeded")
        case .decodingFailure, .guardrailViolation, .refusal:
            invoke.reject("schema_validation_failed")
        @unknown default:
            invoke.reject("schema_validation_failed")
        }
    }
    #endif
}

#if canImport(FoundationModels)
@available(iOS 26.0, *)
@Generable
enum GeneratedDifficulty: String, CaseIterable {
    case easy
    case medium
    case hard
}

@available(iOS 26.0, *)
@Generable
enum GeneratedDishCategory: String, CaseIterable {
    case starter
    case main
    case soup
    case dessert
    case sauce
    case drink
}

@available(iOS 26.0, *)
@Generable
enum GeneratedScalingMode: String, CaseIterable {
    case linear
    case sublinear_spice
    case leavening
    case fixed_frying
}

@available(iOS 26.0, *)
@Generable
struct GeneratedFlavorProfile {
    @Guide(description: "Nivel dulce de 0 a 5")
    let sweet: Int
    @Guide(description: "Nivel salado de 0 a 5")
    let salty: Int
    @Guide(description: "Nivel ácido de 0 a 5")
    let sour: Int
    @Guide(description: "Nivel amargo de 0 a 5")
    let bitter: Int
    @Guide(description: "Nivel umami de 0 a 5")
    let umami: Int
    @Guide(description: "Nivel picante de 0 a 5")
    let spicy: Int

    func toBridgeDictionary() -> [String: Any] {
        [
            "sweet": max(0, min(5, sweet)),
            "salty": max(0, min(5, salty)),
            "sour": max(0, min(5, sour)),
            "bitter": max(0, min(5, bitter)),
            "umami": max(0, min(5, umami)),
            "spicy": max(0, min(5, spicy)),
        ]
    }
}

@available(iOS 26.0, *)
@Generable
struct GeneratedIngredient {
    @Guide(description: "Texto legible del ingrediente tal como aparece en la receta")
    let display_text: String
    @Guide(description: "Cantidad numérica positiva si existe")
    let quantity_value: Double?
    @Guide(description: "Unidad culinaria si existe (g, ml, cdas, vaso, pizca)")
    let quantity_unit: String?
    @Guide(description: "Modo de escalado al cambiar raciones")
    let scaling_mode: GeneratedScalingMode
    @Guide(description: "Si el ingrediente es opcional")
    let optional: Bool

    func toBridgeDictionary() -> [String: Any] {
        var dict: [String: Any] = [
            "display_text": display_text,
            "scaling_mode": scaling_mode.rawValue,
            "optional": optional,
        ]
        if let quantity_value {
            dict["quantity_value"] = quantity_value
        }
        if let quantity_unit {
            dict["quantity_unit"] = quantity_unit
        }
        return dict
    }
}

@available(iOS 26.0, *)
@Generable
struct GeneratedStep {
    @Guide(description: "Número correlativo de paso empezando en 1")
    let step_number: Int
    @Guide(description: "Instrucción clara del paso")
    let instruction: String
    @Guide(description: "Duración del paso en segundos si menciona tiempo")
    let timer_seconds: Int?
    @Guide(description: "Temperatura del paso en grados Celsius si menciona horno o cocción")
    let temperature_celsius: Int?

    func toBridgeDictionary() -> [String: Any] {
        var dict: [String: Any] = [
            "step_number": step_number,
            "instruction": instruction,
        ]
        if let timer_seconds {
            dict["timer_seconds"] = timer_seconds
        }
        if let temperature_celsius {
            dict["temperature_celsius"] = temperature_celsius
        }
        return dict
    }
}

@available(iOS 26.0, *)
@Generable
struct GeneratedRecipe {
    @Guide(description: "Título corto de la receta")
    let title: String
    @Guide(description: "Nota o historia familiar breve si aparece")
    let author_note: String?
    @Guide(description: "Número de raciones entre 1 y 100")
    let servings_base: Int
    @Guide(description: "Minutos de preparación")
    let prep_minutes: Int
    @Guide(description: "Minutos de cocción")
    let cook_minutes: Int
    @Guide(description: "Dificultad del plato")
    let difficulty: GeneratedDifficulty
    @Guide(description: "Categoría gastronómica")
    let category: GeneratedDishCategory
    @Guide(description: "Perfil sensorial del plato")
    let flavors: GeneratedFlavorProfile
    @Guide(description: "Lista no vacía de ingredientes")
    let ingredients: [GeneratedIngredient]
    @Guide(description: "Pasos ordenados de preparación")
    let steps: [GeneratedStep]

    func toBridgeDictionary() -> [String: Any] {
        var dict: [String: Any] = [
            "title": title,
            "servings_base": servings_base,
            "prep_minutes": max(0, prep_minutes),
            "cook_minutes": max(0, cook_minutes),
            "difficulty": difficulty.rawValue,
            "category": category.rawValue,
            "flavors": flavors.toBridgeDictionary(),
            "ingredients": ingredients.map { $0.toBridgeDictionary() },
            "steps": steps.map { $0.toBridgeDictionary() },
        ]
        if let author_note {
            dict["author_note"] = author_note
        }
        return dict
    }
}

@available(iOS 26.0, *)
@Generable
struct GeneratedTips {
    @Guide(description: "Lista de consejos redactados en español")
    let tips: [String]

    func toBridgeDictionary() -> [String: Any] {
        ["tips": tips]
    }
}

@available(iOS 26.0, *)
@Generable
struct GeneratedBookChapter {
    @Guide(description: "Título del capítulo")
    let title: String
    @Guide(description: "Subtítulo breve opcional")
    let subtitle: String?
    @Guide(description: "Identificadores de recetas incluidos en este capítulo")
    let recipe_ids: [String]

    func toBridgeDictionary() -> [String: Any] {
        var dict: [String: Any] = [
            "title": title,
            "recipe_ids": recipe_ids,
        ]
        if let subtitle {
            dict["subtitle"] = subtitle
        }
        return dict
    }
}

@available(iOS 26.0, *)
@Generable
struct GeneratedBookOutline {
    @Guide(description: "Título sugerido para el libro")
    let book_title_suggestion: String?
    @Guide(description: "Capítulos del libro")
    let chapters: [GeneratedBookChapter]

    func toBridgeDictionary() -> [String: Any] {
        var dict: [String: Any] = [
            "chapters": chapters.map { $0.toBridgeDictionary() },
        ]
        if let book_title_suggestion {
            dict["book_title_suggestion"] = book_title_suggestion
        }
        return dict
    }
}
#endif

@_cdecl("init_plugin_local_ai")
func initPlugin() -> Plugin {
    return LocalAiPlugin()
}
