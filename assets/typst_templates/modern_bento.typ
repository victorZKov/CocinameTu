// Plantilla Editorial: Moderna Mercado Fresco (Bento limpio para imprenta)
#let data = json("/book_data.json")
#set document(title: data.title)

#let ink = rgb("#1E1916")
#let muted = rgb("#6B6158")
#let canvas = rgb("#FAF8F5")
#let white-card = rgb("#FFFFFF")
#let border-subtle = rgb("#EFEAE2")
#let tangerine-ink = rgb("#A8400F")
#let tangerine-soft = rgb("#FFF2EB")
#let mint = rgb("#26C485")
#let mint-soft = rgb("#EBF9F3")
#let berry-ink = rgb("#B8214F")
#let saffron-soft = rgb("#FFF9E6")

#set page(
  width: data.page_width_mm * 1mm,
  height: data.page_height_mm * 1mm,
  fill: canvas,
  margin: (
    inside: (data.bleed_mm + data.gutter_mm) * 1mm,
    outside: (data.bleed_mm + data.outer_margin_mm) * 1mm,
    top: (data.bleed_mm + 15.0) * 1mm,
    bottom: (data.bleed_mm + 16.0) * 1mm,
  ),
  footer: context {
    let p = counter(page).get().first()
    if p > 1 [
      #set text(size: 9pt, fill: muted)
      #data.title #h(1fr) *Pág. #p*
    ]
  },
)

#set text(
  font: ("Libertinus Sans", "Libertinus Serif", "New Computer Modern"),
  size: 10pt,
  fill: ink,
  lang: "es",
)
#set par(justify: true, leading: 0.65em)
#show heading: set block(sticky: true)
#show heading: set text(hyphenate: false)
#show heading.where(level: 3): set text(size: 10pt)
#show heading.where(level: 3): set block(above: 10pt, below: 6pt)
#set list(marker: [·], body-indent: 0.35em)
#set enum(numbering: n => [*#n.*], body-indent: 0.35em)

#page(footer: none)[
  #align(center + horizon)[
    #block(
      width: 90%,
      inset: 20pt,
      radius: 14pt,
      fill: white-card,
      stroke: 1pt + border-subtle,
    )[
      #box(inset: (x: 8pt, y: 3pt), radius: 99pt, fill: tangerine-soft)[
        #text(size: 9pt, weight: "bold", fill: tangerine-ink)[RECETAS DE LA FAMILIA]
      ]
      #v(10pt)
      #par(justify: false, text(size: 23pt, weight: "bold", hyphenate: false)[#data.title])
      #if data.subtitle != none [
        #v(5pt)
        #text(size: 11.5pt, fill: muted)[#data.subtitle]
      ]
      #if data.dedication != none [
        #v(12pt)
        #block(inset: 10pt, radius: 10pt, fill: saffron-soft)[
          #text(size: 10pt, style: "italic")[#data.dedication]
        ]
      ]
    ]
  ]
]

#page[
  #text(size: 17pt, weight: "bold")[Contenido del Libro]
  #v(8pt)
  #outline(title: none, indent: 1em, depth: 2)
]

#for chapter in data.chapters [
  #pagebreak(weak: true)
  #block(
    width: 100%,
    inset: 11pt,
    radius: 10pt,
    fill: mint-soft,
    breakable: false,
  )[
    = #chapter.title
    #if chapter.subtitle != none [
      #text(size: 9pt, fill: muted)[#chapter.subtitle]
    ]
  ]
  #v(8pt)

  #for recipe in chapter.recipes [
    #block(
      width: 100%,
      inset: 10pt,
      radius: 10pt,
      fill: white-card,
      stroke: 0.7pt + border-subtle,
    )[
      #block(breakable: false, sticky: true)[
        #heading(level: 2)[#recipe.title] #label("rec-" + str(recipe.number))
        #v(2pt)
        #box(inset: (x: 6pt, y: 2pt), radius: 99pt, fill: tangerine-soft)[
          #text(size: 10pt, weight: "bold", fill: tangerine-ink)[#if recipe.total_minutes > 0 [#recipe.total_minutes min · ]Para #recipe.servings_base #if recipe.servings_base == 1 [persona] else [personas]]
        ]
        #h(4pt)
        #box(inset: (x: 6pt, y: 2pt), radius: 99pt, fill: mint-soft)[
          #text(size: 10pt, weight: "bold", fill: ink)[#recipe.category_es]
        ]
        #if recipe.author_note != none [
          #v(5pt)
          #block(width: 100%, inset: 7pt, radius: 7pt, fill: saffron-soft)[
            *El truco de casa:* #recipe.author_note
          ]
        ]
      ]
      #heading(level: 3, outlined: false)[#text(fill: berry-ink)[Ingredientes:]]
      #list(..recipe.ingredients.map(ing => [#ing]))
      #heading(level: 3, outlined: false)[Preparación:]
      #enum(
        ..recipe.steps.map(step => enum.item(step.number)[
          #step.instruction
          #if step.badge != none [ *(#step.badge)* ]
        ]),
      )
    ]
    #v(8pt)
  ]
]

#pagebreak(weak: true)
= Índice por Ingrediente
#v(6pt)
#columns(2, gutter: 12pt)[
  #set text(size: 9pt)
  #for entry in data.ingredient_index [
    #block(breakable: false, spacing: 4pt)[
      *#entry.ingredient:*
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
