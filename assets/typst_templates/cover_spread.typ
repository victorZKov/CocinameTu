// Plantilla de Cubierta Desplegada (Contraportada + Lomo Dinámico + Portada + Sangrado 3 mm)
#let cover = json("/cover_data.json")
#set document(title: cover.title + " (tapa)")

#let ink = rgb("#1E1916")
#let muted = rgb("#6B6158")
#let cream = rgb("#FAF8F5")
#let card = rgb("#FFFDF9")
#let tangerine = rgb("#FF6B35")
#let mint-soft = rgb("#EBF9F3")
#let saffron-soft = rgb("#FFF9E6")
#let border-warm = rgb("#E6DFD5")

#set page(
  width: cover.spread_width_mm * 1mm,
  height: cover.spread_height_mm * 1mm,
  margin: cover.bleed_mm * 1mm,
  fill: cream,
)

#set text(
  font: ("Libertinus Serif", "New Computer Modern"),
  fill: ink,
  lang: "es",
)

#grid(
  columns: (
    cover.trim_width_mm * 1mm,
    cover.spine_width_mm * 1mm,
    cover.trim_width_mm * 1mm,
  ),
  rows: (cover.trim_height_mm * 1mm,),
  gutter: 0mm,

  // 1. CONTRAPORTADA (IZQUIERDA)
  block(
    width: 100%,
    height: 100%,
    inset: 16mm,
    fill: cream,
  )[
    #align(top + left)[
      #box(inset: (x: 8pt, y: 4pt), radius: 99pt, fill: mint-soft)[
        #text(size: 9pt, weight: "bold")[RECETAS DE LA FAMILIA]
      ]
      #v(10mm)
      #text(size: 13pt, weight: "bold", hyphenate: false)[Las recetas de nuestra mesa]
      #v(4mm)
      #set par(justify: true, leading: 0.72em)
      #text(size: 10pt, fill: muted)[
        Aquí están las recetas de casa, reunidas para volver a hacerlas cuando apetezca.
      ]
      #if cover.dedication != none [
        #v(8mm)
        #block(
          width: 100%,
          inset: 10pt,
          radius: 8pt,
          fill: saffron-soft,
          stroke: 0.6pt + border-warm,
        )[
          #text(size: 9.5pt, style: "italic")[«#cover.dedication»]
        ]
      ]
    ]
  ],

  // 2. LOMO DINÁMICO (CENTRO)
  block(
    width: 100%,
    height: 100%,
    fill: tangerine,
    inset: 1mm,
  )[
    #if cover.spine_width_mm >= 4.5 [
      #align(center + horizon)[
        #rotate(90deg, reflow: true)[
          #text(size: 9pt, weight: "bold", fill: ink, hyphenate: false)[
            #cover.title
          ]
        ]
      ]
    ]
  ],

  // 3. PORTADA (DERECHA)
  block(
    width: 100%,
    height: 100%,
    inset: 16mm,
    fill: card,
  )[
    #block(
      width: 100%,
      height: 100%,
      inset: 12mm,
      radius: 10pt,
      stroke: 1.1pt + border-warm,
      fill: cream,
    )[
      #align(center + horizon)[
        #text(size: 26pt, weight: "bold", fill: ink, hyphenate: false)[#cover.title]
        #if cover.subtitle != none [
          #v(5mm)
          #text(size: 12.5pt, style: "italic", fill: muted)[#cover.subtitle]
        ]
        #v(8mm)
        #line(length: 42%, stroke: 1.5pt + tangerine)
        #v(6mm)
        #text(size: 10pt, fill: ink)[#cover.total_recipes recetas de casa]
      ]
      #align(center + bottom)[
        #text(size: 9pt, fill: muted)[CocinameTu · Edición Familiar]
      ]
    ]
  ],
)
