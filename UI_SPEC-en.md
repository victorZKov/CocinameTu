# UI_SPEC.md — "Mercado Fresco Pop" Design System (Svelte 5 + Tauri v2 + Web PWA)

> English translation of [`UI_SPEC.md`](./UI_SPEC.md). If they differ, the Spanish version applies.

## 1. Who it is for and usage rules
The app is used by people with no experience at all. Each screen is checked by imagining that a 70-year-old person opens it for the first time. This document is mandatory for `apps/ui-shared`, `apps/tauri-app` and `apps/web-pwa`.

1. **One screen, one question and a single orange button.** All other actions are round buttons with an icon and text, or rows in a list.
2. **Everyday words.** Never «escalar» (to scale), «OCR», «importar» (to import), «exportar» (to export), «cifrado» (encryption), «sincronizar» (to synchronise), «raciones» (portions) or «AOVE» (abbreviation for extra virgin olive oil) on screen. The app says «para cuántas personas» (for how many people), «con una foto» (with a photo), «me la han enviado» (someone sent it to me), «guardar una copia» (save a copy).
3. **No control that does nothing is shown**, nor a feature that does not work all the way through.
4. **«Atrás» (Back) always works.** Each screen is one history entry. After leaving a saved form, you do not go back to it.
5. **Anything that cannot be undone is confirmed first**, with the button for not doing it placed first. This also applies to disconnecting a computer and deleting a half-finished dictation.
6. **Base font size of 18px**, and 22px with «Letra grande» (Large text) in Settings. These are the sizes with an untouched browser: the font is defined as a percentage and grows with the browser's. On iPhone and iPad it grows with the size chosen in the system settings, up to 36px (`textSize.ts`). Touch targets of at least 48px; primary button of 60px. White text only on `--color-action` (contrast 5:1), not on `--color-tangerine`.
7. **A recipe without a photo** gets a drawing according to the type of dish, never a grey gap.
8. **No business logic in the interface.** Svelte renders the state and calls Rust (IPC in the app, `wasm-web` in the browser).
9. **Accessible to WCAG 2.2 AA.** The rules are in §5.2 and are checked on every new screen.

---

## 2. CSS Design Tokens (`apps/ui-shared/src/styles/tokens.css`)

Modern native CSS with Custom Properties is used (compatible with lightweight utilities if wanted, but strictly respecting these tokens):

```css
:root {
  /* Surfaces and Backgrounds */
  --bg-canvas: #FAF8F5;           /* Main background, warm cream paper */
  --bg-card: #FFFFFF;             /* Standard Bento card surface */
  --bg-elevated: #FFFDF9;         /* Modals and bottom bar */

  /* Typography and Ink */
  --text-primary: #1E1916;        /* Warm charcoal with maximum contrast (AAA) */
  --text-secondary: #524941;      /* Metadata, subtitles and notes: 7:1 or more on the light backgrounds */
  --text-placeholder: #6B6158;    /* Placeholder text in fields: lighter than typed text */
  --text-on-accent: #FFFFFF;      /* Text on vibrant buttons */
  --border-subtle: #EFEAE2;       /* Soft card divider */

  /* Two-colour focus ring: on a light background the dark one shows; on a dark one, the light one. */
  --focus-ring: #1E1916;
  --focus-ring-halo: #FFFFFF;

  /* Vibrant Pop Palette + Pastel Variants for Bento */
  --color-mint: #26C485;          /* Nutrition, health, success, carbohydrates/vegetables */
  --color-mint-soft: #EBF9F3;

  --color-tangerine: #FF6B35;     /* Primary action, OCR scanner, cooking, heat/fats */
  --color-action: #C2410C;        /* Primary button with white text */
  --color-tangerine-soft: #FFF2EB;

  --color-berry: #E83F6F;         /* Printed books, family favourites, proteins, desserts */
  --color-berry-soft: #FFF1F4;

  --color-saffron: #FFB800;       /* Timers, grandma's tricks, ratings */
  --color-saffron-soft: #FFF9E6;

  /* Typography (Local fonts bundled in assets, ZERO calls to Google Fonts CDN for privacy/offline) */
  --font-display: 'Baloo 2', 'Plus Jakarta Sans', system-ui, sans-serif;
  --font-sans: 'Plus Jakarta Sans', -apple-system, BlinkMacSystemFont, sans-serif;
  --font-mono: 'JetBrains Mono', ui-monospace, monospace; /* For timers and grams */

  /* Bento Radii and Spacing */
  --radius-sm: 12px;
  --radius-md: 20px;
  --radius-bento: 28px;
  --radius-pill: 9999px;

  /* Elevation */
  --shadow-bento: 0 4px 14px rgba(30, 25, 22, 0.05), 0 1px 3px rgba(30, 25, 22, 0.03);
  --shadow-cta: 0 6px 16px rgba(255, 107, 53, 0.25);
  --shadow-nav: 0 -4px 20px rgba(30, 25, 22, 0.06);
}
```

> **Offline-First Rule for Fonts:** Bundle the `.woff2` files (`Plus Jakarta Sans`, and `Baloo 2` for titles) inside `apps/ui-shared/assets/fonts/`. Loading fonts from external servers at runtime is forbidden.

---

## 3. Navigation

* **Tabs:** `Inicio` (Home), `Recetas` (Recipes), `Libro` (Book; only if the device can create the PDFs) and `Ajustes` (Settings). At the bottom on a phone; on the left from 768px.
* On entering a recipe, a form or an option, the tabs disappear and «Volver» (Back) remains at the top.
* `AppShell.svelte` stores the screen in `history.state` as `AppView` (`types.ts`).
* When the screen changes, focus moves to the new title and the page title carries the screen name (`screenFocus.ts`, `screenTitle.ts`).
* The current tab is distinguished by colour and by a line. With large text, the tabs move to two rows and the content leaves the menu's real height free below it.

---

## 4. Screens

0. **Start-up assistant (`WelcomeView`)**, the first time: name, text size and, on a phone, opening the app with the phone's fingerprint, face or passcode. Everything can be left for later. It creates no account. The app starts with no recipes.
   With the lock enabled, `LockView` asks for identification on opening and on returning after 3 minutes away. Rust hands over no recipe while it is locked (`src-tauri/src/setup.rs`). The lock does not encrypt the recipe file. With the lock enabled, the phone's app switcher does not show the recipes either.
1. **Home (`HomeView`)**: «¿Qué cocinamos hoy?» (What shall we cook today?) with a different recipe each day and the button «Ver la receta» (See the recipe). Below it, «Añadir una receta» (Add a recipe) with round buttons (Con una foto, Escribirla, De internet o Pegar texto, Me la han enviado: With a photo, Write it, From the internet or Paste text, Someone sent it to me) and the latest recipes. With no recipes, it only invites you to save the first one.
2. **Recipes (`RecipesView`)**: search box and list.
3. **Add (`AddRecipeView`)**: one question per screen: name, people, ingredients, steps and tip. With a photo or from the internet, the result is reviewed before saving. The dictation of Phase 8 is added as one more way (`AddWay`).
4. **Recipe (`RecipeDetailView`)**: photo, name and time; Enviar, Poner foto, Corregir and Borrar (Send, Add photo, Correct and Delete); tip; ingredients with «N personas» (N people), which changes the quantities in the sentence and in the steps (`crates/domain/src/amounts.rs`: whole eggs, half onions, «1 diente» → «2 dientes» (1 clove → 2 cloves)); steps. Gluten-free or lower-fat and lower-calorie versions, collapsed. Fixed button «Empezar a cocinar» (Start cooking).
5. **Cooking (`ActiveCookingView`)**: «Ten a mano» (Have to hand) with the ingredients, and then one step per screen in large text. The timer sounds and vibrates until it is stopped, for at most one minute, and keeps running when you change step. The notice that it has finished stays on screen until «Entendido» (Got it) is pressed. The screen does not turn off.
6. **Book (`BookView`)**: drawing of the cover and button «Hacer el libro» (Make the book). On their own screens: recipes in the book, sections, title and cover type.
   * **Recipes in the book**: one checkbox per recipe and a button to add or remove them all. At the start all are included.
   * **Sections**: you start with the ones the engine proposes. You can add, reorder, rename and remove them, and choose the recipes of each one. Each recipe is in only one section; those taken out move to «Otras recetas» (Other recipes). A section with no recipes does not appear in the book.
   * What has been prepared is kept when going to another screen and is lost when the app is closed (`bookParts.ts`).
   * No print price is shown while there is no real provider.
7. **Settings (`SettingsView`)**: text size, save a copy (`.cocina` file) and view the recipes on the computer.
   * **Viewing the recipes on the computer** starts with taking a photo of the code. Below it, «Escribir el código» (Type the code) (`TypePairingCode.svelte`) changes the screen: one field, «Conectar» (Connect) and «Prefiero hacer la foto» (I prefer to take the photo). The two ways are never visible at once. The text warns against typing a code that another person has sent. Before connecting it asks «¿Conectar ese ordenador?» (Connect that computer?).
   * On the computer, the window «Ver las recetas de mi móvil» (See the recipes on my phone) (`PhoneCodeDialog.svelte`) shows the code picture and the button «No puedo hacer la foto» (I cannot take the photo), which replaces it with the code in large text and in groups of four. It says how long it lasts and, if it changes, says so in text. A screen reader reads it character by character.
8. **Send (`ShareSheetBento`)**: button «Enviar por WhatsApp o correo» (Send by WhatsApp or email), which opens the phone's menu. Below it, pass it on with a code and save it to a file.

9. **Mailboxes (`SpacesView`, `SpaceDetailView`, `SpacePeopleView`, `SpaceInviteView`, `SpaceAddRecipesView`, `PutInSpaceView`, `JoinSpaceView`)**: opened from Settings, from the filter in the list or with an invitation link. Recipes that are in a mailbox carry its name in the list and on the recipe page (`SpaceMark`). Rules and texts in `BUZONES_SPEC.md` §1 and §2.
10. **Notices (`NoticesView`)**: a button with a bell on Home, with the number of unseen notices. At the top, the people asking to join a mailbox, with «Aceptar» and «No aceptar».

---

## 5. UI Acceptance Criteria for the Agent (Phase 5)
1. **Zero external runtime dependencies:** The app opened in aeroplane mode must load all its fonts, SVG icons, colours and animations without a single network error in the console.
2. **Accessibility (WCAG 2.2 AA):**
   * Contrast: primary and secondary text `>= 7:1`; any other text `>= 4.5:1`; field borders, rings and selection marks `>= 3:1`.
   * Nothing is cut off, overlaps or forces horizontal scrolling at a width of 320px with text at 200 %.
   * Everything can be done with the keyboard and focus is always visible. No action leaves focus on `body`: on opening, closing, saving or deleting, it goes to the corresponding title or button.
   * A button that is waiting uses `aria-disabled` and does nothing when pressed. With `disabled` it would lose focus.
   * Waits and results are written into a `role="status"` region that is already on the page before its text changes.
   * Errors stay on screen until «Cerrar» (Close) is pressed. Confirmations disappear on their own (`Notices.svelte`).
   * What is selected and what the app proposes are not distinguished by colour alone, and they are visible with the system's forced colours (`forced-colors`).
   * All icon-only buttons have an `aria-label`. If a list repeats a button, each one says which item it belongs to.
3. **Performance:** Smooth transitions at 60 fps using only GPU-composited properties (`transform`, `opacity`), with no heavy animation libraries.
4. **Automated verification:** `pnpm --filter @recetario/ui-shared check` (`svelte-check` + `tsc --noEmit`) with no errors or warnings before closing Phase 5.

---

## 6. Website `cocinametu.es`

1. **Front page `/`. It has a single goal: to get the app installed.** The page follows a single recipe:
   * *«Cuenta tu receta en voz alta y queda escrita»* (Say your recipe out loud and it gets written down), with the install button and `SpokenRecipe.svelte`: what is said and what the app writes, on a checked tablecloth. What is proposed is shown in yellow and underlined, and is explained in text. It can be stopped with «Parar» (Stop) and repeated with «Verlo otra vez» (See it again). It starts when it is visible on screen, and each line is written as it is mentioned. On a phone the order is title, demonstration and install button; all three have to fit on the first screen of 412 × 732, and the complete demonstration on that of 390 × 664. The explanation comes after the button. `web_home_example.rs` checks that the engine writes exactly that.
   * The photo of the notebook, the people (`PeopleDemo.svelte`, which calculates with the engine in Wasm), cooking step by step, sending it and the book. It closes with questions and the install button again.
   * Nothing is advertised that the app does not do. The conditions of dictation are in the questions.

    The button depends on who is visiting (`InstallApp.svelte`):
   * Android: Google Play or, while it is not there, the APK (`/descargas/cocinametu.apk`) with the installation steps.
   * iPhone: App Store. While it is not there, «Usar la versión web» (Use the web version), which says what it lacks, and «Descargar para Android» (Download for Android).
   * Computer: a QR code to open the website on a phone, and «Descargar para Android».

   On Android and on the computer the web version is only in the menu, because it does not allow dictating, taking photos of recipes or preparing the book. On Android, `/app` shows a notice at the top to install the app (`InstallBanner.svelte`).

   The store addresses are in `apps/web-pwa/src/appLinks.ts`. No button is shown for a store without a published listing.
2. **Technical material goes only in `/tecnico`**, at the end of the menu. The front page does not talk about encryption, open source or architecture.
   All public pages carry `/privacidad` and `/aviso-legal` in the footer. The privacy text is also in «Ajustes» (Settings) in the app (`PrivacyText.svelte`) and has to match what the server stores.
3. **Received recipe `/s/{id}#clave`**: who sends it, the recipe, «Cocinar paso a paso» (Cook step by step) and «Guardar la receta» (Save the recipe). At the end, an invitation to get to know the app.
4. **`/m/{box_id}`**: checks the invitation on opening and shows a form for writing a recipe and sending it to the mailbox: name of the sender (optional), dish, people, ingredients, steps and note. At the end it says that the recipe has been sent and lets the person send another one. If the invitation does not work, it explains why and lets the person try again. What was written is not lost if sending fails.
5. **`/app`**: the same `AppShell` as the app, without photo or book. Recipes are saved in the browser unless «Borrarlas de aquí» (Delete them from here) is chosen in Settings. What is saved is not protected: Settings warns against saving them on a computer that other people use. The connection to the phone is not saved: after reloading you have to connect again.

---

## 7. Recipe Dictation (`DictateRecipe.svelte` and `VoiceButton.svelte`, Phase 8)

Designed for older people: only one thing per screen, short sentences and no technical terms. If the phone cannot transcribe locally, none of this appears. It does not appear on the web either.

1. **Entry point:** **«Dictarla»** (Dictate it) is the first way in «Añadir una receta» (Add a recipe), on Home and on the add screen (`AddWay = 'speak'`).
2. **Guided dictation (`DictateRecipe`):**
   * Three screens: *«¿Cómo se llama el plato?»* (What is the dish called?), *«¿Qué lleva y para cuántos es?»* (What goes in it and how many is it for?) and *«¿Cómo se hace?»* (How is it made?). Below, an example.
   * Round microphone button of `9rem`. Press once to start and «Ya está» (Done) to finish; it does not have to be held down.
   * The state is shown with text, colour and a circle that follows the volume of the voice: *«Te escucho…»* (I'm listening…), *«En pausa»* (Paused). It respects `prefers-reduced-motion`.
   * The text appears at `1.4rem` while you speak.
   * A silence of 20 seconds does not end the dictation: it pauses and explains why, *«He dejado de escuchar porque había silencio. Pulsa Seguir hablando.»* (I stopped listening because it was silent. Press Keep talking.), with **«Seguir hablando»** (Keep talking).
   * On finishing, the text, already put in order, can be touched and corrected. Actions: **«Añadir más»** (Add more), **«Borrar y decirlo otra vez»** (Delete and say it again) and **«Siguiente»** (Next). For the name there is only one, **«Decirlo otra vez»** (Say it again), which replaces it, and **«Deshacer»** (Undo) to get the previous one back. The draft keeps only the name that is in the field.
   * On the first screen, *«Prefiero contarla toda seguida»* (I prefer to tell it all in one go) leads to free mode.
3. **Review (*«¿Está bien?»* (Is it right?)):**
   * Name, people, ingredients, steps and tip. Each field is corrected by typing or dictating.
   * *«Nos falta saber»* (We still need to know), on `--color-saffron-soft`, asks for what is missing: name, people, ingredients or steps. Saving requires the name, the ingredients and the steps; the rest can be left unanswered. If one is missing on saving, its field is marked, the app says what to write and focus goes to it. Quantities are proposed by «Te ayudamos a completarla» (We help you complete it) (§8).
   * *«Ver lo que dije»* (See what I said) shows what was said, without putting it in order.
4. **In the fields for writing and correcting a recipe (`VoiceButton`):** a button with a microphone below each one. In the name, what is dictated replaces what was there; in the others, it is added on new lines. **«Deshacer»** (Undo) removes it. Saving is not possible while dictating.
5. **Notices:** microphone permission denied, speech recognition permission denied (only on iOS earlier than 26), language pending download (with a **«Descargar»** (Download) button) and *«Tienes una receta a medias»* (You have a half-finished recipe), with **«Seguir con ella»** (Continue with it) and **«Borrarla y empezar otra»** (Delete it and start another), which asks before deleting. Pending: a button that opens the phone's settings when the permission is missing.

## 8. Help to Complete the Recipe (`RecipeHelp.svelte` and `RecipeFields.svelte`)

It appears above the fields when reviewing a recipe that was dictated, written, pasted, taken from the internet or from a photo, and in «Corregir la receta» (Correct the recipe). If there is nothing to propose, it is not shown; nor is it while dictating.

1. **Title:** *«Te ayudamos a completarla»* (We help you complete it).
2. **Ingredients:** *«Lo que se suele echar para 4 personas. Si tú le echas otra cantidad, cámbiala.»* (What is usually used for 4 people. If you use a different amount, change it.) Each line has a **«Poner»** (Add) button. If there is more than one, **«Ponerlo todo»** (Add everything).
3. **Steps:** *«Faltaba el tiempo o el calor del horno. Esto es lo habitual.»* (The time or the oven heat was missing. This is what is usual.), with the same buttons.
4. **Notices:** sentences that explain what does not add up and what to do. They do not block saving.
5. **«Deshacer lo último»** (Undo the last one) restores the previous text.
6. In a saved recipe, **«Arreglar las mayúsculas y los puntos»** (Fix capitals and full stops) puts the text in order; in a new one it is done automatically.
7. If the number of people or the text is changed, the proposals are calculated again.
