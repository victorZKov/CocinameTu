# Prompt Fase 8 — Dictado de Recetas por Voz (100 % en el Dispositivo)

```text
Lee SPEC.md (en especial §6.6), UI_SPEC.md (§7), AGENTS.md y progress.md, e inspecciona el estado del workspace. Las Fases 1 a 7 deben estar completadas y en verde; si la Fase 7 no lo está, detente y avisa.

Tu objetivo en esta sesión es completar ÚNICAMENTE la Fase 8: que una persona mayor que no se maneja escribiendo pueda dictar una receta. El sistema operativo transcribe en local y nuestro motor en Rust ordena el texto.

1. Dominio y persistencia (`crates/domain`, `crates/db`):
   - Añade `SourceType::VoiceDictation` (`'voice_dictation'`) y los tipos `DictationTranscript`, `DictationSegment` y `DictationSection` de SPEC.md §6.6.
   - Guarda el borrador de dictado en SQLite tras cada segmento final, para recuperarlo si la app se cierra. Bórralo al guardar la receta o al descartarlo.

2. Normalizador de texto dictado (`crates/heuristic-nlp`, módulo `dictation`):
   - `parse_ocr_recipe` trabaja por líneas y un dictado llega como texto corrido, a menudo sin puntuación. Convierte la transcripción en líneas con cabeceras (`Ingredientes:`, `Preparación:`) antes de llamar al parser existente. No dupliques el parser.
   - Cubre: números hablados ("doscientos cincuenta gramos", "cuarto y mitad", "kilo y medio", "ciento ochenta grados"), ingredientes encadenados sin comas, marcadores de paso ("primero", "luego", "después", "cuando esté", "y ya por último"), muletillas ("eh", "pues", "bueno", "a ver") y rectificaciones ("dos huevos, no, tres huevos" -> 3 huevos).
   - No inventes datos. Si no se dijo la cantidad, el ingrediente queda sin cantidad y marcado para revisar.

3. Orquestación (`tauri-plugin-local-ai`):
   - Pasa el texto normalizado por `LocalAiOrchestrator`, con la misma degradación a `heuristic-nlp`. Si supera 2.500 caracteres, procesa por secciones en vez de descartar el LLM.
   - Comprueba en Rust que cada ingrediente y cada cantidad que devuelva el LLM aparece en la transcripción; lo que no aparezca se marca para revisar.

4. Plugin `apps/tauri-app/plugins/tauri-plugin-local-speech`:
   - Contrato en Rust: `status`, `prepare_model`, `start`, `stop`, `cancel` y eventos `partial`, `final_segment`, `level`, `error`.
   - iOS (Swift): en iOS 26+, `SpeechAnalyzer` con `SpeechTranscriber` o `DictationTranscriber`; en versiones anteriores, `SFSpeechRecognizer` con `requiresOnDeviceRecognition = true`, solo si `supportsOnDeviceRecognition` es true.
   - Android (Kotlin): ML Kit GenAI Speech Recognition donde esté disponible (API 31+) y, si no, `createOnDeviceSpeechRecognizer` cuando `isOnDeviceRecognitionAvailable` sea true.
   - PROHIBIDO usar el reconocedor por defecto de Android (`createSpeechRecognizer`) o `SFSpeechRecognizer` sin la opción local: pueden enviar el audio a servidores. `EXTRA_PREFER_OFFLINE` no basta, porque su documentación advierte que puede no tener efecto.
   - Consulta la documentación oficial vigente antes de escribir el código nativo: varias de estas APIs son beta o están marcadas como obsoletas.
   - Encadena sesiones cuando el sistema corte por silencio o por duración, sin perder texto.
   - Declara los permisos de micrófono y de reconocimiento de voz con textos en español. Pídelos al pulsar "Dictar", no al arrancar.
   - En escritorio/Linux, implementación simulada para tests, aislada con `#[cfg(target_os = ...)]`.

5. Interfaz (`apps/ui-shared`, `apps/tauri-app`), según UI_SPEC.md §7:
   - `DictationView.svelte` (dictado guiado de 3 preguntas y modo libre) y `DictationReview.svelte` (revisión antes de guardar).
   - Acción "Dictar receta" en Inicio y en Capturar.
   - Si no hay transcripción local, oculta el botón de dictar y ofrece escribir o escanear, con una explicación breve.

Cierre de Fase 8:
- Suite con al menos 15 transcripciones realistas de recetas caseras dictadas en español: sin puntuación, con muletillas, rectificaciones y números hablados. Incluye guiadas y libres.
- Tests de: contrato del plugin simulado (disponible, sin modelo, permiso denegado, corte por silencio, interrupción por llamada), recuperación del borrador, dictado de más de 2.500 caracteres y marcado de datos no dichos.
- Prueba manual en modo avión en un iPhone y un Android reales. Si no hay dispositivo, dilo en el resumen y deja esa casilla sin marcar.
- Ejecuta `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `pnpm --filter @recetario/ui-shared check` y `pnpm build`.
- Marca `[x]` en `progress.md` solo lo verificado y haz commit (`feat(phase-8): on-device voice recipe dictation`).
```
