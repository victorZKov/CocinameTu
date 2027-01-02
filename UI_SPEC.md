# UI_SPEC.md — Sistema de Diseño "Mercado Fresco Pop" (Svelte 5 + Tauri v2 + Web PWA)

## 1. Para quién es y reglas de uso
La aplicación la usa gente sin ninguna experiencia. Se comprueba cada pantalla imaginando que la abre por primera vez una persona de 70 años. Este documento es obligatorio para `apps/ui-shared`, `apps/tauri-app` y `apps/web-pwa`.

1. **Una pantalla, una pregunta y un solo botón naranja.** El resto de acciones son botones redondos con icono y texto, o filas de una lista.
2. **Palabras de la calle.** Nunca «escalar», «OCR», «importar», «exportar», «cifrado», «sincronizar», «raciones» ni «AOVE» en pantalla. Se dice «para cuántas personas», «con una foto», «me la han enviado», «guardar una copia».
3. **No se enseña un control que no hace nada**, ni una función que no termina de funcionar.
4. **«Atrás» funciona siempre.** Cada pantalla es una entrada del historial. Al salir de un formulario guardado no se vuelve a él.
5. **Lo que no se puede deshacer se pregunta**, con el botón de no hacerlo primero. También desconectar un ordenador y borrar un dictado a medias.
6. **Letra base de 18px**, y 22px con «Letra grande» en Ajustes. Son los tamaños con el navegador sin tocar: la letra se define en porcentaje y crece con la del navegador. En iPhone y iPad crece con el tamaño elegido en los ajustes del sistema, hasta 36px (`textSize.ts`). Áreas táctiles de 48px como mínimo; botón principal de 60px. Texto blanco solo sobre `--color-action` (contraste 5:1), no sobre `--color-tangerine`.
7. **Una receta sin foto** lleva un dibujo según el tipo de plato, nunca un hueco gris.
8. **Sin lógica de negocio en la interfaz.** Svelte pinta el estado y llama a Rust (IPC en la aplicación, `wasm-web` en el navegador).
9. **Accesible según WCAG 2.2 AA.** Las reglas están en §5.2 y se comprueban en cada pantalla nueva.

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
  --text-secondary: #524941;      /* Metadatos, subtítulos y notas: 7:1 o más sobre los fondos claros */
  --text-placeholder: #6B6158;    /* Texto de ejemplo de los campos: más claro que lo escrito */
  --text-on-accent: #FFFFFF;      /* Texto sobre botones vibrantes */
  --border-subtle: #EFEAE2;       /* Divisor suave de tarjetas */

  /* Anillo de foco en dos colores: sobre fondo claro se ve el oscuro; sobre oscuro, el claro. */
  --focus-ring: #1E1916;
  --focus-ring-halo: #FFFFFF;

  /* Paleta Vibrante Pop + Variantes Pastel para Bento */
  --color-mint: #26C485;          /* Nutrición, salud, éxito, carbohidratos/verduras */
  --color-mint-soft: #EBF9F3;

  --color-tangerine: #FF6B35;     /* Acción principal, escáner OCR, cocinar, calor/grasas */
  --color-action: #C2410C;        /* Botón principal con texto blanco */
  --color-tangerine-soft: #FFF2EB;

  --color-berry: #E83F6F;         /* Libros impresos, favoritos familiares, proteínas, postres */
  --color-berry-soft: #FFF1F4;

  --color-saffron: #FFB800;       /* Temporizadores, trucos de la abuela, valoraciones */
  --color-saffron-soft: #FFF9E6;

  /* Tipografía (Fuentes locales empaquetadas en assets, CERO llamadas a Google Fonts CDN por privacidad/offline) */
  --font-display: 'Baloo 2', 'Plus Jakarta Sans', system-ui, sans-serif;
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

> **Regla Offline-First para Fuentes:** Empaquetar los archivos `.woff2` (`Plus Jakarta Sans` y `Baloo 2` para títulos) dentro de `apps/ui-shared/assets/fonts/`. Prohibido cargar fuentes desde servidores externos en tiempo de ejecución.

---

## 3. Navegación

* **Pestañas:** `Inicio`, `Recetas`, `Libro` (solo si el dispositivo puede crear los PDF) y `Ajustes`. Abajo en el móvil; a la izquierda desde 768px.
* Al entrar en una receta, en un formulario o en una opción, las pestañas desaparecen y arriba queda «Volver».
* `AppShell.svelte` guarda la pantalla en `history.state` como `AppView` (`types.ts`).
* Al cambiar de pantalla, el foco va al título nuevo y el título de la página lleva el nombre de la pantalla (`screenFocus.ts`, `screenTitle.ts`).
* La pestaña actual se distingue por el color y por una raya. Con la letra grande, las pestañas pasan a dos filas y el contenido deja debajo el alto real del menú.

---

## 4. Pantallas

0. **Asistente de inicio (`WelcomeView`)**, la primera vez: nombre, tamaño de la letra y, en el móvil, abrir la aplicación con la huella, la cara o el código del móvil. Todo se puede dejar para después. No crea ninguna cuenta. La aplicación empieza sin recetas.
   Con el cierre activado, `LockView` pide identificarse al abrir y al volver tras 3 minutos fuera. Rust no entrega ninguna receta mientras está cerrada (`src-tauri/src/setup.rs`). El cierre no cifra el archivo de recetas. Con el cierre activado, el selector de aplicaciones del móvil tampoco enseña las recetas.
1. **Inicio (`HomeView`)**: «¿Qué cocinamos hoy?» con una receta distinta cada día y el botón «Ver la receta». Debajo, «Añadir una receta» con botones redondos (Con una foto, Escribirla, De internet o Pegar texto, Me la han enviado) y las últimas recetas. Sin recetas, solo invita a guardar la primera.
2. **Recetas (`RecipesView`)**: buscador y lista.
3. **Añadir (`AddRecipeView`)**: una pregunta por pantalla: nombre, personas, ingredientes, pasos y truco. Con foto o desde internet se revisa el resultado antes de guardar. El dictado de la Fase 8 se añade como otra forma más (`AddWay`).
4. **Receta (`RecipeDetailView`)**: foto, nombre y tiempo; Enviar, Poner foto, Corregir y Borrar; truco; ingredientes con «N personas», que cambia las cantidades en la frase y en los pasos (`crates/domain/src/amounts.rs`: huevos enteros, medias cebollas, «1 diente» → «2 dientes»); pasos. Versiones sin gluten o con menos grasa y calorías, plegadas. Botón fijo «Empezar a cocinar».
5. **Cocinar (`ActiveCookingView`)**: «Ten a mano» con los ingredientes, y después un paso por pantalla con letra grande. El reloj suena y vibra hasta que se para, como mucho un minuto, y sigue en marcha al cambiar de paso. El aviso de que ha terminado se queda en pantalla hasta pulsar «Entendido». La pantalla no se apaga.
6. **Libro (`BookView`)**: dibujo de la tapa y botón «Hacer el libro». En pantallas propias: recetas del libro, apartados, título y tipo de tapa.
   * **Recetas del libro**: una casilla por receta y un botón para ponerlas o quitarlas todas. Al empezar van todas.
   * **Apartados**: se empieza con los que propone el motor. Se pueden añadir, ordenar, cambiar de nombre y quitar, y elegir las recetas de cada uno. Cada receta está en un solo apartado; las que se sacan pasan a «Otras recetas». Un apartado sin recetas no sale en el libro.
   * Lo preparado se conserva al ir a otra pantalla y se pierde al cerrar la aplicación (`bookParts.ts`).
   * No se muestra precio de imprenta mientras no haya un proveedor real.
7. **Ajustes (`SettingsView`)**: tamaño de la letra, guardar una copia (archivo `.cocina`) y ver las recetas en el ordenador.
   * **Ver las recetas en el ordenador** empieza con la foto al código. Debajo, «Escribir el código» (`TypePairingCode.svelte`) cambia la pantalla: una casilla, «Conectar» y «Prefiero hacer la foto». Nunca se ven las dos formas a la vez. El texto avisa de no escribir un código que haya mandado otra persona. Antes de conectar se pregunta «¿Conectar ese ordenador?».
   * En el ordenador, la ventana «Ver las recetas de mi móvil» (`PhoneCodeDialog.svelte`) enseña el dibujo y el botón «No puedo hacer la foto», que lo cambia por el código en letra grande y en grupos de cuatro. Dice cuánto dura y, si cambia, lo avisa con texto. Un lector de pantalla lo lee carácter a carácter.
8. **Enviar (`ShareSheetBento`)**: botón «Enviar por WhatsApp o correo», que abre el menú del móvil. Debajo, pasarla con un código y guardarla en un archivo.

9. **Buzones (`SpacesView`, `SpaceDetailView`, `SpacePeopleView`, `SpaceInviteView`, `SpaceAddRecipesView`, `PutInSpaceView`, `JoinSpaceView`)**: se entra por Ajustes, por el filtro de la lista o con un enlace de invitación. Las recetas que están en un buzón llevan su nombre en la lista y en la ficha (`SpaceMark`). Reglas y textos en `BUZONES_SPEC.md` §1 y §2.
10. **Avisos (`NoticesView`)**: botón con campana en Inicio, con el número de avisos sin ver. Arriba, las personas que piden entrar en un buzón, con «Aceptar» y «No aceptar».

---

## 5. Criterios de Aceptación de UI para el Agente (Fase 5)
1. **Cero dependencias externas en runtime:** La app abierta en modo avión debe cargar todas sus fuentes, iconos SVG, colores y animaciones sin un solo error de red en consola.
2. **Accesibilidad (WCAG 2.2 AA):**
   * Contraste: texto principal y secundario `>= 7:1`; cualquier otro texto `>= 4,5:1`; bordes de los campos, anillos y marcas de lo elegido `>= 3:1`.
   * Nada se corta, se monta ni obliga a desplazarse en horizontal a 320px de ancho con la letra al 200 %.
   * Todo se puede hacer con el teclado y el foco se ve siempre. Ninguna acción deja el foco en `body`: al abrir, cerrar, guardar o borrar va al título o al botón que corresponde.
   * Un botón que está esperando usa `aria-disabled` y no hace nada al pulsarlo. Con `disabled` perdería el foco.
   * Las esperas y los resultados se escriben en una región `role="status"` que ya está en la página antes de que cambie su texto.
   * Los errores se quedan en pantalla hasta pulsar «Cerrar». Las confirmaciones desaparecen solas (`Notices.svelte`).
   * Lo elegido y lo que propone la aplicación no se distinguen solo por el color, y se ven con los colores forzados del sistema (`forced-colors`).
   * Todos los botones con solo un icono tienen `aria-label`. Si una lista repite un botón, cada uno dice a qué elemento pertenece.
3. **Rendimiento:** Transiciones suaves a 60 fps usando únicamente propiedades componibles por GPU (`transform`, `opacity`), sin librerías pesadas de animación.
4. **Verificación automática:** `pnpm --filter @recetario/ui-shared check` (`svelte-check` + `tsc --noEmit`) sin errores ni warnings antes de cerrar la Fase 5.

---

## 6. Web `cocinametu.es`

1. **Portada `/`. Tiene un único objetivo: que se instale la aplicación.** La página sigue una sola receta:
   * *«Cuenta tu receta en voz alta y queda escrita»*, con el botón de instalar y `SpokenRecipe.svelte`: lo que se dice y lo que la aplicación escribe, sobre un mantel de cuadros. Lo propuesto va en amarillo y subrayado, y se explica con texto. Se puede parar con «Parar» y repetir con «Verlo otra vez». Empieza cuando se ve en pantalla, y cada línea se escribe al nombrarla. En el móvil el orden es título, demostración y botón de instalar; los tres tienen que caber en la primera pantalla de 412 × 732 y la demostración completa en la de 390 × 664. La explicación va después del botón. `web_home_example.rs` comprueba que el motor escribe exactamente eso.
   * La foto a la libreta, las personas (`PeopleDemo.svelte`, que calcula con el motor en Wasm), cocinar paso a paso, enviarla y el libro. Cierra con preguntas y otra vez el botón de instalar.
   * No se anuncia nada que la aplicación no haga. Las condiciones del dictado están en las preguntas.

    El botón depende de quien entra (`InstallApp.svelte`):
   * Android: Google Play o, mientras no esté, el APK (`/descargas/cocinametu.apk`) con los pasos de instalación.
   * iPhone: App Store. Mientras no esté, «Usar la versión web», que dice lo que le falta, y «Descargar para Android».
   * Ordenador: un código QR para abrir la web en el móvil y «Descargar para Android».

   En Android y en el ordenador la versión web solo está en el menú, porque no permite dictar, hacer fotos a las recetas ni preparar el libro. En Android, `/app` enseña arriba un aviso para instalar la aplicación (`InstallBanner.svelte`).

   Las direcciones de las tiendas están en `apps/web-pwa/src/appLinks.ts`. No se enseña el botón de una tienda sin ficha publicada.
2. **Lo técnico va solo en `/tecnico`**, al final del menú. La portada no habla de cifrado, código abierto ni arquitectura.
   Todas las páginas públicas llevan al pie `/privacidad` y `/aviso-legal`. El texto de privacidad está también en «Ajustes» de la aplicación (`PrivacyText.svelte`) y tiene que coincidir con lo que guarda el servidor.
3. **Receta recibida `/s/{id}#clave`**: quién la envía, la receta, «Cocinar paso a paso» y «Guardar la receta». Al final, invitación a conocer la aplicación.
4. **`/m/{box_id}`**: comprueba la invitación al abrirse y muestra un formulario para escribir una receta y enviarla al buzón: nombre de quien envía (opcional), plato, personas, ingredientes, pasos y nota. Al terminar dice que la receta está enviada y deja enviar otra. Si la invitación no sirve, explica el motivo y deja probar otra vez. Lo escrito no se pierde si falla el envío.
5. **`/app`**: la misma `AppShell` de la aplicación, sin foto ni libro. Las recetas se guardan en el navegador salvo que se elija «Borrarlas de aquí» en Ajustes. Lo guardado no está protegido: Ajustes avisa de no guardarlas en un ordenador que usen otras personas. La conexión con el móvil no se guarda: tras recargar hay que conectar otra vez.

---

## 7. Dictado de Recetas (`DictateRecipe.svelte` y `VoiceButton.svelte`, Fase 8)

Pensado para personas mayores: una sola cosa por pantalla, frases cortas y sin términos técnicos. Si el móvil no puede transcribir en local, no aparece nada de esto. En la web tampoco.

1. **Entrada:** **«Dictarla»** es la primera forma de «Añadir una receta», en Inicio y en la pantalla de añadir (`AddWay = 'speak'`).
2. **Dictado guiado (`DictateRecipe`):**
   * Tres pantallas: *«¿Cómo se llama el plato?»*, *«¿Qué lleva y para cuántos es?»* y *«¿Cómo se hace?»*. Debajo, un ejemplo.
   * Botón de micrófono redondo de `9rem`. Se pulsa una vez para empezar y «Ya está» para terminar; no hay que mantenerlo pulsado.
   * El estado se indica con texto, color y un círculo que sigue el volumen de la voz: *«Te escucho…»*, *«En pausa»*. Respeta `prefers-reduced-motion`.
   * El texto aparece a `1.4rem` mientras se habla.
   * Un silencio de 20 segundos no termina el dictado: pasa a pausa y lo explica, *«He dejado de escuchar porque había silencio. Pulsa Seguir hablando.»*, con **«Seguir hablando»**.
   * Al terminar, el texto ya ordenado se puede tocar y corregir. Acciones: **«Añadir más»**, **«Borrar y decirlo otra vez»** y **«Siguiente»**. En el nombre hay una sola, **«Decirlo otra vez»**, que lo sustituye, y **«Deshacer»** para recuperar el anterior. El borrador guarda solo el nombre que está en la casilla.
   * En la primera pantalla, *«Prefiero contarla toda seguida»* lleva al modo libre.
3. **Revisión (*«¿Está bien?»*):**
   * Nombre, personas, ingredientes, pasos y truco. Cada casilla se corrige escribiendo o dictando.
   * *«Nos falta saber»*, sobre `--color-saffron-soft`, pregunta por lo que falta: nombre, personas, ingredientes o pasos. Para guardar hacen falta el nombre, los ingredientes y los pasos; el resto se puede dejar sin responder. Si al guardar falta uno, se marca su casilla, se dice qué escribir y el foco va a ella. Las cantidades las propone «Te ayudamos a completarla» (§8).
   * *«Ver lo que dije»* muestra lo dicho, sin ordenar.
4. **En las casillas de escribir y de corregir una receta (`VoiceButton`):** botón con micrófono debajo de cada una. En el nombre, lo dictado sustituye a lo que había; en las demás, se añade en líneas nuevas. **«Deshacer»** lo quita. Mientras se dicta no se puede guardar.
5. **Avisos:** permiso de micrófono denegado, permiso de reconocimiento de voz denegado (solo en iOS anterior a 26), idioma pendiente de descarga (con botón **«Descargar»**) y *«Tienes una receta a medias»*, con **«Seguir con ella»** y **«Borrarla y empezar otra»**, que pregunta antes de borrar. Pendiente: un botón que abra los ajustes del móvil cuando falta el permiso.

## 8. Ayuda para Completar la Receta (`RecipeHelp.svelte` y `RecipeFields.svelte`)

Aparece encima de las casillas al revisar una receta dictada, escrita, pegada, de internet o de una foto, y en «Corregir la receta». Si no hay nada que proponer, no se muestra; mientras se dicta, tampoco.

1. **Título:** *«Te ayudamos a completarla»*.
2. **Ingredientes:** *«Lo que se suele echar para 4 personas. Si tú le echas otra cantidad, cámbiala.»* Cada línea lleva un botón **«Poner»**. Si hay más de una, **«Ponerlo todo»**.
3. **Pasos:** *«Faltaba el tiempo o el calor del horno. Esto es lo habitual.»*, con los mismos botones.
4. **Avisos:** frases que explican qué no cuadra y qué hacer. No bloquean el guardado.
5. **«Deshacer lo último»** devuelve el texto anterior.
6. En una receta guardada, **«Arreglar las mayúsculas y los puntos»** ordena el texto; en una nueva se hace solo.
7. Si se cambia el número de personas o el texto, las propuestas se calculan de nuevo.
