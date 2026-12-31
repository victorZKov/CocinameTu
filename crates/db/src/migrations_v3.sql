-- Migración V3: compartición familiar (SHARING_SPEC.md §3 y §5)

-- Atribución de quien compartió la receta (insignia "De: Abuela Lola").
ALTER TABLE recipes ADD COLUMN shared_by TEXT;
-- Receta local de la que esta es una "variante familiar" recibida por compartición.
ALTER TABLE recipes ADD COLUMN variant_of_recipe_id TEXT;

CREATE INDEX IF NOT EXISTS idx_recipes_slug ON recipes(slug) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_recipes_variant_of ON recipes(variant_of_recipe_id) WHERE deleted_at IS NULL;

-- Copia previa de una receta sustituida al elegir "Actualizar mi receta" en una importación.
CREATE TABLE IF NOT EXISTS recipe_history (
    id TEXT PRIMARY KEY,
    recipe_id TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    raw_json TEXT NOT NULL,                   -- RecipeDocV1 completo de la versión sustituida
    shared_by TEXT,                           -- Atribución que tenía la versión sustituida
    reason TEXT NOT NULL,                     -- 'import_update'
    replaced_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_recipe_history_recipe ON recipe_history(recipe_id, replaced_at DESC);

-- Enlaces web cifrados creados en este dispositivo (Canal A). El secreto de borrado solo vive aquí:
-- el servidor guarda únicamente BLAKE3(delete_secret).
CREATE TABLE IF NOT EXISTS share_links (
    share_id TEXT PRIMARY KEY,
    relay_base_url TEXT NOT NULL,
    share_url TEXT NOT NULL,                  -- https://cocinametu.es/s/{id}#{key}
    recipe_ids_json TEXT NOT NULL,            -- JSON array con los id de receta incluidos
    bundle_title TEXT,
    shared_by TEXT,
    public_hint_title TEXT,                   -- Título enviado en claro para la vista previa, si el emisor lo activó
    delete_secret_b64 TEXT NOT NULL,
    byte_length INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_share_links_expires ON share_links(expires_at);
