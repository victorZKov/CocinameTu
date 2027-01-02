// Plantilla Editorial: Clásica Familiar (Sangrado 3 mm + Gutter dinámico + Índice por ingrediente)
#let data = json("/book_data.json")
#set document(title: data.title)

#let ink = rgb("#1E1916")
#let muted = rgb("#6B6158")
#let paper = rgb("#FAF8F5")
#let card-bg = rgb("#FFFDF9")
#let border-warm = rgb("#E6DFD5")
#let accent = rgb("#D95D2E")
#let saffron-bg = rgb("#FFF9E6")
#let saffron-stroke = rgb("#FFB800")
#let mint-ink = rgb("#1B8A5B")

#set page(
  width: data.page_width_mm * 1mm,
  height: data.page_height_mm * 1mm,
  fill: paper,
  margin: (
    inside: (data.bleed_mm + data.gutter_mm) * 1mm,
    outside: (data.bleed_mm + data.outer_margin_mm) * 1mm,
    top: (data.bleed_mm + 16.0) * 1mm,
    bottom: (data.bleed_mm + 18.0) * 1mm,
  ),
  header: context {
    if counter(page).get().first() > 2 [
      #set text(size: 8pt, fill: muted, style: "italic")
      #data.title
      #h(1fr)
      Recetario Familiar
      #v(2pt)
      #line(length: 100%, stroke: 0.4pt + border-warm)
    ]
  },
  footer: context {
    let p = counter(page).get().first()
    if p > 1 [
      #set text(size: 8.5pt, fill: muted)
      #line(length: 100%, stroke: 0.4pt + border-warm)
      #v(3pt)
      #if calc.odd(p) [
        Edición impresa en dispositivo · Sangrado #data.bleed_mm mm
        #h(1fr)
        *#p*
      ] else [
        *#p*
        #h(1fr)
        #data.binding_label
      ]
    ]
  },
)

#set text(
  font: ("Libertinus Serif", "Linux Libertine", "New Computer Modern"),
  size: 10.2pt,
  fill: ink,
  lang: "es",
)
#set par(justify: true, leading: 0.68em)
#show heading: set block(sticky: true)

// 1. PORTADILLA Y DEDICATORIA FAMILIAR
#page(header: none, footer: none)[
  #align(center + horizon)[
    #block(
      width: 88%,
      inset: 18pt,
      stroke: 0.8pt + border-warm,
      radius: 8pt,
      fill: card-bg,
    )[
      #text(size: 9pt, tracking: 1.5pt, fill: accent, weight: "bold")[EDICIÓN FAMILIAR DE IMPRENTA]
      #v(10pt)
      #text(size: 24pt, weight: "bold", fill: ink)[#data.title]
      #if data.subtitle != none [
        #v(6pt)
        #text(size: 12.5pt, style: "italic", fill: muted)[#data.subtitle]
      ]
      #v(14pt)
      #line(length: 45%, stroke: 0.8pt + accent)
      #if data.dedication != none [
        #v(14pt)
        #text(size: 10.5pt, style: "italic", fill: ink)[«#data.dedication»]
      ]
      #v(18pt)
      #text(size: 8.5pt, fill: muted)[
        #data.total_recipes recetas · #data.binding_label · Formato #data.trim_label
      ]
    ]
  ]
]

// 2. TABLA DE CONTENIDOS GENERAL
#page[
  #text(size: 18pt, weight: "bold", fill: ink)[Índice General]
  #v(4pt)
  #text(size: 9.5pt, fill: muted)[Capítulos curados y numeración automática de imprenta]
  #v(10pt)
  #outline(title: none, indent: 1.2em, depth: 2)
]

// 3. CAPÍTULOS Y FICHAS DE RECETAS
#for chapter in data.chapters [
  #pagebreak(weak: true)
  #block(
    width: 100%,
    inset: (y: 10pt, x: 12pt),
    fill: card-bg,
    stroke: (left: 3pt + accent),
    breakable: false,
  )[
    = #chapter.title
    #if chapter.subtitle != none [
      #v(2pt)
      #text(size: 9.5pt, style: "italic", fill: muted)[#chapter.subtitle]
    ]
  ]
  #v(8pt)

  #for recipe in chapter.recipes [
    #block(breakable: false)[
      == #recipe.title #label("rec-" + str(recipe.number))
      #v(2pt)
      #text(size: 8.8pt, fill: muted)[
        *Raciones:* #recipe.servings_base #if recipe.total_minutes > 0 [· *Tiempo total:* #recipe.total_minutes min ]· *Dificultad:* #recipe.difficulty_es · *Categoría:* #recipe.category_es
      ]
      #v(4pt)

      #if recipe.author_note != none [
        #block(
          width: 100%,
          inset: 8pt,
          radius: 5pt,
          fill: saffron-bg,
          stroke: 0.6pt + saffron-stroke,
        )[
          #text(size: 9.2pt, weight: "bold", fill: ink)[El truco de casa: ]
          #text(size: 9.2pt, style: "italic", fill: ink)[#recipe.author_note]
        ]
        #v(5pt)
      ]

      #if recipe.photo_path != none and recipe.photo_layout == "full_bleed_hero" [
        #block(width: 100%, radius: 6pt, clip: true)[
          #image(recipe.photo_path, width: 100%, height: 48mm, fit: "cover", alt: "Foto de " + recipe.title)
        ]
        #v(5pt)
      ] else if recipe.photo_layout == "safe_compact_frame" [
        #block(
          width: 100%,
          inset: 6pt,
          radius: 5pt,
          fill: card-bg,
          stroke: 0.5pt + border-warm,
        )[
          #grid(
            columns: if recipe.photo_path != none { (42mm, 1fr) } else { (1fr,) },
            gutter: 8pt,
            ..if recipe.photo_path != none {
              (image(recipe.photo_path, width: 42mm, height: 30mm, fit: "cover", alt: "Foto de " + recipe.title),)
            } else { () },
            align(horizon)[
              #text(size: 8.5pt, fill: mint-ink, weight: "bold")[Maquetación segura anti-pixelado]
              #linebreak()
              #text(size: 8pt, fill: muted)[Recuerdo fotográfico adaptado automáticamente al tamaño físico óptimo para conservar nitidez en papel.]
            ],
          )
        ]
        #v(5pt)
      ]
    ]

    #grid(
      columns: (38%, 62%),
      gutter: 11pt,
      block(
        width: 100%,
        inset: 8pt,
        radius: 6pt,
        fill: card-bg,
        stroke: 0.5pt + border-warm,
      )[
        #text(size: 9.5pt, weight: "bold", fill: accent)[Ingredientes]
        #v(4pt)
        #set text(size: 8.8pt)
        #for ing in recipe.ingredients [
          • #ing #linebreak()
        ]
      ],
      block(width: 100%)[
        #text(size: 9.5pt, weight: "bold", fill: ink)[Preparación paso a paso]
        #v(4pt)
        #for step in recipe.steps [
          #block(spacing: 5pt)[
            *#step.number.* #step.instruction
            #if step.badge != none [
              #h(4pt)
              #box(
                inset: (x: 4pt, y: 1.5pt),
                radius: 3pt,
                fill: saffron-bg,
                stroke: 0.4pt + saffron-stroke,
              )[#text(size: 7.5pt, weight: "bold")[#step.badge]]
            ]
          ]
        ]
      ],
    )
    #v(10pt)
    #line(length: 100%, stroke: 0.4pt + border-warm)
    #v(8pt)
  ]
]

// 4. ÍNDICE ALFABÉTICO POR INGREDIENTE
#pagebreak(weak: true)
#block(breakable: false)[
  = Índice Alfabético por Ingrediente
  #v(3pt)
  #text(size: 9pt, fill: muted)[
    Localiza rápidamente qué platos familiares preparar según lo que tengas en la despensa.
  ]
  #v(8pt)
]

#columns(2, gutter: 14pt)[
  #set text(size: 8.6pt)
  #for entry in data.ingredient_index [
    #block(breakable: false, spacing: 5pt)[
      *#entry.ingredient* #h(3pt)
      #for (idx, r) in entry.recipes.enumerate() [
        #if idx > 0 [, ]
        #context {
          let targets = query(label("rec-" + str(r.number)))
          if targets.len() > 0 {
            let loc = targets.first().location()
            link(loc)[#r.title (pág. #loc.page())]
          } else {
            [#r.title]
          }
        }
      ]
    ]
  ]
]
