//! Recetas escritas o corregidas a mano, campo a campo. La interfaz solo enseña y recoge los campos;
//! pasar de campos a receta y de receta a campos se hace aquí.

use recetario_domain::RecipeDocV1;
use recetario_nutrition::FoodCatalogIndex;
use serde::{Deserialize, Serialize};

use crate::{parse_ocr_recipe, HeuristicNlpError};

/// Los campos que rellena una persona. Ingredientes y pasos van uno por línea.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrittenRecipe {
    pub title: String,
    pub servings: u8,
    pub ingredients: String,
    pub steps: String,
    #[serde(default)]
    pub note: String,
}

/// Casilla sin la que no se puede guardar una receta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WrittenField {
    Title,
    Ingredients,
    Steps,
}

impl WrittenRecipe {
    /// Casillas obligatorias que están en blanco, en el orden en que se enseñan.
    #[must_use]
    pub fn blank_fields(&self) -> Vec<WrittenField> {
        [
            (WrittenField::Title, &self.title),
            (WrittenField::Ingredients, &self.ingredients),
            (WrittenField::Steps, &self.steps),
        ]
        .into_iter()
        .filter(|(_, text)| text.trim().is_empty())
        .map(|(field, _)| field)
        .collect()
    }

    /// Campos con los que se vuelve a abrir una receta guardada para corregirla.
    #[must_use]
    pub fn from_doc(doc: &RecipeDocV1) -> Self {
        let join = |lines: Vec<&str>| lines.join("\n");
        Self {
            title: doc.title.clone(),
            servings: doc.servings_base,
            ingredients: join(
                doc.ingredients
                    .iter()
                    .map(|item| item.display_text.trim())
                    .collect(),
            ),
            steps: join(
                doc.steps
                    .iter()
                    .map(|step| step.instruction.trim())
                    .collect(),
            ),
            note: doc.author_note.clone().unwrap_or_default(),
        }
    }

    fn to_recipe_text(&self) -> String {
        let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut out = format!(
            "{} ({} personas)\n",
            one_line(&self.title),
            self.servings.max(1)
        );
        out.push_str("Ingredientes:\n");
        for line in content_lines(&self.ingredients) {
            out.push_str("- ");
            out.push_str(&one_line(line));
            out.push('\n');
        }
        out.push_str("Preparación:\n");
        for (index, line) in content_lines(&self.steps).enumerate() {
            out.push_str(&format!("{}. {}\n", index + 1, one_line(line)));
        }
        out
    }
}

fn content_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|line| !line.is_empty())
}

/// Convierte los campos en receta. Con `previous`, corrige esa receta: conserva su identidad, su tipo de
/// plato y, si los pasos no han cambiado, también sus tiempos.
pub fn build_written_recipe(
    fields: &WrittenRecipe,
    previous: Option<&RecipeDocV1>,
    catalog: &FoodCatalogIndex,
) -> Result<RecipeDocV1, HeuristicNlpError> {
    let mut doc = parse_ocr_recipe(&fields.to_recipe_text(), catalog)?;
    let title = fields
        .title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if !title.is_empty() {
        doc.title = title;
    }
    doc.servings_base = fields.servings.max(1);
    let note = fields.note.trim();
    doc.author_note = (!note.is_empty()).then(|| note.to_string());

    if let Some(old) = previous {
        doc.id.clone_from(&old.id);
        doc.category = old.category;
        if WrittenRecipe::from_doc(old).steps.trim() == fields.steps.trim() {
            doc.prep_minutes = old.prep_minutes;
            doc.cook_minutes = old.cook_minutes;
            doc.difficulty = old.difficulty;
            doc.steps.clone_from(&old.steps);
        }
    }
    doc.validate()?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use seed_builder::default_food_catalog;

    fn sample() -> WrittenRecipe {
        WrittenRecipe {
            title: "Lentejas de mamá".to_string(),
            servings: 6,
            ingredients: "300 g de lentejas\n\n2 zanahorias\n1 cucharadita de pimentón".to_string(),
            steps: "Picar las zanahorias.\nCocer todo 40 minutos a fuego suave.".to_string(),
            note: "El pimentón, fuera del fuego".to_string(),
        }
    }

    #[test]
    fn written_fields_become_a_recipe_and_come_back() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let doc = build_written_recipe(&sample(), None, &catalog).expect("receta");
        assert_eq!(doc.title, "Lentejas de mamá");
        assert_eq!(doc.servings_base, 6);
        assert_eq!(doc.ingredients.len(), 3);
        assert_eq!(doc.steps.len(), 2);
        assert_eq!(
            doc.author_note.as_deref(),
            Some("El pimentón, fuera del fuego")
        );

        let fields = WrittenRecipe::from_doc(&doc);
        assert_eq!(fields.title, "Lentejas de mamá");
        assert_eq!(fields.steps.lines().count(), 2);
    }

    #[test]
    fn correcting_keeps_the_same_recipe_and_its_times() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let mut old = build_written_recipe(&sample(), None, &catalog).expect("receta");
        old.prep_minutes = 17;
        let mut fields = WrittenRecipe::from_doc(&old);
        fields.title = "Lentejas de la abuela".to_string();
        fields.ingredients.push_str("\n1 hoja de laurel");

        let fixed = build_written_recipe(&fields, Some(&old), &catalog).expect("corregida");
        assert_eq!(fixed.id, old.id);
        assert_eq!(fixed.title, "Lentejas de la abuela");
        assert_eq!(fixed.ingredients.len(), old.ingredients.len() + 1);
        assert_eq!(fixed.prep_minutes, 17);
        assert_eq!(fixed.steps, old.steps);
    }

    #[test]
    fn a_recipe_without_content_is_rejected() {
        let catalog = FoodCatalogIndex::new(default_food_catalog());
        let mut fields = sample();
        fields.ingredients.clear();
        fields.steps.clear();
        assert!(build_written_recipe(&fields, None, &catalog).is_err());
    }
}
