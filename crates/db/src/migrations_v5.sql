-- Migración V5: anulación de navegadores vinculados pendiente de confirmar por el servidor.

-- Hasta la V4 la tabla se creaba al abrir la base, fuera de las migraciones. Aquí se crea con las
-- mismas columnas para poder alterarla también en una base nueva.
CREATE TABLE IF NOT EXISTS linked_browsers (
    channel_id TEXT PRIMARY KEY,
    device_label TEXT NOT NULL,
    relay_base_url TEXT NOT NULL,
    sync_key_b64 TEXT NOT NULL,
    revoke_secret_b64 TEXT NOT NULL,
    paired_at_unix INTEGER NOT NULL,
    last_synced_seq INTEGER NOT NULL DEFAULT 1,
    last_pulled_seq INTEGER NOT NULL DEFAULT 0,
    revoked INTEGER NOT NULL DEFAULT 0
);

-- 1: se ha pedido anular el navegador y el servidor todavía no ha borrado su canal.
ALTER TABLE linked_browsers ADD COLUMN revocation_pending INTEGER NOT NULL DEFAULT 0;
