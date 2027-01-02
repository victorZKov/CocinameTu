# Third-Party Notices and Licences (`THIRD_PARTY_NOTICES.md`)

> English translation of [`THIRD_PARTY_NOTICES.md`](./THIRD_PARTY_NOTICES.md). If they differ, the Spanish version applies.

This document lists the third-party works, fonts and datasets redistributed with **CocinameTu** (both in the repository and in the packaged artefacts of `apps/web-pwa` and `apps/tauri-app`).

## Redistributed Fonts (SIL Open Font License 1.1)

| Component | Author / Copyright Holder | Licence | Path of the licence text |
| :--- | :--- | :--- | :--- |
| **Baloo 2** (`baloo-2-latin.woff2`) | Copyright 2019 The Baloo 2 Project Authors (`github.com/EkType/Baloo2`) | SIL Open Font License 1.1 (OFL-1.1) | [`apps/ui-shared/assets/fonts/OFL-Baloo2.txt`](./apps/ui-shared/assets/fonts/OFL-Baloo2.txt) |
| **Plus Jakarta Sans** (`plus-jakarta-sans-latin.woff2`) | Copyright 2020 The Plus Jakarta Sans Project Authors (`github.com/tokotype/PlusJakartaSans`) | SIL Open Font License 1.1 (OFL-1.1) | [`apps/ui-shared/assets/fonts/OFL-PlusJakartaSans.txt`](./apps/ui-shared/assets/fonts/OFL-PlusJakartaSans.txt) |
| **JetBrains Mono** (`jetbrains-mono-latin.woff2`) | Copyright 2020 The JetBrains Mono Project Authors (`github.com/JetBrains/JetBrainsMono`) | SIL Open Font License 1.1 (OFL-1.1) | [`apps/ui-shared/assets/fonts/OFL-JetBrainsMono.txt`](./apps/ui-shared/assets/fonts/OFL-JetBrainsMono.txt) |
| **Gochi Hand** (`gochi-hand-latin.woff2`) | Copyright 2011 Juan Pablo del Peral (`juandelperal@htfonts.com`) | SIL Open Font License 1.1 (OFL-1.1) | [`apps/ui-shared/assets/fonts/OFL-GochiHand.txt`](./apps/ui-shared/assets/fonts/OFL-GochiHand.txt) |

In the compiled web version (`apps/web-pwa/dist/`), the four notices are published with the static assets at `/assets/fonts/OFL-Baloo2.txt`, `/assets/fonts/OFL-PlusJakartaSans.txt`, `/assets/fonts/OFL-JetBrainsMono.txt` and `/assets/fonts/OFL-GochiHand.txt`.

## Nutritional Composition Data

| Component | Author / Source | Licence | Location in the repository |
| :--- | :--- | :--- | :--- |
| **USDA FoodData Central** (*SR Legacy & Foundation Foods*) | U.S. Department of Agriculture, Agricultural Research Service (`fdc.nal.usda.gov`) | Public Domain / CC0 1.0 Universal (`CC0-1.0`) | [`crates/seed-builder/src/catalog_data.rs`](./crates/seed-builder/src/catalog_data.rs), [`assets/nutrition_seed.sqlite`](./assets/nutrition_seed.sqlite) and [`apps/web-pwa/src/generated/catalog_seed.json`](./apps/web-pwa/src/generated/catalog_seed.json) |

Each entry in `food_catalog` stores the source identifier (`source = "USDA_FDC"`) and the reference code (`source_ref`, e.g. `NDB:04053` or `FDC:2257044`). The labels for allergens that must be declared follow the 14 categories in Annex II of Regulation (EU) No 1169/2011. The values shown per serving are approximate.
