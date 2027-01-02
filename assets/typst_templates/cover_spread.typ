// Plantilla de Cubierta Desplegada (Contraportada + Lomo Dinámico + Portada + Sangrado 3 mm)
#let cover = json("/cover_data.json")
#set document(title: cover.title + " (tapa)")

#let ink = rgb("#1E1916")
#let muted = rgb("#6B6158")
#let cream = rgb("#FAF8F5")
#let card = rgb("#FFFDF9")
#let tangerine = rgb("#FF6B35")
#let berry = rgb("#E83F6F")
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
        #text(size: 8.5pt, weight: "bold")[RECETARIO FAMILIAR SOBERANO]
      ]
      #v(10mm)
      #text(size: 13pt, weight: "bold")[La memoria gastronómica de nuestra mesa]
      #v(4mm)
      #set par(justify: true, leading: 0.72em)
      #text(size: 10pt, fill: muted)[
        Este volumen reúne *#cover.total_recipes recetas familiares* organizadas en *#cover.chapter_count capítulos*, maquetadas y verificadas directamente en el dispositivo sin enviar nuestros manuscritos ni fotografías a ningún servicio de inteligencia artificial en la nube.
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
    #align(bottom + left)[
      #line(length: 100%, stroke: 0.5pt + border-warm)
      #v(3mm)
      #text(size: 8pt, fill: muted)[
        #cover.interior_pages páginas interiores · Papel #cover.paper_ppi PPI · Lomo exacto #cover.spine_label_mm mm · Sangrado #cover.bleed_mm mm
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
          #text(size: 8.5pt, weight: "bold", fill: rgb("#FFFFFF"))[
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
      #align(center + top)[
        #box(inset: (x: 9pt, y: 4pt), radius: 99pt, fill: saffron-soft)[
          #text(size: 8.5pt, weight: "bold", fill: berry)[#cover.binding_label]
        ]
      ]
      #align(center + horizon)[
        #text(size: 26pt, weight: "bold", fill: ink)[#cover.title]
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
        #text(size: 8.5pt, fill: muted)[CocinameTu · Edición Familiar]
      ]
    ]
  ],
)
