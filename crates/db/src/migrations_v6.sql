-- Migración V6: recetas en conflicto llegadas de un ordenador y todavía sin decidir.

-- Se guardan porque el servidor no las vuelve a entregar una vez que avanza `last_pulled_seq`.
CREATE TABLE IF NOT EXISTS sync_conflicts (
    id TEXT PRIMARY KEY,               -- Cambia cuando llega otra versión de la receta
    channel_id TEXT NOT NULL,
    recipe_id TEXT NOT NULL,
    device_label TEXT NOT NULL,
    recipe_json TEXT NOT NULL,
    cover_webp BLOB,
    received_at INTEGER NOT NULL,
    UNIQUE (channel_id, recipe_id)
);
