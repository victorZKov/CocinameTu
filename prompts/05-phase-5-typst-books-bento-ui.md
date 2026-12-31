# Prompt Fase 5 — Motor Editorial Typst e Interfaz Bento "Mercado Fresco Pop"

```text
Lee SPEC.md, UI_SPEC.md (especificación visual obligatoria que sustituye y amplía la sección 8 de SPEC.md), AGENTS.md y progress.md. Los crates base de las Fases 1 a 4 están en verde.

Implementa la Fase 5 final del proyecto en dos bloques ordenados:

Bloque A — Motor Editorial e Imprenta (`crates/book-engine`):
1. Curaduría Local de Libros: agrupación determinista por capítulos equilibrados, enriquecible opcionalmente mediante `OnDeviceAssistant` en lotes compactos (<= 4.096 tokens), preservando intactas las notas familiares (`author_note`).
2. Auditoría Fotográfica de Preimpresión: cálculo exacto en Rust de los DPI reales de cada imagen según su caja física en milímetros; si `DPI < 220`, emite aviso estructurado para la UI y adapta la maquetación a plantilla segura sin foto a sangre pixelada.
3. Compilación PDF Dual con `typst` + `typst-pdf` embebidos:
   - `interior.pdf`: plantillas en `assets/typst_templates/` con sangrado (`bleed`) de 3 mm, margen interior (`gutter`) dinámico según encuadernación (`hardcover`, `paperback` o ampliado para `coil`/espiral), control de viudas/huérfanas, tabla de contenidos e índice alfabético automático por ingrediente al final.
   - `cover.pdf`: lienzo desplegado (Contraportada + Lomo + Portada) calculando dinámicamente el ancho exacto del lomo en milímetros a partir del `page_count` real de `interior.pdf` y `paper_ppi`.
4. Test de Imprenta: añade un test automatizado que tome 15 recetas variadas, compile ambos PDFs en memoria y valide que los PDFs generados y sus dimensiones físicas son válidos.

Bloque B — Interfaz "Mercado Fresco Pop" (`apps/ui-shared`, `apps/tauri-app`, `apps/web-pwa`):
Sigue estrictamente todos los tokens CSS (`#FAF8F5`, `#26C485`, `#FF6B35`, `#E83F6F`, `#FFB800`), geometría Bento (`--radius-lg: 28px`), tipografías locales offline y componentes definidos en `UI_SPEC.md`:
1. Inicializa el workspace `pnpm` con Svelte 5 (Runes) y TypeScript estricto, cero recursos cargados desde CDNs externos (100 % funcional offline).
2. Implementa en `apps/ui-shared` las 4 vistas Bento completas:
   - `HomeBentoView.svelte`: saludo familiar, `NaturalSearchBar` conectada a la búsqueda híbrida RRF, `OcrHeroCard` naranja mandarina, tarjetas pastel para recetas con y sin foto, chips rápidos y `BottomNav` con botón central flotante de escáner.
   - `RecipeDetailView.svelte`: cabecera, nota familiar en tarjeta azafrán, `ServingsStepper` con escalado no lineal en Rust, `NutritionRingsCard` (los 3 anillos SVG de Proteína, Carbohidratos y Grasas) y cajón de variantes locales no destructivas.
   - `ActiveCookingView.svelte`: Modo Cocina "Manos Sucias" con `WakeLock` activo, instrucciones grandes de alto contraste, `GiantTimerRing` circular interactivo (`+1 min`, `+5 min`) y botonera inferior asimétrica.
   - `BookStudioView.svelte` y `BackupPanel.svelte`: maqueta visual del libro (Tapa Dura / Blanda / Espiral), semáforo de auditoría DPI, descarga local de PDFs Typst, pedido opcional Print-on-Demand y panel de copias de seguridad (Archivos iCloud/Drive, WebDAV/S3 y Buzón Familiar).
3. Conecta todos los comandos Rust en `apps/tauri-app/src-tauri` y deja funcional `apps/web-pwa` consumiendo `crates/wasm-web` para abrir, descifrar e importar enlaces familiares compartidos (`#key`).

Cierre del Proyecto:
- Verifica que pasen todos los checks de Rust (`fmt`, `clippy`, `test`, `wasm`) y de Frontend (`pnpm install`, `svelte-check` / `tsc` y `build`).
- Actualiza `README.md` con la guía completa de compilación para escritorio, Android, iOS, PWA y `relay-server`.
- Marca todas las casillas finales en `progress.md`, haz commit (`feat(phase-5): ...`) y `git push`.
```
