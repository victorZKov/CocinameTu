-- Migración V4: borrador del dictado de recetas por voz (SPEC.md §6.6, punto 7)

-- Tramos de texto ya transcritos de la receta que se está dictando. Solo hay un borrador a la vez:
-- la tabla se vacía al guardar la receta o al descartar el dictado. No se guarda audio.
CREATE TABLE IF NOT EXISTS dictation_draft_segments (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,    -- Orden en que se dijo
    locale TEXT NOT NULL,                     -- 'es-ES'
    section TEXT NOT NULL,                    -- 'title', 'ingredients', 'steps', 'free'
    text TEXT NOT NULL,
    confidence REAL,                          -- Entre 0 y 1; NULL si el motor no la devuelve
    created_at INTEGER NOT NULL
);
