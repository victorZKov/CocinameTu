-- Migración V2: Índice vectorial local FLOAT[256] (layout binario IEEE-754 LE compatible con sqlite-vec vec_f32)

CREATE TABLE IF NOT EXISTS recipes_vec (
    recipe_id TEXT PRIMARY KEY REFERENCES recipes(id) ON DELETE CASCADE,
    embedding BLOB NOT NULL
);
