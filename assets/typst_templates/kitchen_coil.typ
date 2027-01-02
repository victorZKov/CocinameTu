// Plantilla Editorial: Espiral de Cocina (Alta legibilidad en encimera + Gutter ampliado para perforado)
#let data = json("/book_data.json")
#set document(title: data.title)

#let ink = rgb("#1E1916")
#let muted = rgb("#6B6158")
#let paper = rgb("#FAF8F5")
#let tangerine = rgb("#FF6B35")
#let tangerine-ink = rgb("#A8400F")
#let saffron-soft = rgb("#FFF9E6")
#let border-warm = rgb("#E6DFD5")

#set page(
  width: data.page_width_mm * 1mm,
  height: data.page_height_mm * 1mm,
  fill: paper,
  margin: (
    inside: (data.bleed_mm + data.gutter_mm) * 1mm,
    outside: (data.bleed_mm + data.outer_margin_mm) * 1mm,
    top: (data.bleed_mm + 15.0) * 1mm,
    bottom: (data.bleed_mm + 16.0) * 1mm,
  ),
  footer: context {
    let p = counter(page).get().first()
    if p > 1 [
      #set text(size: 9pt, weight: "bold", fill: muted)
      #data.title #h(1fr) Pág. #p
    ]
  },
)

#set text(
  font: ("Libertinus Serif", "New Computer Modern"),
  size: 11pt,
  fill: ink,
  lang: "es",
)
#set par(justify: false, leading: 0.72em)
#show heading: set block(sticky: true)
#show heading: set text(hyphenate: false)
#show heading.where(level: 3): set text(size: 11pt)
#show heading.where(level: 3): set block(above: 12pt, below: 7pt)
#set list(marker: [•], body-indent: 0.35em)
#set enum(numbering: n => [*#n.*], body-indent: 0.35em)

#page(footer: none)[
  #align(left + horizon)[
    #text(size: 10pt, weight: "bold", fill: tangerine-ink)[CUADERNO DE COCINA]
    #v(8pt)
    #text(size: 25pt, weight: "bold", hyphenate: false)[#data.title]
    #if data.subtitle != none [
      #v(6pt)
      #text(size: 12pt, fill: muted)[#data.subtitle]
    ]
    #if data.dedication != none [
      #v(12pt)
      #text(size: 11pt, style: "italic")[#data.dedication]
    ]
  ]
]

#page[
  #text(size: 18pt, weight: "bold")[Índice Rápido]
  #v(8pt)
  #outline(title: none, indent: 1em, depth: 2)
]

#for chapter in data.chapters [
  #pagebreak(weak: true)
  = #chapter.title
  #line(length: 100%, stroke: 1.2pt + tangerine)
  #v(6pt)

  #for recipe in chapter.recipes [
    #block(breakable: false, sticky: true)[
      #heading(level: 2)[#recipe.title] #label("rec-" + str(recipe.number))
      #text(size: 10pt, fill: muted)[Para #recipe.servings_base #if recipe.servings_base == 1 [persona] else [personas]#if recipe.total_minutes > 0 [ · #recipe.total_minutes min]]
      #if recipe.author_note != none [
        #v(4pt)
        #block(width: 100%, inset: 8pt, radius: 6pt, fill: saffron-soft)[
          *Truco familiar:* #recipe.author_note
        ]
      ]
    ]
    #heading(level: 3, outlined: false)[Ingredientes:]
    #list(..recipe.ingredients.map(ing => [#ing]))
    #heading(level: 3, outlined: false)[Pasos:]
    #enum(
      ..recipe.steps.map(step => enum.item(step.number)[
        #step.instruction #if step.badge != none [[#step.badge]]
      ]),
    )
    #v(10pt)
    #line(length: 100%, stroke: 0.5pt + border-warm)
    #v(8pt)
  ]
]

#pagebreak(weak: true)
= Índice por Ingrediente
#v(6pt)
#for entry in data.ingredient_index [
  #block(breakable: false, spacing: 5pt)[
    *#entry.ingredient* →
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
