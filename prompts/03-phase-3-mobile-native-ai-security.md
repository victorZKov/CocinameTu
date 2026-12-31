# Prompt Fase 3 — Plugins Móviles de IA Nativa (iOS/Android) y Seguridad Biométrica

```text
Lee SPEC.md, AGENTS.md y progress.md, e inspecciona el estado actual del workspace tras la Fase 2.

Implementa ÚNICAMENTE la Fase 3 de SPEC.md:

1. Orquestador y contrato `OnDeviceAssistant`:
   - Define el trait y tipos (`LocalAiCapability`, `LocalAiError`) y su orquestador en Rust que intente usar el LLM local del sistema (`AppleFoundationModels` en iOS, `AndroidGeminiNano` en Android) respetando límites de ventana de 4.096 tokens, y caiga automáticamente de forma transparente a `crates/heuristic-nlp` cuando devuelva `Unavailable`, `NotSupported`, `ContextWindowExceeded` o `BatteryQuotaExceeded`.

2. Plugins de Tauri v2 (`apps/tauri-app/plugins/`):
   - `tauri-plugin-local-ocr`: estructura del plugin Tauri v2 con puente Swift (`VisionKit`) y Kotlin (`ML Kit Text Recognition`), devolviendo bloques de texto con coordenadas `(x, y, width, height)` y confianza.
   - `tauri-plugin-local-ai`: puente Swift (`FoundationModels` con `@Generable`) y Kotlin (`ML Kit GenAI` / `AICore` capturando cuotas de batería).
   - `tauri-plugin-mobile-security`: puente para Keychain/FaceID (iOS), Keystore/BiometricPrompt (Android) y control de pantalla activa (`WakeLock`).
   - IMPORTANTE para compilación multiplataforma y CI en Linux/Ubuntu: aísla el enlace nativo móvil con `#[cfg(target_os = "ios")]` y `#[cfg(target_os = "android")]` y proporciona implementaciones fallback limpias en escritorio/Linux para que todo el workspace compile y pase tests en cualquier máquina.

3. Cierre de Fase 3:
   - Añade tests unitarios y de integración en Rust simulando los estados `Available`, `BatteryQuotaExceeded`, `ContextWindowExceeded` y `Unavailable` verificando que siempre responde el fallback determinista sin pérdida de datos.
   - Ejecuta `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` y `cargo test --workspace`.
   - Marca `[x]` la Fase 3 en `progress.md`, haz commit (`feat(phase-3): ...`) y `git push` si aplica. No empieces la Fase 4.
```
