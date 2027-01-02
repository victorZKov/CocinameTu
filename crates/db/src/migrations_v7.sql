-- Migración V7: buzones compartidos (BUZONES_SPEC.md §3)

CREATE TABLE IF NOT EXISTS spaces (
    space_id TEXT PRIMARY KEY,
    relay_base_url TEXT NOT NULL,
    identity_b64 TEXT NOT NULL,               -- Claves privadas de esta persona en este buzón; vacío si ya no está
    keys_json TEXT NOT NULL DEFAULT '{}',     -- Claves de época
    state_json TEXT,                          -- SpaceState; su `seq` es el cursor de los apuntes
    name TEXT NOT NULL,
    my_name TEXT NOT NULL,
    color INTEGER NOT NULL,                   -- 0 a 5
    status TEXT NOT NULL,                     -- 'waiting', 'active', 'rejected', 'left', 'removed', 'closed'
    admin INTEGER NOT NULL DEFAULT 0,
    muted INTEGER NOT NULL DEFAULT 0,
    caught_up INTEGER NOT NULL DEFAULT 0,     -- 1: ya se conoce lo que había al entrar; lo siguiente genera avisos
    recipes_cursor INTEGER NOT NULL DEFAULT 0,
    invite_secret_b64 TEXT,                   -- Enlace con el que se ha pedido entrar, mientras se espera
    genesis_hash_b64 TEXT,                    -- Huella del primer apunte que anunciaba la invitación
    unsent_genesis_json TEXT,                 -- Primer apunte de un buzón que el servidor no ha confirmado
    requests_json TEXT NOT NULL DEFAULT '[]', -- Peticiones de entrada sin contestar
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS space_recipes (
    space_id TEXT NOT NULL REFERENCES spaces(space_id) ON DELETE CASCADE,
    space_recipe_id TEXT NOT NULL,
    recipe_id TEXT REFERENCES recipes(id) ON DELETE SET NULL, -- NULL: retirada o todavía sin descargar
    mine INTEGER NOT NULL,                    -- 1: la puso esta persona
    detached INTEGER NOT NULL DEFAULT 0,      -- 1: es mía, pero la he borrado de mis recetas y sigue en el buzón
    author_name TEXT NOT NULL,
    header_json TEXT,                         -- Cabecera firmada que tiene el servidor; NULL si aún no la tiene
    content TEXT NOT NULL DEFAULT 'stored',   -- 'stored', 'missing' (falta descargar), 'unreadable'
    announce INTEGER NOT NULL DEFAULT 0,      -- 1: avisar cuando se descargue
    pending TEXT,                             -- 'put' o 'retire' si hay un cambio sin enviar
    revision INTEGER NOT NULL DEFAULT 1,      -- Cambia con cada cambio local
    inflight_json TEXT,                       -- Última cabecera enviada, por si se pierde la respuesta
    inflight_revision INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (space_id, space_recipe_id)
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_space_recipes_recipe
    ON space_recipes(recipe_id, space_id) WHERE recipe_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS space_notices (
    id TEXT PRIMARY KEY,
    space_id TEXT NOT NULL REFERENCES spaces(space_id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    person TEXT,
    member_id TEXT,
    recipe_id TEXT,
    count INTEGER NOT NULL DEFAULT 1,
    at INTEGER NOT NULL,
    seen INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_space_notices_space ON space_notices(space_id, kind);
