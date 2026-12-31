# UI_SPEC.md — Sistema de Diseño "Mercado Fresco Pop" (Svelte 5 + Tauri v2 + Web PWA)

## 1. Filosofía Visual y Principios UX
Este documento define de forma obligatoria la interfaz de usuario para `apps/ui-shared`, `apps/tauri-app` y `apps/web-pwa`. Sustituye cualquier referencia previa a estéticas sobrias o monocromáticas en `SPEC.md`.

1. **Estilo "Mercado Fresco Pop" (Bento Grid Familiar):** Modular, colorido, cálido, extremadamente intuitivo e intergeneracional (usable sin esfuerzo tanto por niños como por personas mayores).
2. **Dignificación de recetas sin foto:** Las recetas recién escaneadas de manuscritos que aún no tengan foto propia utilizan tarjetas Bento con fondos pastel (`mint-light`, `tangerine-light`, `berry-light`, `saffron-light`) e iconografía gastronómica limpia en SVG; prohibido mostrar rectángulos grises vacíos.
3. **Ergonomía de Cocina Real ("Manos Sucias"):** Áreas táctiles mínimas de `48x48px` (botones primarios de `56px` de altura), alto contraste tipográfico y cero menús ocultos de más de un nivel.
4. **Cero Lógica de Negocio en UI:** Svelte 5 (Runes: `$state`, `$derived`, `$effect`) únicamente gestiona estado visual y despacha comandos tipados hacia el núcleo en Rust (Tauri IPC en app nativa / `wasm-web` en navegador).

---

## 2. Tokens de Diseño CSS (`apps/ui-shared/src/styles/tokens.css`)

Se utilizará CSS nativo moderno con Custom Properties (compatible con utilidades ligeras si se desea, pero respetando estrictamente estos tokens):

```css
:root {
  /* Superficies y Fondos */
  --bg-canvas: #FAF8F5;           /* Fondo principal papel crema cálido */
  --bg-card: #FFFFFF;             /* Superficie de tarjeta Bento estándar */
  --bg-elevated: #FFFDF9;         /* Modales y barra inferior */

  /* Tipografía y Tinta */
  --text-primary: #1E1916;        /* Carbón cálido de máximo contraste (AAA) */
  --text-secondary: #6B6158;      /* Metadatos, subtítulos y notas */
  --text-on-accent: #FFFFFF;      /* Texto sobre botones vibrantes */
  --border-subtle: #EFEAE2;       /* Divisor suave de tarjetas */

  /* Paleta Vibrante Pop + Variantes Pastel para Bento */
  --color-mint: #26C485;          /* Nutrición, salud, éxito, carbohidratos/verduras */
  --color-mint-soft: #EBF9F3;

  --color-tangerine: #FF6B35;     /* Acción principal, escáner OCR, cocinar, calor/grasas */
  --color-tangerine-soft: #FFF2EB;

  --color-berry: #E83F6F;         /* Libros impresos, favoritos familiares, proteínas, postres */
  --color-berry-soft: #FFF1F4;

  --color-saffron: #FFB800;       /* Temporizadores, trucos de la abuela, valoraciones */
  --color-saffron-soft: #FFF9E6;

  /* Tipografía (Fuentes locales empaquetadas en assets, CERO llamadas a Google Fonts CDN por privacidad/offline) */
  --font-display: 'Fraunces', 'Plus Jakarta Sans', system-ui, sans-serif;
  --font-sans: 'Plus Jakarta Sans', -apple-system, BlinkMacSystemFont, sans-serif;
  --font-mono: 'JetBrains Mono', ui-monospace, monospace; /* Para cronómetros y gramos */

  /* Radios y Espaciado Bento */
  --radius-sm: 12px;
  --radius-md: 20px;
  --radius-bento: 28px;
  --radius-pill: 9999px;

  /* Elevación */
  --shadow-bento: 0 4px 14px rgba(30, 25, 22, 0.05), 0 1px 3px rgba(30, 25, 22, 0.03);
  --shadow-cta: 0 6px 16px rgba(255, 107, 53, 0.25);
  --shadow-nav: 0 -4px 20px rgba(30, 25, 22, 0.06);
}
```

> **Regla Offline-First para Fuentes:** Empaquetar los archivos `.woff2` (`Plus Jakarta Sans` y opcionalmente `Fraunces` para títulos editoriales) dentro de `apps/ui-shared/assets/fonts/`. Prohibido cargar fuentes desde servidores externos en tiempo de ejecución.

---

## 3. Arquitectura de Navegación y Layout Global

* **En Móvil (iOS / Android / Web estrecha `< 768px`):**
  * Contenedor principal con `padding-bottom: calc(84px + env(safe-area-inset-bottom))` y respeto estricto de `env(safe-area-inset-top)` para Dynamic Island / notch.
  * **Bottom Navigation Bar** fija con 5 posiciones:
    1. `Inicio` (Icono casa/bento)
    2. `Recetas` (Icono libro abierto/buscador)
    3. **Botón Central Flotante (`FAB`) en `--color-tangerine` (`60x60px`):** Icono de Cámara/Escáner para capturar receta en 1 toque desde cualquier lugar.
    4. `Libros` (Estudio editorial e imprenta)
    5. `Ajustes` (Copias de seguridad, biometría y buzón familiar)
* **En Tablet / Escritorio / Web ancha (`>= 768px`):**
  * La barra inferior se transforma automáticamente en un **Sidebar izquierdo compacto** y la rejilla Bento pasa de 2 a 3–4 columnas fluidas (`grid-template-columns: repeat(auto-fill, minmax(280px, 1fr))`).

---

## 4. Especificación de las 4 Vistas Principales

### 4.1. Vista 1: Inicio y Descubrimiento (`HomeBentoView.svelte`)
1. **Cabecera Familiar:** Saludo cercano (`¡Hola, Familia!`) + píldora interactiva con el nombre del recetario activo y estado local (`100 % en tu dispositivo`).
2. **Buscador Directo (`NaturalSearchBar.svelte`):**
   * Input redondeado (`--radius-pill`) de altura `52px` con placeholder rotativo o claro: *"Buscar por sabor, tiempo, ingrediente... (ej. cuchara en < 25 min)"*.
   * Muestra instantáneamente chips de los filtros detectados por el motor híbrido RRF de Rust (ej. badge `[<= 25 min]` + `[Sin lactosa]`).
3. **Tarjeta Bento Hero — Escáner IA Local (`OcrHeroCard.svelte`):**
   * Ocupa ancho completo (`col-span-2`), fondo `--color-tangerine-soft`, borde suave y botón/etiqueta vibrante `--color-tangerine` (`Escaneo Offline Gratis`).
   * Ofrece 4 acciones directas al pulsar o desplegar: **Cámara / Manuscrito**, **Dictar receta**, **Pegar URL de Web/Red Social**, **Escribir a mano**.
4. **Doble Bento Destacado (2 columnas `1fr 1fr`):**
   * Columna izquierda (`--color-mint-soft`): *"Último cocinado"* o *"Rápida para hoy"*.
   * Columna derecha (`--color-berry-soft`): *"Con truco familiar"* (recetas que tienen `author_note` relleno).
5. **Carrusel Horizontal de Chips Táctiles:**
   * Píldoras con icono + texto: `De cuchara`, `< 20 min`, `Postres de casa`, `Toque picante`, `Sin gluten`.

### 4.2. Vista 2: Ficha de Receta y Nutrición (`RecipeDetailView.svelte`)
1. **Cabecera Visual:**
   * Si hay foto: imagen `16:10` con esquinas inferiores redondeadas y píldora flotante (`Favorito de casa • 35 min • Fácil`).
   * Si no hay foto: cabecera ilustrada sobre color pastel según `DishCategory` con botón discreto *"Añadir nuestra primera foto"*.
2. **Bloque Editorial + Nota Familiar:**
   * Título grande (`24px–28px`, peso 700).
   * Si existe `author_note`, se renderiza en una tarjeta `--color-saffron-soft` con icono de chispa/corazón: *"El truco de casa: ..."*.
3. **Bento de Escalado Inteligente (`ServingsStepper.svelte`):**
   * Botones `-` y `+` de `44x44px`, texto central `4 Comensales` y subtítulo `Escalado inteligente de ingredientes`.
   * Al cambiar el número, invoca al motor `ScalingMode` de Rust; si algún ingrediente usa `SublinearSpice` o `FixedFrying`, muestra una micro-etiqueta informativa junto al ingrediente (ej. *"Picante ajustado suavemente"*).
4. **Bento de Análisis Nutricional Local (`NutritionRingsCard.svelte`):**
   * **3 Anillos SVG circulares** en fila horizontal:
     * **Proteína:** trazo `--color-berry`, valor central en gramos (`12g`).
     * **Carbohidratos:** trazo `--color-mint`, valor central en gramos (`22g`).
     * **Grasas:** trazo `--color-tangerine`, valor central en gramos (`14g`).
   * Pie de tarjeta con píldora resumen: `{kcal} kcal / ración` + etiquetas automáticas de alérgenos/dieta (`100% Sin lactosa`, `Sin gluten`, etc.) + indicador discreto de cobertura del catálogo.
5. **Tarjeta de Sugerencia de Variante (`VariantSuggestionDrawer.svelte`):**
   * Chips de mejora bajo demanda: `Hacer más ligera`, `Versión sin gluten`, `Versión vegana`, `Potenciar umami`.
   * Muestra las sustituciones calculadas localmente con botón **"Guardar como Variante"** (nunca sobrescribe la receta original).
6. **CTA Fijo / Destacado Inferior:**
   * Botón ancho completo en `--color-tangerine` con sombra `--shadow-cta`: **`¡Empezar a Cocinar! (Modo Manos Sucias)`**.

### 4.3. Vista 3: Modo Cocina Activa (`ActiveCookingView.svelte`)
Al entrar en esta vista se activa automáticamente el plugin `WakeLock` (pantalla siempre encendida):
1. **Cabecera de Progreso:** Barra horizontal animada (`Paso X de N`) + botón `Salir` bien separado para evitar toques accidentales.
2. **Instrucción de Alta Visibilidad:** Texto del paso actual en `24px–28px`, interlineado `1.35`, máximo contraste `--text-primary` sobre `--bg-canvas`, legible a más de 1 metro de distancia en la encimera.
3. **Temporizador Circular Gigante (`GiantTimerRing.svelte`):**
   * Si el paso tiene `timer_seconds`, aparece un anillo SVG interactivo de `200x200px` en `--color-tangerine` / `--color-saffron` con dígitos monoespaciados grandes (`25:00`), pulsación central para Pausar/Reanudar y píldoras rápidas **`+1 min`** y **`+5 min`**.
   * Si el paso tiene `temperature_celsius`, muestra badge térmico debajo: `Fuego / Horno: 180 °C`.
   * Permite tener temporizadores de pasos anteriores corriendo en segundo plano en una mini-píldora flotante superior.
4. **Botonera Inferior Asimétrica Anti-Errores:**
   * Izquierda (`35%` ancho): `← Anterior` (fondo neutro).
   * Derecha (`65%` ancho, altura `60px`): `¡Siguiente Paso! →` en `--color-tangerine`.

### 4.4. Vista 4: Estudio del Libro y Copias (`BookStudioView.svelte` & `BackupPanel.svelte`)
1. **Tarjeta Bento Maqueta del Libro:**
   * Representación visual del libro (mostrando anillas si se elige `Espiral` o lomo cosido si se elige `Tapa Dura`) con título editable, subtítulo y contador de recetas/páginas.
   * Selector táctil de encuadernación: `Tapa Dura`, `Tapa Blanda`, `Espiral de Cocina`.
2. **Lista Bento de Capítulos (Drag & Drop o Reordenación Táctil Simple):**
   * Muestra capítulos propuestos localmente (`1. Entrantes y Tapas`, `2. Platos de Cuchara`, `3. Los Dulces de Casa`) + estado de la auditoría fotográfica de Rust (`Fotos auditadas: 300 DPI` en verde menta, o aviso ámbar si alguna foto baja de `220 DPI` con opción de cambiar plantilla en 1 toque).
3. **Doble Acción Editorial:**
   * Botón `--color-mint-soft` (texto verde oscuro): **`Previsualizar / Descargar PDF de Imprenta`** (generado 100 % en local por Typst).
   * Botón `--color-berry`: **`Enviar a Imprimir y Encuadernar`** (flujo opcional de cotización y pedido Print-on-Demand).
4. **Tarjeta Bento de Soberanía de Datos (`BackupStatusCard.svelte`):**
   * Estado claro del respaldo local (`iCloud • Google Drive • WebDAV • Archivo .zip`), botón de *Exportar copia ahora*, desbloqueo biométrico y acceso al *Buzón Familiar Colaborativo* (compartir enlace cifrado `#key` o QR).

---

## 5. Criterios de Aceptación de UI para el Agente (Fase 5)
1. **Cero dependencias externas en runtime:** La app abierta en modo avión debe cargar todas sus fuentes, iconos SVG, colores y animaciones sin un solo error de red en consola.
2. **Accesibilidad:** Todos los botones con solo icono tienen `aria-label`; contraste de texto principal `>= 7:1`; soporte de navegación por teclado en escritorio/web.
3. **Rendimiento:** Transiciones suaves a 60 fps usando únicamente propiedades componibles por GPU (`transform`, `opacity`), sin librerías pesadas de animación.
4. **Verificación automática:** `pnpm --filter @recetario/ui-shared check` (`svelte-check` + `tsc --noEmit`) sin errores ni warnings antes de cerrar la Fase 5.

---

## 6. Layouts Responsivos Desktop Bento para `cocinametu.es` (Fase 6)

1. **Web Pública (`/` · `/s/{id}#key` · `/m/{box_id}#pk_hash`):**
   * **Landing `/`:** Cabecera editorial sobre `--bg-canvas` (`#FAF8F5`), tarjeta Hero dividida en 2 columnas (`1.2fr 0.8fr` en escritorio): propuesta de valor familiar + enlaces Open Source/descarga a la izquierda y tarjeta interactiva **"Acceso Familiar QR"** (SVG QR compacto `cocinametu://pair?s=...&h=...` + barra de cuenta atrás de 120 s con renovación automática) a la derecha; debajo, rejilla Bento 2×2 de los **4 pilares** (*Escaneo IA 100 % Local*, *Seguridad Post-Cuántica X-Wing*, *Libro Impreso con Typst*, *Copias Soberanas .tar.zst*).
   * **Visor `/s/{id}#key`:** Ficha editorial directa descifrada en cliente con `ServingsStepper`, `NutritionRingsCard`, botón de Modo Cocina con `WakeLock` y botón de exportación local.
   * **Buzón `/m/{box_id}#pk_hash`:** Formulario festivo Bento para que cualquier familiar aporte su receta, foto y dedicatoria al libro verificando `#pk_hash` y sellando con `X-Wing` en su navegador.
2. **Área Privada `cocinametu.es/app` (Workspace Panorámico de 3 Columnas en Escritorio `>= 1100px`):**
   * **Columna 1 (`236px`):** Barra lateral familiar con estado del canal E2EE vinculado, modo de persistencia (*Sesión efímera en RAM `zeroize`* vs *Recordar cifrado en OPFS/IndexedDB*) y botón explícito **"Cerrar sesión y borrar datos locales"**.
   * **Columna 2 (`minmax(0, 1.35fr)`):** Panel maestro-detalle del recetario (búsqueda local en `wasm-web`, lista Bento, ficha con anillos de macros y lanzamiento de Modo Manos Sucias a pantalla completa).
   * **Columna 3 (`minmax(320px, 0.9fr)`):** Panel lateral vivo con Estudio del Libro, Buzón Familiar Colaborativo y estado de sincronización diferencial cifrada (`/v1/sync/{channel_id}`).
   * En tablet y móvil (`< 1100px`), el layout colapsa limpiamente a navegación por pestañas Bento manteniendo áreas táctiles `>= 48x48px`.

---

## 7. Dictado de Recetas (`DictationView.svelte` y `DictationReview.svelte`, Fase 8)

Pensado para personas mayores: una sola cosa por pantalla, frases cortas y sin términos técnicos.

1. **Entrada:** botón **"Dictar receta"** con icono de micrófono y texto, de `56px` de alto como mínimo, visible en Inicio sin desplegar nada. Se oculta si el teléfono no puede transcribir en local.
2. **Dictado guiado (`DictationView`):**
   * Tres pantallas con la pregunta en `28px`: *"¿Cómo se llama el plato?"*, *"¿Qué lleva y para cuántos es?"*, *"¿Cómo se hace?"*. Debajo, un ejemplo breve.
   * Botón de micrófono de `120x120px` en `--color-tangerine`. Se pulsa una vez para empezar y otra para terminar; prohibido exigir mantenerlo pulsado.
   * El estado se indica con texto, color y movimiento a la vez: *"Te escucho…"*, *"En pausa"*. Respeta `prefers-reduced-motion`.
   * El texto aparece a `22px` o más mientras se habla.
   * Un silencio no termina el dictado: pasa a *"En pausa. Pulsa para seguir"*.
   * Acciones: **"Repetir"**, **"Añadir más"** y **"Siguiente"**. Enlace secundario *"Prefiero contarla de corrido"* para el modo libre.
3. **Revisión (`DictationReview`):**
   * Ficha ya ordenada con título, comensales, ingredientes y pasos. Cada elemento se corrige tocándolo, escribiendo o volviendo a dictarlo.
   * Los datos dudosos van sobre `--color-saffron-soft` con una pregunta concreta: *"¿Cuánta harina?"*. Se puede guardar sin responder.
   * *"Ver lo que dije"* muestra la transcripción original.
   * Botón principal: **"Guardar receta"**.
4. **Avisos en lenguaje llano:** permiso de micrófono denegado (con botón a los ajustes), modelo de voz pendiente de descarga y borrador recuperado (*"Tienes una receta a medias. ¿Seguimos?"*).
5. **Accesibilidad:** compatible con VoiceOver y TalkBack, y con el tamaño de letra del sistema al 200 % sin cortar texto. Los cambios de estado se anuncian con `aria-live="polite"`.
