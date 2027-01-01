# Avisos y Licencias de Terceros (`THIRD_PARTY_NOTICES.md`)

Este documento recoge las obras, activos tipográficos y conjuntos de datos de terceros redistribuidos junto con **CocinameTu** (tanto en el repositorio como en los artefactos empaquetados de `apps/web-pwa` y `apps/tauri-app`).

## Tipografías Redistribuidas (SIL Open Font License 1.1)

| Componente | Autor / Titular de Copyright | Licencia | Ruta del texto de licencia |
| :--- | :--- | :--- | :--- |
| **Baloo 2** (`baloo-2-latin.woff2`) | Copyright 2019 The Baloo 2 Project Authors (`github.com/EkType/Baloo2`) | SIL Open Font License 1.1 (OFL-1.1) | [`apps/ui-shared/assets/fonts/OFL-Baloo2.txt`](./apps/ui-shared/assets/fonts/OFL-Baloo2.txt) |
| **Plus Jakarta Sans** (`plus-jakarta-sans-latin.woff2`) | Copyright 2020 The Plus Jakarta Sans Project Authors (`github.com/tokotype/PlusJakartaSans`) | SIL Open Font License 1.1 (OFL-1.1) | [`apps/ui-shared/assets/fonts/OFL-PlusJakartaSans.txt`](./apps/ui-shared/assets/fonts/OFL-PlusJakartaSans.txt) |
| **JetBrains Mono** (`jetbrains-mono-latin.woff2`) | Copyright 2020 The JetBrains Mono Project Authors (`github.com/JetBrains/JetBrainsMono`) | SIL Open Font License 1.1 (OFL-1.1) | [`apps/ui-shared/assets/fonts/OFL-JetBrainsMono.txt`](./apps/ui-shared/assets/fonts/OFL-JetBrainsMono.txt) |
| **Gochi Hand** (`gochi-hand-latin.woff2`) | Copyright 2011 Juan Pablo del Peral (`juandelperal@htfonts.com`) | SIL Open Font License 1.1 (OFL-1.1) | [`apps/ui-shared/assets/fonts/OFL-GochiHand.txt`](./apps/ui-shared/assets/fonts/OFL-GochiHand.txt) |

En la versión web compilada (`apps/web-pwa/dist/`), los cuatro avisos se publican junto a los activos estáticos bajo `/assets/fonts/OFL-Baloo2.txt`, `/assets/fonts/OFL-PlusJakartaSans.txt`, `/assets/fonts/OFL-JetBrainsMono.txt` y `/assets/fonts/OFL-GochiHand.txt`.

## Datos de Composición Nutricional

| Componente | Autor / Fuente | Licencia | Ubicación en el repositorio |
| :--- | :--- | :--- | :--- |
| **USDA FoodData Central** (*SR Legacy & Foundation Foods*) | U.S. Department of Agriculture, Agricultural Research Service (`fdc.nal.usda.gov`) | Dominio Público / CC0 1.0 Universal (`CC0-1.0`) | [`crates/seed-builder/src/catalog_data.rs`](./crates/seed-builder/src/catalog_data.rs), [`assets/nutrition_seed.sqlite`](./assets/nutrition_seed.sqlite) y [`apps/web-pwa/src/generated/catalog_seed.json`](./apps/web-pwa/src/generated/catalog_seed.json) |

Cada entrada de `food_catalog` almacena el identificador de la fuente (`source = "USDA_FDC"`) y el código de referencia (`source_ref`, p. ej. `NDB:04053` o `FDC:2257044`). Las etiquetas de alérgenos de declaración obligatoria siguen las 14 categorías del Anexo II del Reglamento (UE) n.º 1169/2011. Los valores mostrados por ración son orientativos.
