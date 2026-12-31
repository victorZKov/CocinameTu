# Prompt Fase 1 — Núcleo de Dominio, Catálogo Nutricional y Parser Local

```text
Lee SPEC.md, AGENTS.md y progress.md completos. Vamos a ejecutar este proyecto siguiendo desarrollo guiado por especificación, fase por fase.

Tu objetivo en esta sesión es completar ÚNICAMENTE la Fase 1 del proyecto:

1. Inicializa el Cargo workspace en la raíz con `[workspace.dependencies]` bien fijadas, creando por ahora solo los crates necesarios para la Fase 1 (`crates/domain`, `crates/seed-builder`, `crates/db`, `crates/nutrition`, `crates/heuristic-nlp`).
2. En `crates/seed-builder`, genera de forma reproducible `assets/nutrition_seed.sqlite` con al menos 120 ingredientes esenciales de la cocina española/mediterránea (con macros reales aproximados por 100g, alérgenos, `density_g_per_ml`, `avg_unit_weight_g`, `culinary_role` y `flavor_contribution_json`) y al menos 25 reglas útiles en `culinary_substitutions` (`lower_fat`, `gluten_free`, `vegan`, `boost_umami`, `reduce_sugar`), dejando además un importador CSV para ampliarlo con BEDCA/USDA.
3. Implementa `crates/domain` con `RecipeDocV1`, validación estricta y el motor de escalado no lineal (`Linear`, `SublinearSpice`, `Leavening`, `FixedFrying`).
4. Implementa `crates/db` con `rusqlite` (`bundled`), las migraciones SQL completas de `SPEC.md`, inserción/lectura transaccional y búsqueda léxica FTS5 sin acentos.
5. Implementa `crates/nutrition` con conversión determinista de medidas caseras en español (cucharada, cucharadita, vaso, taza, pizca, diente, unidades, g, kg, ml, l) a gramos usando densidades/pesos del catálogo, suma exacta de macros/alérgenos por ración, porcentaje de cobertura (`confidence_coverage`) y sugerencias basadas en `culinary_substitutions`.
6. Implementa `crates/heuristic-nlp` capaz de tomar texto OCR sucio de una receta en español (sin ningún LLM) y devolver un `RecipeDocV1` estructurado: título, comensales, ingredientes con cantidades/unidades, pasos con `timer_seconds` y `temperature_celsius` extraídos, categoría e inferencia de `FlavorProfile`.

Cierre de Fase 1:
- Crea una batería de tests de integración con 20 textos realistas de recetas caseras en español (incluyendo abreviaturas como "2 cdas de AOVE", "1/2 vaso de leche", "hornear 25 min a 180ºC", guisos, postres y frituras).
- Ejecuta `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` y `cargo test --workspace`.
- Marca con `[x]` las casillas de la Fase 1 en `progress.md`, haz commit descriptivo (`feat(phase-1): ...`) y muéstrame un resumen breve. No empieces la Fase 2.
```
