//! Importación de recetas compartidas con resolución de duplicados y variantes (`SHARING_SPEC.md` §5),
//! historial de versiones sustituidas y registro local de enlaces web activos (Canal A).

use std::collections::{HashMap, HashSet};

use recetario_domain::{
    detect_import_conflict, new_uuid_v7, plan_import, ExistingRecipeRef, ImportPlan, RecipeDocV1,
};
pub use recetario_domain::{ConflictMatch, ImportConflict, ImportResolution};
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

use crate::{current_unix_timestamp, Database, DbError, SaveRecipeInput, StoredRecipe};

/// Lo que ocurrió con una receta al importarla.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum ImportOutcome {
    SavedNew(StoredRecipe),
    SkippedIdentical { existing_recipe_id: String },
    SavedAsVariant(StoredRecipe),
    UpdatedExisting(StoredRecipe),
    Cancelled,
}

impl ImportOutcome {
    /// Receta guardada o actualizada por la importación, si la hubo.
    pub fn stored_recipe(&self) -> Option<&StoredRecipe> {
        match self {
            Self::SavedNew(r) | Self::SavedAsVariant(r) | Self::UpdatedExisting(r) => Some(r),
            Self::SkippedIdentical { .. } | Self::Cancelled => None,
        }
    }
}

/// Versión anterior de una receta, conservada al actualizarla desde una importación.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecipeHistoryEntry {
    pub id: String,
    pub recipe_id: String,
    pub doc: RecipeDocV1,
    pub shared_by: Option<String>,
    pub reason: String,
    pub replaced_at: i64,
}

/// Enlace web cifrado creado en este dispositivo. `delete_secret_b64` no debe salir del dispositivo
/// salvo en la cabecera `X-Delete-Secret` al anular el enlace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareLinkRecord {
    pub share_id: String,
    pub relay_base_url: String,
    pub share_url: String,
    pub recipe_ids: Vec<String>,
    pub bundle_title: Option<String>,
    pub shared_by: Option<String>,
    pub public_hint_title: Option<String>,
    pub delete_secret_b64: String,
    pub byte_length: u64,
    pub created_at: i64,
    pub expires_at: i64,
}

/// Navegador web vinculado por QR (`SPEC.md` §10) persistido en SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedBrowserRow {
    pub channel_id: String,
    pub device_label: String,
    pub relay_base_url: String,
    pub sync_key_b64: String,
    pub revoke_secret_b64: String,
    pub paired_at_unix: i64,
    pub last_synced_seq: u64,
    pub last_pulled_seq: u64,
    pub revoked: bool,
    /// Anulación pedida que el servidor todavía no ha confirmado.
    pub revocation_pending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PendingSyncOp {
    Upsert,
    Delete,
}

impl PendingSyncOp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upsert => "upsert",
            Self::Delete => "delete",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, DbError> {
        match raw {
            "upsert" => Ok(Self::Upsert),
            "delete" => Ok(Self::Delete),
            other => Err(DbError::Sqlite(format!(
                "operación de sincronización desconocida: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSyncOutboxRow {
    pub channel_id: String,
    pub recipe_id: String,
    pub op: PendingSyncOp,
    pub updated_at: i64,
    pub revision: i64,
}

/// Receta de un ordenador que choca con la del móvil y sobre la que aún no se ha decidido.
#[derive(Debug, Clone, PartialEq)]
pub struct SyncConflictRow {
    /// Identifica esta versión: cambia si llega otra distinta de la misma receta.
    pub id: String,
    pub channel_id: String,
    pub device_label: String,
    pub recipe: RecipeDocV1,
    pub cover_webp: Option<Vec<u8>>,
}

/// Lo que una descarga cambia en los conflictos guardados de un canal.
#[derive(Debug, Clone, PartialEq)]
pub enum SyncConflictChange {
    Keep {
        device_label: String,
        recipe: Box<RecipeDocV1>,
        cover_webp: Option<Vec<u8>>,
    },
    Drop {
        recipe_id: String,
    },
}

/// Buzón familiar colaborativo (`X-Wing`) persistido en SQLite con su semilla privada de 32 bytes
/// y el secreto de organizador para confirmar recepción en el servidor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollaborativeMailboxRow {
    pub box_id: String,
    pub relay_base_url: String,
    pub secret_seed_b64: String,
    pub owner_token_b64: String,
    pub invite_url: String,
    pub created_at: i64,
}

impl Database {
    /// Compara una receta entrante con el recetario local (`SHARING_SPEC.md` §5.3).
    ///
    /// SQL preselecciona las recetas activas con el mismo `id` o el mismo `slug`, más sus variantes
    /// familiares; la decisión la toma `recetario_domain::detect_import_conflict`, la misma regla que
    /// usa el navegador.
    pub fn detect_import_conflict(
        &self,
        incoming: &RecipeDocV1,
    ) -> Result<ImportConflict, DbError> {
        let candidates = self.load_conflict_candidates(incoming)?;
        let refs: Vec<ExistingRecipeRef<'_>> = candidates
            .iter()
            .map(|stored| ExistingRecipeRef {
                doc: &stored.doc,
                variant_of_recipe_id: stored.variant_of_recipe_id.as_deref(),
            })
            .collect();
        Ok(detect_import_conflict(incoming, &refs))
    }

    /// Importa una receta recibida por compartición aplicando la resolución elegida.
    ///
    /// - Sin conflicto: la guarda tal cual.
    /// - Contenido idéntico: no escribe nada.
    /// - Con cambios: exige `resolution`; sin ella devuelve `DbError::ImportConflictUnresolved`.
    ///
    /// `input.shared_by` se conserva como atribución en la receta guardada. Cada caso se escribe en
    /// una única transacción.
    pub fn import_shared_recipe(
        &mut self,
        input: &SaveRecipeInput,
        resolution: Option<ImportResolution>,
    ) -> Result<ImportOutcome, DbError> {
        let outcomes = self.import_shared_recipes_batch(&[(input.clone(), resolution)])?;
        outcomes
            .into_iter()
            .next()
            .ok_or_else(|| DbError::Sqlite("importación individual sin resultado".to_string()))
    }

    /// Importa un lote completo de recetas compartidas de forma atómica en una única transacción.
    ///
    /// Primero valida y resuelve los conflictos de todas las recetas del lote sin escribir en la base
    /// de datos; después ejecuta todas las inserciones/actualizaciones dentro de una sola transacción
    /// SQLite. Si cualquiera falla (por conflicto sin resolver, validación o error de escritura), se
    /// deshace todo el lote y no se guarda ninguna receta.
    pub fn import_shared_recipes_batch(
        &mut self,
        items: &[(SaveRecipeInput, Option<ImportResolution>)],
    ) -> Result<Vec<ImportOutcome>, DbError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }

        enum WriteKind {
            New,
            Variant,
        }

        enum PlannedItem {
            Immediate(ImportOutcome),
            WriteNew {
                input: SaveRecipeInput,
                kind: WriteKind,
            },
            WriteUpdate {
                input: SaveRecipeInput,
                existing: Box<StoredRecipe>,
            },
        }

        let batch_err = |title: &str, err: DbError| -> DbError {
            match err {
                conflict @ DbError::ImportConflictUnresolved { .. } => conflict,
                other => DbError::Sqlite(format!(
                    "No se ha guardado ningún cambio del paquete porque falló la receta «{title}»: {other}"
                )),
            }
        };

        let mut candidates_by_id: HashMap<String, StoredRecipe> = HashMap::new();
        let mut plans = Vec::with_capacity(items.len());

        for (raw_input, resolution) in items {
            let mut normalized_input = raw_input.clone();
            let recipe_title = normalized_input.doc.title.clone();
            deduplicate_ingredient_ids_within_doc(&mut normalized_input.doc);
            // Una receta de un buzón no se cambia al importar: lo que llega con su `id` es otra.
            if self.is_recipe_read_only(&normalized_input.doc.id)? {
                normalized_input.doc = normalized_input.doc.rekeyed_copy();
            }
            if let Err(err) = normalized_input.doc.validate() {
                let db_err = DbError::from(err);
                return Err(if items.len() > 1 {
                    batch_err(&recipe_title, db_err)
                } else {
                    db_err
                });
            }
            if let Some(rating) = normalized_input.family_rating {
                if !(1..=5).contains(&rating) {
                    let db_err = DbError::InvalidRating(rating);
                    return Err(if items.len() > 1 {
                        batch_err(&recipe_title, db_err)
                    } else {
                        db_err
                    });
                }
            }

            for candidate in self.load_conflict_candidates(&normalized_input.doc)? {
                candidates_by_id
                    .entry(candidate.doc.id.clone())
                    .or_insert(candidate);
            }

            let refs: Vec<ExistingRecipeRef<'_>> = candidates_by_id
                .values()
                .map(|stored| ExistingRecipeRef {
                    doc: &stored.doc,
                    variant_of_recipe_id: stored.variant_of_recipe_id.as_deref(),
                })
                .collect();
            let conflict = detect_import_conflict(&normalized_input.doc, &refs);

            match plan_import(&normalized_input.doc, &conflict, *resolution) {
                ImportPlan::SaveNew { doc } => {
                    normalized_input.doc = doc;
                    candidates_by_id.insert(
                        normalized_input.doc.id.clone(),
                        preview_stored_recipe(&normalized_input),
                    );
                    plans.push(PlannedItem::WriteNew {
                        input: normalized_input,
                        kind: WriteKind::New,
                    });
                }
                ImportPlan::SkipIdentical { existing_recipe_id } => {
                    plans.push(PlannedItem::Immediate(ImportOutcome::SkippedIdentical {
                        existing_recipe_id,
                    }));
                }
                ImportPlan::NeedsResolution {
                    existing_recipe_id,
                    existing_title,
                } => {
                    return Err(DbError::ImportConflictUnresolved {
                        existing_recipe_id,
                        existing_title,
                    });
                }
                ImportPlan::Cancel => {
                    plans.push(PlannedItem::Immediate(ImportOutcome::Cancelled));
                }
                ImportPlan::SaveAsVariant {
                    doc,
                    variant_of_recipe_id,
                } => {
                    normalized_input.doc = doc;
                    normalized_input.variant_of_recipe_id = Some(variant_of_recipe_id);
                    candidates_by_id.insert(
                        normalized_input.doc.id.clone(),
                        preview_stored_recipe(&normalized_input),
                    );
                    plans.push(PlannedItem::WriteNew {
                        input: normalized_input,
                        kind: WriteKind::Variant,
                    });
                }
                ImportPlan::UpdateExisting {
                    doc,
                    existing_recipe_id,
                } => {
                    let existing = match candidates_by_id.get(&existing_recipe_id).cloned() {
                        Some(found) => found,
                        None => match self.get_recipe(&existing_recipe_id)? {
                            Some(found) => found,
                            None => {
                                return Err(DbError::ImportConflictUnresolved {
                                    existing_title: normalized_input.doc.title.clone(),
                                    existing_recipe_id,
                                });
                            }
                        },
                    };
                    normalized_input.doc = doc;
                    // La valoración y el vínculo de variante son datos locales del usuario: se conservan.
                    normalized_input.family_rating =
                        raw_input.family_rating.or(existing.family_rating);
                    normalized_input.variant_of_recipe_id = existing.variant_of_recipe_id.clone();

                    candidates_by_id.insert(
                        normalized_input.doc.id.clone(),
                        preview_stored_recipe(&normalized_input),
                    );
                    plans.push(PlannedItem::WriteUpdate {
                        input: normalized_input,
                        existing: Box::new(existing),
                    });
                }
            }
        }

        let tx = self.conn.transaction()?;
        let mut outcomes = Vec::with_capacity(plans.len());

        for plan in plans {
            match plan {
                PlannedItem::Immediate(outcome) => outcomes.push(outcome),
                PlannedItem::WriteNew { mut input, kind } => {
                    let title = input.doc.title.clone();
                    regenerate_colliding_ingredient_ids(&tx, &mut input.doc)
                        .map_err(|err| batch_err(&title, err))?;
                    let stored = Self::save_recipe_in_tx(&tx, &input)
                        .map_err(|err| batch_err(&title, err))?;
                    outcomes.push(match kind {
                        WriteKind::New => ImportOutcome::SavedNew(stored),
                        WriteKind::Variant => ImportOutcome::SavedAsVariant(stored),
                    });
                }
                PlannedItem::WriteUpdate {
                    mut input,
                    existing,
                } => {
                    let title = input.doc.title.clone();
                    let now = input.timestamp_unix.unwrap_or_else(current_unix_timestamp);
                    let raw_existing = serde_json::to_string(&existing.doc)
                        .map_err(|err| batch_err(&title, DbError::from(err)))?;
                    tx.execute(
                        "INSERT INTO recipe_history (id, recipe_id, raw_json, shared_by, reason, replaced_at)
                         VALUES (?1, ?2, ?3, ?4, 'import_update', ?5)",
                        params![
                            new_uuid_v7(),
                            existing.doc.id,
                            raw_existing,
                            existing.shared_by,
                            now,
                        ],
                    )
                    .map_err(|err| batch_err(&title, DbError::from(err)))?;
                    regenerate_colliding_ingredient_ids(&tx, &mut input.doc)
                        .map_err(|err| batch_err(&title, err))?;
                    let stored = Self::save_recipe_in_tx(&tx, &input)
                        .map_err(|err| batch_err(&title, err))?;
                    outcomes.push(ImportOutcome::UpdatedExisting(stored));
                }
            }
        }

        tx.commit()?;
        Ok(outcomes)
    }

    /// Versiones anteriores de una receta, de la más reciente a la más antigua.
    pub fn list_recipe_history(&self, recipe_id: &str) -> Result<Vec<RecipeHistoryEntry>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, recipe_id, raw_json, shared_by, reason, replaced_at
             FROM recipe_history
             WHERE recipe_id = ?1
             ORDER BY replaced_at DESC, id DESC",
        )?;
        let rows = stmt
            .query_map(params![recipe_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        rows.into_iter()
            .map(
                |(id, recipe_id, raw_json, shared_by, reason, replaced_at)| {
                    Ok(RecipeHistoryEntry {
                        id,
                        recipe_id,
                        doc: serde_json::from_str(&raw_json)?,
                        shared_by,
                        reason,
                        replaced_at,
                    })
                },
            )
            .collect()
    }

    /// Registra un enlace web cifrado recién creado junto con su secreto de borrado.
    pub fn insert_share_link(&mut self, link: &ShareLinkRecord) -> Result<(), DbError> {
        let byte_length =
            i64::try_from(link.byte_length).map_err(|e| DbError::NumericConversion {
                column: "byte_length".to_string(),
                detail: e.to_string(),
            })?;
        self.conn.execute(
            "INSERT INTO share_links (
                share_id, relay_base_url, share_url, recipe_ids_json, bundle_title, shared_by,
                public_hint_title, delete_secret_b64, byte_length, created_at, expires_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(share_id) DO UPDATE SET
                relay_base_url = excluded.relay_base_url,
                share_url = excluded.share_url,
                recipe_ids_json = excluded.recipe_ids_json,
                bundle_title = excluded.bundle_title,
                shared_by = excluded.shared_by,
                public_hint_title = excluded.public_hint_title,
                delete_secret_b64 = excluded.delete_secret_b64,
                byte_length = excluded.byte_length,
                created_at = excluded.created_at,
                expires_at = excluded.expires_at",
            params![
                link.share_id,
                link.relay_base_url,
                link.share_url,
                serde_json::to_string(&link.recipe_ids)?,
                link.bundle_title,
                link.shared_by,
                link.public_hint_title,
                link.delete_secret_b64,
                byte_length,
                link.created_at,
                link.expires_at,
            ],
        )?;
        Ok(())
    }

    /// Enlaces no caducados en `now_unix`, del más reciente al más antiguo. Con `recipe_id`, solo los
    /// que incluyen esa receta.
    pub fn list_active_share_links(
        &self,
        now_unix: i64,
        recipe_id: Option<&str>,
    ) -> Result<Vec<ShareLinkRecord>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT share_id FROM share_links WHERE expires_at > ?1 ORDER BY created_at DESC, share_id ASC",
        )?;
        let ids: Vec<String> = stmt
            .query_map(params![now_unix], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;

        let mut links = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(link) = self.get_share_link(&id)? {
                let included = recipe_id.is_none_or(|rid| link.recipe_ids.iter().any(|r| r == rid));
                if included {
                    links.push(link);
                }
            }
        }
        Ok(links)
    }

    pub fn get_share_link(&self, share_id: &str) -> Result<Option<ShareLinkRecord>, DbError> {
        let row = self
            .conn
            .query_row(
                "SELECT share_id, relay_base_url, share_url, recipe_ids_json, bundle_title, shared_by,
                        public_hint_title, delete_secret_b64, byte_length, created_at, expires_at
                 FROM share_links WHERE share_id = ?1",
                params![share_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, String>(7)?,
                        row.get::<_, i64>(8)?,
                        row.get::<_, i64>(9)?,
                        row.get::<_, i64>(10)?,
                    ))
                },
            )
            .optional()?;

        let Some((
            share_id,
            relay_base_url,
            share_url,
            recipe_ids_json,
            bundle_title,
            shared_by,
            public_hint_title,
            delete_secret_b64,
            byte_length,
            created_at,
            expires_at,
        )) = row
        else {
            return Ok(None);
        };

        Ok(Some(ShareLinkRecord {
            share_id,
            relay_base_url,
            share_url,
            recipe_ids: serde_json::from_str(&recipe_ids_json)?,
            bundle_title,
            shared_by,
            public_hint_title,
            delete_secret_b64,
            byte_length: u64::try_from(byte_length).map_err(|e| DbError::NumericConversion {
                column: "byte_length".to_string(),
                detail: e.to_string(),
            })?,
            created_at,
            expires_at,
        }))
    }

    /// Elimina el registro local de un enlace (tras anularlo en el servidor). Devuelve si existía.
    pub fn delete_share_link(&mut self, share_id: &str) -> Result<bool, DbError> {
        let affected = self.conn.execute(
            "DELETE FROM share_links WHERE share_id = ?1",
            params![share_id],
        )?;
        Ok(affected > 0)
    }

    /// Elimina los registros de enlaces ya caducados en `now_unix`. Devuelve cuántos borró.
    pub fn purge_expired_share_links(&mut self, now_unix: i64) -> Result<usize, DbError> {
        Ok(self.conn.execute(
            "DELETE FROM share_links WHERE expires_at <= ?1",
            params![now_unix],
        )?)
    }

    /// Guarda o actualiza un navegador web vinculado en SQLite.
    pub fn upsert_linked_browser(&mut self, row: &LinkedBrowserRow) -> Result<(), DbError> {
        let last_synced_seq =
            i64::try_from(row.last_synced_seq).map_err(|e| DbError::NumericConversion {
                column: "last_synced_seq".to_string(),
                detail: e.to_string(),
            })?;
        let last_pulled_seq =
            i64::try_from(row.last_pulled_seq).map_err(|e| DbError::NumericConversion {
                column: "last_pulled_seq".to_string(),
                detail: e.to_string(),
            })?;
        self.conn.execute(
            "INSERT INTO linked_browsers (
                channel_id, device_label, relay_base_url, sync_key_b64, revoke_secret_b64,
                paired_at_unix, last_synced_seq, last_pulled_seq, revoked, revocation_pending
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(channel_id) DO UPDATE SET
                device_label = excluded.device_label,
                relay_base_url = excluded.relay_base_url,
                sync_key_b64 = excluded.sync_key_b64,
                revoke_secret_b64 = excluded.revoke_secret_b64,
                paired_at_unix = excluded.paired_at_unix,
                last_synced_seq = excluded.last_synced_seq,
                last_pulled_seq = excluded.last_pulled_seq,
                revoked = excluded.revoked,
                revocation_pending = excluded.revocation_pending",
            params![
                row.channel_id,
                row.device_label,
                row.relay_base_url,
                row.sync_key_b64,
                row.revoke_secret_b64,
                row.paired_at_unix,
                last_synced_seq,
                last_pulled_seq,
                i64::from(u8::from(row.revoked)),
                i64::from(u8::from(row.revocation_pending)),
            ],
        )?;
        Ok(())
    }

    /// Lista todos los navegadores vinculados ordenados por fecha de emparejamiento.
    pub fn list_linked_browsers(&self) -> Result<Vec<LinkedBrowserRow>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT channel_id, device_label, relay_base_url, sync_key_b64, revoke_secret_b64,
                    paired_at_unix, last_synced_seq, last_pulled_seq, revoked, revocation_pending
             FROM linked_browsers
             ORDER BY paired_at_unix ASC, channel_id ASC",
        )?;
        let raw_rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, i64>(9)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut out = Vec::with_capacity(raw_rows.len());
        for (
            channel_id,
            device_label,
            relay_base_url,
            sync_key_b64,
            revoke_secret_b64,
            paired_at_unix,
            last_synced_i64,
            last_pulled_i64,
            revoked_i64,
            revocation_pending_i64,
        ) in raw_rows
        {
            out.push(LinkedBrowserRow {
                channel_id,
                device_label,
                relay_base_url,
                sync_key_b64,
                revoke_secret_b64,
                paired_at_unix,
                last_synced_seq: u64::try_from(last_synced_i64).map_err(|e| {
                    DbError::NumericConversion {
                        column: "last_synced_seq".to_string(),
                        detail: e.to_string(),
                    }
                })?,
                last_pulled_seq: u64::try_from(last_pulled_i64).map_err(|e| {
                    DbError::NumericConversion {
                        column: "last_pulled_seq".to_string(),
                        detail: e.to_string(),
                    }
                })?,
                revoked: revoked_i64 != 0,
                revocation_pending: revocation_pending_i64 != 0,
            });
        }
        Ok(out)
    }

    /// Actualiza el último `seq` descargado desde un navegador vinculado.
    pub fn update_linked_browser_pulled_seq(
        &mut self,
        channel_id: &str,
        last_pulled_seq: u64,
    ) -> Result<(), DbError> {
        let seq_i64 = i64::try_from(last_pulled_seq).map_err(|e| DbError::NumericConversion {
            column: "last_pulled_seq".to_string(),
            detail: e.to_string(),
        })?;
        self.conn.execute(
            "UPDATE linked_browsers SET last_pulled_seq = ?2 WHERE channel_id = ?1",
            params![channel_id, seq_i64],
        )?;
        Ok(())
    }

    /// Actualiza el último `seq` publicado hacia un navegador vinculado.
    pub fn update_linked_browser_synced_seq(
        &mut self,
        channel_id: &str,
        last_synced_seq: u64,
    ) -> Result<(), DbError> {
        let seq_i64 = i64::try_from(last_synced_seq).map_err(|e| DbError::NumericConversion {
            column: "last_synced_seq".to_string(),
            detail: e.to_string(),
        })?;
        self.conn.execute(
            "UPDATE linked_browsers SET last_synced_seq = ?2 WHERE channel_id = ?1",
            params![channel_id, seq_i64],
        )?;
        Ok(())
    }

    /// Reserva y guarda el siguiente contador de envío del canal.
    ///
    /// El primer valor es 2: el contador 1 lo usa el snapshot inicial que se crea al vincular.
    pub fn reserve_sync_send_counter(&mut self, channel_id: &str) -> Result<u64, DbError> {
        let counter: i64 = self.conn.query_row(
            "INSERT INTO sync_delta_counters (channel_id, last_sent, last_accepted)
             VALUES (?1, 2, 0)
             ON CONFLICT(channel_id) DO UPDATE SET last_sent = last_sent + 1
             RETURNING last_sent",
            params![channel_id],
            |row| row.get(0),
        )?;
        u64::try_from(counter).map_err(|e| DbError::NumericConversion {
            column: "last_sent".to_string(),
            detail: e.to_string(),
        })
    }

    /// Devuelve un contador reservado cuyo delta no ha llegado a salir del dispositivo. No hace
    /// nada si después se ha reservado otro.
    pub fn release_sync_send_counter(
        &mut self,
        channel_id: &str,
        counter: u64,
    ) -> Result<(), DbError> {
        let counter = i64::try_from(counter).map_err(|e| DbError::NumericConversion {
            column: "last_sent".to_string(),
            detail: e.to_string(),
        })?;
        self.conn.execute(
            "UPDATE sync_delta_counters SET last_sent = last_sent - 1
             WHERE channel_id = ?1 AND last_sent = ?2",
            params![channel_id, counter],
        )?;
        Ok(())
    }

    /// Último contador aceptado del navegador en este canal (0 si no se ha aceptado ninguno).
    pub fn sync_accepted_counter(&self, channel_id: &str) -> Result<u64, DbError> {
        let counter: Option<i64> = self
            .conn
            .query_row(
                "SELECT last_accepted FROM sync_delta_counters WHERE channel_id = ?1",
                params![channel_id],
                |row| row.get(0),
            )
            .optional()?;
        u64::try_from(counter.unwrap_or(0)).map_err(|e| DbError::NumericConversion {
            column: "last_accepted".to_string(),
            detail: e.to_string(),
        })
    }

    /// Guarda el último contador aceptado del navegador; nunca lo hace retroceder.
    pub fn set_sync_accepted_counter(
        &mut self,
        channel_id: &str,
        counter: u64,
    ) -> Result<(), DbError> {
        upsert_accepted_counter(&self.conn, channel_id, counter)
    }

    /// Avanza el cursor del canal y guarda sus conflictos en una sola transacción: si el cursor
    /// avanzase sin ellos, esos cambios no volverían a llegar.
    pub fn record_pulled_sync(
        &mut self,
        channel_id: &str,
        accepted_counter: u64,
        last_pulled_seq: u64,
        changes: &[SyncConflictChange],
    ) -> Result<(), DbError> {
        let now = current_unix_timestamp();
        let tx = self.conn.transaction()?;
        for change in changes {
            match change {
                SyncConflictChange::Keep {
                    device_label,
                    recipe,
                    cover_webp,
                } => {
                    // Si llega otra vez lo mismo se conserva el `id`, para no enseñarlo dos veces.
                    tx.execute(
                        "INSERT INTO sync_conflicts (
                            id, channel_id, recipe_id, device_label, recipe_json, cover_webp,
                            received_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                         ON CONFLICT(channel_id, recipe_id) DO UPDATE SET
                            id = CASE
                                WHEN recipe_json = excluded.recipe_json
                                     AND cover_webp IS excluded.cover_webp THEN id
                                ELSE excluded.id
                            END,
                            device_label = excluded.device_label,
                            recipe_json = excluded.recipe_json,
                            cover_webp = excluded.cover_webp",
                        params![
                            new_uuid_v7(),
                            channel_id,
                            recipe.id,
                            device_label,
                            serde_json::to_string(recipe)?,
                            cover_webp,
                            now,
                        ],
                    )?;
                }
                SyncConflictChange::Drop { recipe_id } => {
                    tx.execute(
                        "DELETE FROM sync_conflicts WHERE channel_id = ?1 AND recipe_id = ?2",
                        params![channel_id, recipe_id],
                    )?;
                }
            }
        }
        upsert_accepted_counter(&tx, channel_id, accepted_counter)?;
        let seq = i64::try_from(last_pulled_seq).map_err(|e| DbError::NumericConversion {
            column: "last_pulled_seq".to_string(),
            detail: e.to_string(),
        })?;
        tx.execute(
            "UPDATE linked_browsers SET last_pulled_seq = ?2 WHERE channel_id = ?1",
            params![channel_id, seq],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Conflictos sin decidir, agrupados por canal y en el orden en que llegaron.
    pub fn list_sync_conflicts(&self) -> Result<Vec<SyncConflictRow>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, channel_id, device_label, recipe_json, cover_webp
             FROM sync_conflicts
             ORDER BY channel_id ASC, received_at ASC, rowid ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<Vec<u8>>>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        rows.into_iter()
            .map(|(id, channel_id, device_label, recipe_json, cover_webp)| {
                Ok(SyncConflictRow {
                    id,
                    channel_id,
                    device_label,
                    recipe: serde_json::from_str(&recipe_json)?,
                    cover_webp,
                })
            })
            .collect()
    }

    /// Borra los conflictos ya resueltos. Un `id` sustituido por otra versión no borra la nueva.
    pub fn delete_sync_conflicts(&mut self, ids: &[String]) -> Result<(), DbError> {
        let tx = self.conn.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM sync_conflicts WHERE id = ?1", params![id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Deja un navegador vinculado pendiente de anular y limpia su cola: ya no se le publica nada.
    pub fn mark_linked_browser_revocation_pending(
        &mut self,
        channel_id: &str,
    ) -> Result<(), DbError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE linked_browsers SET revocation_pending = 1 WHERE channel_id = ?1 AND revoked = 0",
            params![channel_id],
        )?;
        tx.execute(
            "DELETE FROM pending_sync_outbox WHERE channel_id = ?1",
            params![channel_id],
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE channel_id = ?1",
            params![channel_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Marca como revocado un navegador vinculado en SQLite y limpia su cola pendiente.
    ///
    /// Los cambios recibidos y sin decidir se conservan: la desconexión puede venir del ordenador, y
    /// esas recetas ya no volverían a llegar.
    pub fn mark_linked_browser_revoked(&mut self, channel_id: &str) -> Result<(), DbError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE linked_browsers SET revoked = 1, revocation_pending = 0 WHERE channel_id = ?1",
            params![channel_id],
        )?;
        tx.execute(
            "DELETE FROM pending_sync_outbox WHERE channel_id = ?1",
            params![channel_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Encola una operación diferencial (`upsert` o `delete`) para los canales vinculados indicados.
    pub fn enqueue_sync_change_for_channels(
        &mut self,
        channel_ids: &[String],
        recipe_id: &str,
        op: PendingSyncOp,
    ) -> Result<(), DbError> {
        if channel_ids.is_empty() {
            return Ok(());
        }
        let now = current_unix_timestamp();
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO pending_sync_outbox (channel_id, recipe_id, op, updated_at, revision)
                 VALUES (?1, ?2, ?3, ?4, 1)
                 ON CONFLICT(channel_id, recipe_id) DO UPDATE SET
                    op = excluded.op,
                    updated_at = excluded.updated_at,
                    revision = pending_sync_outbox.revision + 1",
            )?;
            for channel_id in channel_ids {
                stmt.execute(params![channel_id, recipe_id, op.as_str(), now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Lista los cambios pendientes de enviar para un canal vinculado.
    pub fn list_pending_sync_outbox(
        &self,
        channel_id: &str,
    ) -> Result<Vec<PendingSyncOutboxRow>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT channel_id, recipe_id, op, updated_at, revision
             FROM pending_sync_outbox
             WHERE channel_id = ?1
             ORDER BY updated_at ASC, revision ASC, recipe_id ASC",
        )?;
        let raw_rows = stmt
            .query_map(params![channel_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut out = Vec::with_capacity(raw_rows.len());
        for (channel_id, recipe_id, op_raw, updated_at, revision) in raw_rows {
            out.push(PendingSyncOutboxRow {
                channel_id,
                recipe_id,
                op: PendingSyncOp::parse(&op_raw)?,
                updated_at,
                revision,
            });
        }
        Ok(out)
    }

    /// Confirma y elimina de `pending_sync_outbox` los elementos cuya revisión no ha cambiado
    /// desde que se construyó el delta publicado.
    pub fn ack_pending_sync_outbox(
        &mut self,
        channel_id: &str,
        acknowledged: &[(String, i64)],
    ) -> Result<(), DbError> {
        if acknowledged.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "DELETE FROM pending_sync_outbox
                 WHERE channel_id = ?1 AND recipe_id = ?2 AND revision = ?3",
            )?;
            for (recipe_id, revision) in acknowledged {
                stmt.execute(params![channel_id, recipe_id, revision])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Registra o actualiza un buzón familiar colaborativo en SQLite.
    pub fn upsert_collaborative_mailbox(
        &mut self,
        row: &CollaborativeMailboxRow,
    ) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT INTO collaborative_mailboxes (
                box_id, relay_base_url, secret_seed_b64, owner_token_b64, invite_url, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(box_id) DO UPDATE SET
                relay_base_url = excluded.relay_base_url,
                secret_seed_b64 = excluded.secret_seed_b64,
                owner_token_b64 = excluded.owner_token_b64,
                invite_url = excluded.invite_url,
                created_at = excluded.created_at",
            params![
                row.box_id,
                row.relay_base_url,
                row.secret_seed_b64,
                row.owner_token_b64,
                row.invite_url,
                row.created_at,
            ],
        )?;
        Ok(())
    }

    /// Obtiene un buzón colaborativo por `box_id` (sin distinguir mayúsculas/minúsculas).
    pub fn get_collaborative_mailbox(
        &self,
        box_id: &str,
    ) -> Result<Option<CollaborativeMailboxRow>, DbError> {
        self.conn
            .query_row(
                "SELECT box_id, relay_base_url, secret_seed_b64, owner_token_b64, invite_url, created_at
                 FROM collaborative_mailboxes
                 WHERE LOWER(box_id) = LOWER(?1)
                 LIMIT 1",
                params![box_id],
                |row| {
                    Ok(CollaborativeMailboxRow {
                        box_id: row.get(0)?,
                        relay_base_url: row.get(1)?,
                        secret_seed_b64: row.get(2)?,
                        owner_token_b64: row.get(3)?,
                        invite_url: row.get(4)?,
                        created_at: row.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(DbError::from)
    }

    /// Lista todos los buzones familiares propios del más reciente al más antiguo.
    pub fn list_collaborative_mailboxes(&self) -> Result<Vec<CollaborativeMailboxRow>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT box_id, relay_base_url, secret_seed_b64, owner_token_b64, invite_url, created_at
             FROM collaborative_mailboxes
             ORDER BY created_at DESC, box_id ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(CollaborativeMailboxRow {
                    box_id: row.get(0)?,
                    relay_base_url: row.get(1)?,
                    secret_seed_b64: row.get(2)?,
                    owner_token_b64: row.get(3)?,
                    invite_url: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Recetas activas que pueden ser la misma que `incoming`: mismo `id`, mismo `slug`, o variante
    /// familiar de alguna de esas. No cuentan las recetas de solo lectura de los buzones.
    fn load_conflict_candidates(
        &self,
        incoming: &RecipeDocV1,
    ) -> Result<Vec<StoredRecipe>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM recipes
             WHERE deleted_at IS NULL
               AND id NOT IN (
                    SELECT recipe_id FROM space_recipes
                    WHERE recipe_id IS NOT NULL AND (mine = 0 OR detached = 1)
               )
               AND (
                    id = ?1
                 OR slug = ?2
                 OR variant_of_recipe_id IN (
                        SELECT id FROM recipes
                        WHERE deleted_at IS NULL AND (id = ?1 OR slug = ?2)
                    )
               )
             ORDER BY updated_at DESC, id ASC",
        )?;
        let ids: Vec<String> = stmt
            .query_map(params![incoming.id, incoming.slug()], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;

        let mut candidates = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(stored) = self.get_recipe(&id)? {
                candidates.push(stored);
            }
        }
        Ok(candidates)
    }
}

fn upsert_accepted_counter(
    conn: &rusqlite::Connection,
    channel_id: &str,
    counter: u64,
) -> Result<(), DbError> {
    let counter = i64::try_from(counter).map_err(|e| DbError::NumericConversion {
        column: "last_accepted".to_string(),
        detail: e.to_string(),
    })?;
    conn.execute(
        "INSERT INTO sync_delta_counters (channel_id, last_sent, last_accepted)
         VALUES (?1, 1, ?2)
         ON CONFLICT(channel_id) DO UPDATE SET
            last_accepted = MAX(last_accepted, excluded.last_accepted)",
        params![channel_id, counter],
    )?;
    Ok(())
}

fn preview_stored_recipe(input: &SaveRecipeInput) -> StoredRecipe {
    let now = input.timestamp_unix.unwrap_or(0);
    StoredRecipe {
        doc: input.doc.clone(),
        slug: input.doc.slug(),
        source_type: input.source_type,
        source_url: input.source_url.clone(),
        extraction_engine: input.extraction_engine,
        total_minutes: input.doc.total_minutes(),
        dietary_flags: input.dietary_flags.clone(),
        nutrition_per_serving_json: input.nutrition_per_serving_json.clone(),
        times_cooked: 0,
        family_rating: input.family_rating,
        created_at: now,
        updated_at: now,
        shared_by: input.shared_by.clone(),
        variant_of_recipe_id: input.variant_of_recipe_id.clone(),
    }
}

fn deduplicate_ingredient_ids_within_doc(doc: &mut RecipeDocV1) {
    let mut seen = HashSet::with_capacity(doc.ingredients.len());
    let original_ids: HashSet<String> = doc
        .ingredients
        .iter()
        .map(|ing| ing.id.trim().to_string())
        .filter(|id| !id.is_empty())
        .collect();
    for ingredient in &mut doc.ingredients {
        if ingredient.id.trim().is_empty() {
            continue;
        }
        if !seen.insert(ingredient.id.clone()) {
            let mut candidate = new_uuid_v7();
            while original_ids.contains(&candidate) || !seen.insert(candidate.clone()) {
                candidate = new_uuid_v7();
            }
            ingredient.id = candidate;
        }
    }
}

/// `recipe_ingredients.id` es clave primaria global. Un paquete recibido puede traer identificadores de
/// ingrediente repetidos dentro del propio documento o que ya usa otra receta local (por ejemplo, una
/// copia de la misma receta de origen): esos identificadores se regeneran para que la inserción no falle.
fn regenerate_colliding_ingredient_ids(
    tx: &Transaction<'_>,
    doc: &mut RecipeDocV1,
) -> Result<(), DbError> {
    let mut stmt =
        tx.prepare("SELECT 1 FROM recipe_ingredients WHERE id = ?1 AND recipe_id != ?2 LIMIT 1")?;
    let recipe_id = doc.id.clone();
    let mut seen = HashSet::with_capacity(doc.ingredients.len());
    let original_ids: HashSet<String> = doc.ingredients.iter().map(|ing| ing.id.clone()).collect();

    for ingredient in &mut doc.ingredients {
        let mut needs_new = !seen.insert(ingredient.id.clone());
        if !needs_new {
            needs_new = stmt
                .query_row(params![ingredient.id, recipe_id], |row| {
                    row.get::<_, i64>(0)
                })
                .optional()?
                .is_some();
        }
        if needs_new {
            loop {
                let candidate = new_uuid_v7();
                if original_ids.contains(&candidate) {
                    continue;
                }
                let db_collides = stmt
                    .query_row(params![candidate, recipe_id], |row| row.get::<_, i64>(0))
                    .optional()?
                    .is_some();
                if !db_collides && seen.insert(candidate.clone()) {
                    ingredient.id = candidate;
                    break;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use recetario_domain::{
        Difficulty, DishCategory, FlavorProfile, IngredientItem, ScalingMode, SourceType, StepItem,
    };

    use super::*;

    fn croquetas() -> RecipeDocV1 {
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Croquetas de la Abuela".to_string(),
            author_note: Some("La bechamel, sin prisa".to_string()),
            servings_base: 4,
            prep_minutes: 40,
            cook_minutes: 15,
            difficulty: Difficulty::Medium,
            category: DishCategory::Starter,
            flavors: FlavorProfile {
                sweet: 0,
                salty: 3,
                sour: 0,
                bitter: 0,
                umami: 4,
                spicy: 0,
            },
            ingredients: vec![
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "500 ml de leche entera".to_string(),
                    canonical_food_id: Some("leche_entera".to_string()),
                    quantity_value: Some(500.0),
                    quantity_unit: Some("ml".to_string()),
                    normalized_grams: Some(515.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "150 g de jamón serrano picado".to_string(),
                    canonical_food_id: Some("jamon_serrano".to_string()),
                    quantity_value: Some(150.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(150.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
            ],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Cocer la bechamel 20 minutos removiendo.".to_string(),
                timer_seconds: Some(1200),
                temperature_celsius: None,
            }],
        }
    }

    fn shared_input(doc: RecipeDocV1, shared_by: &str) -> SaveRecipeInput {
        let mut input = SaveRecipeInput::from_doc(doc);
        input.source_type = SourceType::Shared;
        input.shared_by = Some(shared_by.to_string());
        input
    }

    #[test]
    fn new_recipe_is_saved_with_attribution_and_exact_duplicate_is_skipped() {
        let mut db = Database::open_in_memory().expect("db");
        let doc = croquetas();

        assert_eq!(
            db.detect_import_conflict(&doc).expect("detect"),
            ImportConflict::New
        );
        let outcome = db
            .import_shared_recipe(&shared_input(doc.clone(), "Abuela Lola"), None)
            .expect("import new");
        let ImportOutcome::SavedNew(stored) = outcome else {
            panic!("se esperaba SavedNew, recibido {outcome:?}");
        };
        assert_eq!(stored.doc, doc);
        assert_eq!(stored.shared_by.as_deref(), Some("Abuela Lola"));
        assert_eq!(stored.source_type, SourceType::Shared);

        let reloaded = db.get_recipe(&doc.id).expect("get").expect("exists");
        assert_eq!(reloaded.shared_by.as_deref(), Some("Abuela Lola"));
        assert_eq!(reloaded.variant_of_recipe_id, None);

        // Segundo intento con el mismo contenido byte a byte: no se escribe nada.
        assert_eq!(
            db.detect_import_conflict(&doc).expect("detect"),
            ImportConflict::Identical {
                existing_recipe_id: doc.id.clone()
            }
        );
        let again = db
            .import_shared_recipe(&shared_input(doc.clone(), "Otra persona"), None)
            .expect("import duplicate");
        assert_eq!(
            again,
            ImportOutcome::SkippedIdentical {
                existing_recipe_id: doc.id.clone()
            }
        );
        assert_eq!(db.list_active_recipes().expect("list").len(), 1);
        let untouched = db.get_recipe(&doc.id).expect("get").expect("exists");
        assert_eq!(untouched.shared_by.as_deref(), Some("Abuela Lola"));
    }

    #[test]
    fn changed_recipe_requires_resolution_and_can_be_saved_as_family_variant() {
        let mut db = Database::open_in_memory().expect("db");
        let original = croquetas();
        db.save_recipe(&SaveRecipeInput::from_doc(original.clone()))
            .expect("save local");

        let mut adjusted = original.clone();
        adjusted.ingredients[1].quantity_value = Some(200.0);
        adjusted.ingredients[1].display_text = "200 g de jamón serrano picado".to_string();

        assert_eq!(
            db.detect_import_conflict(&adjusted).expect("detect"),
            ImportConflict::Changed {
                existing_recipe_id: original.id.clone(),
                existing_title: original.title.clone(),
                matched_by: ConflictMatch::RecipeId,
            }
        );

        // Sin decisión del usuario no se toca nada.
        let unresolved = db.import_shared_recipe(&shared_input(adjusted.clone(), "Mamá"), None);
        assert_eq!(
            unresolved,
            Err(DbError::ImportConflictUnresolved {
                existing_recipe_id: original.id.clone(),
                existing_title: original.title.clone(),
            })
        );
        let cancelled = db
            .import_shared_recipe(
                &shared_input(adjusted.clone(), "Mamá"),
                Some(ImportResolution::Cancel),
            )
            .expect("cancel");
        assert_eq!(cancelled, ImportOutcome::Cancelled);
        assert_eq!(db.list_active_recipes().expect("list").len(), 1);

        let outcome = db
            .import_shared_recipe(
                &shared_input(adjusted.clone(), "Mamá"),
                Some(ImportResolution::SaveAsFamilyVariant),
            )
            .expect("variant");
        let ImportOutcome::SavedAsVariant(variant) = outcome else {
            panic!("se esperaba SavedAsVariant, recibido {outcome:?}");
        };
        assert_ne!(variant.doc.id, original.id);
        assert_eq!(
            variant.variant_of_recipe_id.as_deref(),
            Some(original.id.as_str())
        );
        assert_eq!(variant.shared_by.as_deref(), Some("Mamá"));
        assert!(variant.doc.has_same_content_ignoring_ids(&adjusted));

        // La receta local queda intacta y sin atribución ajena.
        let local = db.get_recipe(&original.id).expect("get").expect("exists");
        assert_eq!(local.doc, original);
        assert_eq!(local.shared_by, None);
        assert_eq!(db.list_active_recipes().expect("list").len(), 2);
        assert!(db
            .list_recipe_history(&original.id)
            .expect("history")
            .is_empty());

        // Reimportar la misma versión ajustada ya no pregunta: coincide con la variante guardada.
        assert_eq!(
            db.detect_import_conflict(&adjusted).expect("detect"),
            ImportConflict::Identical {
                existing_recipe_id: variant.doc.id.clone()
            }
        );
    }

    #[test]
    fn update_existing_replaces_in_place_and_keeps_previous_version_in_history() {
        let mut db = Database::open_in_memory().expect("db");
        let original = croquetas();
        let mut local_input = SaveRecipeInput::from_doc(original.clone());
        local_input.family_rating = Some(5);
        local_input.timestamp_unix = Some(1_000);
        db.save_recipe(&local_input).expect("save local");
        db.connection()
            .execute(
                "UPDATE recipes SET times_cooked = 7 WHERE id = ?1",
                params![original.id],
            )
            .expect("times cooked");

        let mut with_note = original.clone();
        with_note.author_note = Some("Añadir nuez moscada al final".to_string());
        let mut incoming = shared_input(with_note.clone(), "Tía Carmen");
        incoming.timestamp_unix = Some(2_000);

        let outcome = db
            .import_shared_recipe(&incoming, Some(ImportResolution::UpdateExisting))
            .expect("update");
        let ImportOutcome::UpdatedExisting(updated) = outcome else {
            panic!("se esperaba UpdatedExisting, recibido {outcome:?}");
        };
        assert_eq!(updated.doc, with_note);
        assert_eq!(updated.shared_by.as_deref(), Some("Tía Carmen"));
        assert_eq!(updated.family_rating, Some(5));
        assert_eq!(updated.times_cooked, 7);
        assert_eq!(updated.created_at, 1_000);
        assert_eq!(updated.updated_at, 2_000);
        assert_eq!(db.list_active_recipes().expect("list").len(), 1);

        let history = db.list_recipe_history(&original.id).expect("history");
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].doc, original);
        assert_eq!(history[0].shared_by, None);
        assert_eq!(history[0].reason, "import_update");
        assert_eq!(history[0].replaced_at, 2_000);

        // Ahora la versión recibida es la local: volver a importarla es un duplicado exacto.
        assert_eq!(
            db.detect_import_conflict(&with_note).expect("detect"),
            ImportConflict::Identical {
                existing_recipe_id: original.id.clone()
            }
        );
    }

    #[test]
    fn same_slug_and_title_with_other_id_is_matched_and_updated_under_local_id() {
        let mut db = Database::open_in_memory().expect("db");
        let local = croquetas();
        db.save_recipe(&SaveRecipeInput::from_doc(local.clone()))
            .expect("save local");

        // Misma receta copiada en otro dispositivo: otros identificadores, mismo contenido.
        let same_content_other_ids = local.rekeyed_copy();
        assert_eq!(
            db.detect_import_conflict(&same_content_other_ids)
                .expect("detect"),
            ImportConflict::Identical {
                existing_recipe_id: local.id.clone()
            }
        );

        // Otros identificadores y cantidades ajustadas: conflicto por slug + título.
        let mut adjusted = local.rekeyed_copy();
        adjusted.servings_base = 6;
        assert_eq!(
            db.detect_import_conflict(&adjusted).expect("detect"),
            ImportConflict::Changed {
                existing_recipe_id: local.id.clone(),
                existing_title: local.title.clone(),
                matched_by: ConflictMatch::SlugAndTitle,
            }
        );

        let outcome = db
            .import_shared_recipe(
                &shared_input(adjusted.clone(), "Primo Luis"),
                Some(ImportResolution::UpdateExisting),
            )
            .expect("update by slug");
        let ImportOutcome::UpdatedExisting(updated) = outcome else {
            panic!("se esperaba UpdatedExisting, recibido {outcome:?}");
        };
        assert_eq!(updated.doc.id, local.id);
        assert_eq!(updated.doc.servings_base, 6);
        assert!(updated.doc.has_same_content_ignoring_ids(&adjusted));
        assert_eq!(db.list_active_recipes().expect("list").len(), 1);
        assert!(db.get_recipe(&adjusted.id).expect("get").is_none());

        // Un título distinto con el mismo slug no cuenta como la misma receta.
        let mut other_title = croquetas();
        other_title.title = "Croquetas de la abuela".to_string();
        assert_eq!(other_title.slug(), local.slug());
        assert_eq!(
            db.detect_import_conflict(&other_title).expect("detect"),
            ImportConflict::New
        );
    }

    #[test]
    fn new_import_survives_ingredient_ids_already_used_by_another_recipe() {
        let mut db = Database::open_in_memory().expect("db");
        let local = croquetas();
        db.save_recipe(&SaveRecipeInput::from_doc(local.clone()))
            .expect("save local");

        // Otra receta (otro id y título) que reutiliza los identificadores de ingrediente de la local.
        let mut incoming = local.clone();
        incoming.id = new_uuid_v7();
        incoming.title = "Croquetas de cocido".to_string();

        let outcome = db
            .import_shared_recipe(&shared_input(incoming.clone(), "Abuela Lola"), None)
            .expect("import with colliding ingredient ids");
        let ImportOutcome::SavedNew(stored) = outcome else {
            panic!("se esperaba SavedNew, recibido {outcome:?}");
        };
        assert_eq!(stored.doc.id, incoming.id);
        assert!(stored.doc.has_same_content_ignoring_ids(&incoming));

        // La receta local conserva sus ingredientes.
        let reloaded_local = db.get_recipe(&local.id).expect("get").expect("exists");
        assert_eq!(reloaded_local.doc, local);
        let reloaded_new = db.get_recipe(&incoming.id).expect("get").expect("exists");
        assert_eq!(reloaded_new.doc.ingredients.len(), 2);
    }

    #[test]
    fn share_links_are_listed_filtered_revoked_and_purged() {
        let mut db = Database::open_in_memory().expect("db");
        let link = |share_id: &str, recipe_ids: &[&str], created_at: i64, expires_at: i64| {
            ShareLinkRecord {
                share_id: share_id.to_string(),
                relay_base_url: "https://cocinametu.es".to_string(),
                share_url: format!("https://cocinametu.es/s/{share_id}#clave"),
                recipe_ids: recipe_ids.iter().map(ToString::to_string).collect(),
                bundle_title: None,
                shared_by: Some("Víctor".to_string()),
                public_hint_title: None,
                delete_secret_b64: format!("secreto-{share_id}"),
                byte_length: 1_234,
                created_at,
                expires_at,
            }
        };

        db.insert_share_link(&link("aa01", &["r1"], 100, 1_000))
            .expect("insert");
        db.insert_share_link(&link("bb02", &["r1", "r2"], 200, 2_000))
            .expect("insert");
        db.insert_share_link(&link("cc03", &["r3"], 300, 500))
            .expect("insert");

        let active = db.list_active_share_links(600, None).expect("list");
        assert_eq!(
            active
                .iter()
                .map(|l| l.share_id.as_str())
                .collect::<Vec<_>>(),
            vec!["bb02", "aa01"]
        );
        let for_r2 = db
            .list_active_share_links(600, Some("r2"))
            .expect("list r2");
        assert_eq!(for_r2.len(), 1);
        assert_eq!(for_r2[0].share_id, "bb02");
        assert_eq!(for_r2[0].delete_secret_b64, "secreto-bb02");
        assert_eq!(for_r2[0].byte_length, 1_234);

        assert!(db.delete_share_link("aa01").expect("delete"));
        assert!(!db.delete_share_link("aa01").expect("delete again"));
        assert!(db.get_share_link("aa01").expect("get").is_none());

        assert_eq!(db.purge_expired_share_links(600).expect("purge"), 1);
        assert!(db.get_share_link("cc03").expect("get").is_none());
        assert!(db.get_share_link("bb02").expect("get").is_some());
    }

    #[test]
    fn database_created_at_schema_v2_is_migrated_to_v3_keeping_recipes() {
        let dir = std::env::temp_dir().join(format!("cocinametu-db-v3-{}", new_uuid_v7()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join("recetario.sqlite");

        let doc = croquetas();
        {
            // Base de datos tal como la dejaba la versión anterior de la app (esquema 2).
            let conn = rusqlite::Connection::open(&path).expect("open raw");
            conn.execute_batch(
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL);",
            )
            .expect("migrations table");
            conn.execute_batch(include_str!("migrations.sql"))
                .expect("v1");
            conn.execute_batch(include_str!("migrations_v2.sql"))
                .expect("v2");
            conn.execute_batch(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, 1), (2, 1);",
            )
            .expect("versions");
            conn.execute(
                "INSERT INTO recipes (
                    id, slug, title, author_note, source_type, source_url, extraction_engine,
                    servings_base, prep_minutes, cook_minutes, difficulty, dish_category,
                    flavor_profile_json, dietary_flags_json, nutrition_per_serving_json,
                    times_cooked, family_rating, raw_json, created_at, updated_at, deleted_at
                 ) VALUES (?1, ?2, ?3, NULL, 'manual', NULL, 'rust_heuristic', 4, 40, 15, 'medium',
                           'starter', ?4, '[]', NULL, 0, NULL, ?5, 1, 1, NULL)",
                params![
                    doc.id,
                    doc.slug(),
                    doc.title,
                    serde_json::to_string(&doc.flavors).expect("flavors"),
                    serde_json::to_string(&doc).expect("raw"),
                ],
            )
            .expect("legacy recipe row");
        }

        let db = Database::open(&path).expect("open and migrate");
        let version: i32 = db
            .connection()
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .expect("version");
        // Se aplican todas las migraciones pendientes: la V3 de compartición y las posteriores.
        let latest = crate::MIGRATIONS.last().map(|(version, _)| *version);
        assert_eq!(Some(version), latest);
        assert_eq!(db.load_dictation_draft().expect("draft table"), None);

        let migrated = db
            .get_recipe(&doc.id)
            .expect("get")
            .expect("legacy recipe kept");
        assert_eq!(migrated.doc.title, doc.title);
        assert_eq!(migrated.shared_by, None);
        assert_eq!(migrated.variant_of_recipe_id, None);
        assert!(db
            .list_active_share_links(0, None)
            .expect("links")
            .is_empty());

        // Reabrir no vuelve a aplicar la migración (ALTER TABLE fallaría si lo hiciera).
        drop(db);
        Database::open(&path).expect("reopen");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_regenerates_duplicate_ingredient_ids_within_doc() {
        let mut db = Database::open_in_memory().expect("open in memory");
        let mut doc = croquetas();
        doc.id = "r-dup".to_string();
        doc.title = "Caldo con repetidos".to_string();
        doc.ingredients = vec![
            IngredientItem {
                id: "i-same".to_string(),
                display_text: "2 l de agua".to_string(),
                canonical_food_id: None,
                quantity_value: Some(2.0),
                quantity_unit: Some("l".to_string()),
                normalized_grams: None,
                scaling_mode: ScalingMode::Linear,
                optional: false,
            },
            IngredientItem {
                id: "i-same".to_string(),
                display_text: "1 pizca de sal".to_string(),
                canonical_food_id: None,
                quantity_value: Some(2.0),
                quantity_unit: Some("g".to_string()),
                normalized_grams: Some(2.0),
                scaling_mode: ScalingMode::Linear,
                optional: false,
            },
        ];

        let mut input = SaveRecipeInput::from_doc(doc);
        input.source_type = SourceType::Shared;

        // El guardado directo (no importación) debe rechazar ids repetidos con error de dominio claro.
        let save_err = db
            .save_recipe(&input)
            .expect_err("direct save must reject duplicate ingredient ids");
        assert!(matches!(
            save_err,
            DbError::Domain(recetario_domain::DomainError::DuplicateIngredientId { index: 1, .. })
        ));

        // La importación regenera el id repetido y guarda ambos ingredientes con ids distintos.
        let outcome = db
            .import_shared_recipe(&input, None)
            .expect("import must regenerate duplicate ingredient ids");
        let stored = outcome.stored_recipe().expect("saved recipe");
        assert_eq!(stored.doc.ingredients.len(), 2);
        assert_ne!(stored.doc.ingredients[0].id, stored.doc.ingredients[1].id);
        assert_eq!(stored.doc.ingredients[0].id, "i-same");
        assert!(stored.doc.validate().is_ok());

        let loaded = db
            .get_recipe("r-dup")
            .expect("query")
            .expect("recipe exists");
        assert_eq!(loaded.doc.ingredients.len(), 2);
        assert_ne!(loaded.doc.ingredients[0].id, loaded.doc.ingredients[1].id);
    }

    #[test]
    fn batch_import_rolls_back_all_recipes_on_conflict_or_mid_write_failure() {
        let mut db = Database::open_in_memory().expect("db");

        let mut existing = croquetas();
        existing.id = new_uuid_v7();
        db.save_recipe(&SaveRecipeInput::from_doc(existing.clone()))
            .expect("save existing");

        let mut r1 = croquetas();
        r1.id = new_uuid_v7();
        r1.title = "Sopa castellana".to_string();

        let mut r2_conflict = existing.clone();
        r2_conflict.author_note = Some("Versión modificada".to_string());

        let mut r3 = croquetas();
        r3.id = new_uuid_v7();
        r3.title = "Natillas de la abuela".to_string();

        // 1. Conflicto sin resolver en la 2ª receta -> error y 0 recetas añadidas.
        let err = db
            .import_shared_recipes_batch(&[
                (shared_input(r1.clone(), "Ana"), None),
                (shared_input(r2_conflict.clone(), "Ana"), None),
                (shared_input(r3.clone(), "Ana"), None),
            ])
            .expect_err("unresolved conflict must abort whole batch");
        assert!(matches!(err, DbError::ImportConflictUnresolved { .. }));
        assert_eq!(db.list_active_recipes().expect("list").len(), 1);
        assert!(db.get_recipe(&r1.id).expect("get r1").is_none());
        assert!(db.get_recipe(&r3.id).expect("get r3").is_none());

        // 2. Fallo de escritura SQLite en mitad de lote (en la 2ª receta nueva) -> rollback completo.
        let mut r2_new = croquetas();
        r2_new.id = new_uuid_v7();
        r2_new.title = "Fallo simulado".to_string();
        db.connection()
            .execute_batch(
                "CREATE TEMP TRIGGER fail_second_recipe
                 BEFORE INSERT ON recipes
                 WHEN NEW.title = 'Fallo simulado'
                 BEGIN
                     SELECT RAISE(ABORT, 'simulated write failure');
                 END;",
            )
            .expect("create trigger");

        let write_err = db
            .import_shared_recipes_batch(&[
                (shared_input(r1.clone(), "Ana"), None),
                (shared_input(r2_new.clone(), "Ana"), None),
                (shared_input(r3.clone(), "Ana"), None),
            ])
            .expect_err("mid-batch write failure must roll back transaction");
        assert!(matches!(write_err, DbError::Sqlite(_)));
        assert_eq!(db.list_active_recipes().expect("list").len(), 1);
        assert!(db.get_recipe(&r1.id).expect("r1 rolled back").is_none());

        db.connection()
            .execute_batch("DROP TRIGGER temp.fail_second_recipe;")
            .expect("drop trigger");

        // 3. Reintento con resolución completa importa las 3 recetas una sola vez.
        let outcomes = db
            .import_shared_recipes_batch(&[
                (shared_input(r1.clone(), "Ana"), None),
                (
                    shared_input(r2_conflict, "Ana"),
                    Some(ImportResolution::SaveAsFamilyVariant),
                ),
                (shared_input(r3.clone(), "Ana"), None),
            ])
            .expect("retry succeeds atomically");
        assert_eq!(outcomes.len(), 3);
        assert_eq!(db.list_active_recipes().expect("list").len(), 4);
    }

    #[test]
    fn linked_browser_saved_before_v5_is_migrated_and_keeps_pending_revocation() {
        let dir = std::env::temp_dir().join(format!("linked-browsers-v5-{}", new_uuid_v7()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("recetario.sqlite");

        {
            // Base de datos tal como la dejaba la versión anterior: esquema 4 y la tabla sin la
            // columna nueva.
            let conn = rusqlite::Connection::open(&path).expect("open raw");
            conn.execute_batch(
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL);",
            )
            .expect("migrations table");
            for sql in [
                include_str!("migrations.sql"),
                include_str!("migrations_v2.sql"),
                include_str!("migrations_v3.sql"),
                include_str!("migrations_v4.sql"),
            ] {
                conn.execute_batch(sql).expect("migration");
            }
            conn.execute_batch(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, 1), (2, 1), (3, 1), (4, 1);
                 CREATE TABLE linked_browsers (
                    channel_id TEXT PRIMARY KEY, device_label TEXT NOT NULL,
                    relay_base_url TEXT NOT NULL, sync_key_b64 TEXT NOT NULL,
                    revoke_secret_b64 TEXT NOT NULL, paired_at_unix INTEGER NOT NULL,
                    last_synced_seq INTEGER NOT NULL DEFAULT 1,
                    last_pulled_seq INTEGER NOT NULL DEFAULT 0,
                    revoked INTEGER NOT NULL DEFAULT 0
                 );
                 INSERT INTO linked_browsers
                    VALUES ('ch-v4', 'Firefox Casa', 'https://cocinametu.es', 'k', 's', 1, 1, 0, 0);",
            )
            .expect("v4 data");
        }

        {
            let mut db = Database::open(&path).expect("open and migrate");
            let list = db.list_linked_browsers().expect("list");
            assert_eq!(list.len(), 1);
            assert!(!list[0].revoked);
            assert!(!list[0].revocation_pending);
            db.mark_linked_browser_revocation_pending("ch-v4")
                .expect("pending");
        }

        let mut reopened = Database::open(&path).expect("reopen");
        let list = reopened.list_linked_browsers().expect("list");
        assert!(list[0].revocation_pending);
        assert!(!list[0].revoked);

        reopened
            .mark_linked_browser_revoked("ch-v4")
            .expect("revoke");
        let list = reopened.list_linked_browsers().expect("list");
        assert!(list[0].revoked);
        assert!(!list[0].revocation_pending);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn database_at_v5_gains_the_sync_conflicts_table() {
        let dir = std::env::temp_dir().join(format!("sync-conflicts-v6-{}", new_uuid_v7()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("recetario.sqlite");
        {
            let db = Database::open(&path).expect("open");
            db.conn
                .execute_batch(
                    "DROP TABLE sync_conflicts; DELETE FROM schema_migrations WHERE version >= 6;",
                )
                .expect("back to v5");
        }

        let mut db = Database::open(&path).expect("migrate");
        db.record_pulled_sync(
            "ch",
            1,
            1,
            &[SyncConflictChange::Keep {
                device_label: "Firefox Casa".to_string(),
                recipe: Box::new(croquetas()),
                cover_webp: None,
            }],
        )
        .expect("record");
        assert_eq!(db.list_sync_conflicts().expect("list").len(), 1);
        // Si se desconecta el ordenador, sus cambios siguen pendientes; si lo desconecta el móvil, no.
        db.mark_linked_browser_revoked("ch").expect("revoke");
        assert_eq!(db.list_sync_conflicts().expect("list").len(), 1);
        db.mark_linked_browser_revocation_pending("ch")
            .expect("disconnect from the phone");
        assert!(db.list_sync_conflicts().expect("list").is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn linked_browsers_survive_reopen_and_track_pulled_seq() {
        let dir = std::env::temp_dir().join(format!("linked-browsers-{}", new_uuid_v7()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("recetario.sqlite");

        {
            let mut db = Database::open(&path).expect("open db");
            let row = LinkedBrowserRow {
                channel_id: "ch-test-01".to_string(),
                device_label: "Firefox Casa".to_string(),
                relay_base_url: "https://cocinametu.es".to_string(),
                sync_key_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
                revoke_secret_b64: "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB".to_string(),
                paired_at_unix: 1_735_640_000,
                last_synced_seq: 1,
                last_pulled_seq: 1,
                revoked: false,
                revocation_pending: false,
            };
            db.upsert_linked_browser(&row).expect("upsert");
            db.update_linked_browser_pulled_seq("ch-test-01", 7)
                .expect("update pulled seq");
        }

        {
            let mut reopened = Database::open(&path).expect("reopen");
            let list = reopened.list_linked_browsers().expect("list");
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].channel_id, "ch-test-01");
            assert_eq!(list[0].device_label, "Firefox Casa");
            assert_eq!(list[0].last_pulled_seq, 7);
            assert!(!list[0].revoked);

            reopened
                .mark_linked_browser_revoked("ch-test-01")
                .expect("revoke");
        }

        let reopened2 = Database::open(&path).expect("reopen 2");
        let list2 = reopened2.list_linked_browsers().expect("list 2");
        assert!(list2[0].revoked);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_delta_counters_survive_reopen_and_never_go_back() {
        let dir = std::env::temp_dir().join(format!(
            "cocinametu-counters-{}",
            recetario_domain::new_uuid_v7()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("db.sqlite");
        {
            let mut db = Database::open(&path).expect("open");
            assert_eq!(db.reserve_sync_send_counter("ch").expect("reserva"), 2);
            assert_eq!(db.reserve_sync_send_counter("ch").expect("reserva"), 3);
            db.set_sync_accepted_counter("ch", 5).expect("aceptado");
            db.set_sync_accepted_counter("ch", 4).expect("anterior");
        }
        {
            let mut db = Database::open(&path).expect("reopen");
            assert_eq!(db.sync_accepted_counter("ch").expect("aceptado"), 5);
            assert_eq!(db.reserve_sync_send_counter("ch").expect("reserva"), 4);
            db.release_sync_send_counter("ch", 4).expect("devolver");
            db.release_sync_send_counter("ch", 2).expect("sin efecto");
            assert_eq!(db.reserve_sync_send_counter("ch").expect("reserva"), 4);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_sync_outbox_coalesces_and_acks_by_revision() {
        let mut db = Database::open_in_memory().expect("db");
        let channels = vec!["ch-1".to_string(), "ch-2".to_string()];

        db.enqueue_sync_change_for_channels(&channels, "rec-a", PendingSyncOp::Upsert)
            .expect("upsert 1");
        db.enqueue_sync_change_for_channels(&channels, "rec-a", PendingSyncOp::Upsert)
            .expect("upsert 2");
        db.enqueue_sync_change_for_channels(&channels, "rec-b", PendingSyncOp::Delete)
            .expect("delete b");

        let pending_1 = db.list_pending_sync_outbox("ch-1").expect("list ch-1");
        assert_eq!(pending_1.len(), 2);
        let rec_a = pending_1
            .iter()
            .find(|r| r.recipe_id == "rec-a")
            .expect("rec-a");
        assert_eq!(rec_a.op, PendingSyncOp::Upsert);
        assert_eq!(rec_a.revision, 2);

        // Si llega una edición posterior (revision=3), confirmar revision=2 no la borra.
        db.enqueue_sync_change_for_channels(&["ch-1".to_string()], "rec-a", PendingSyncOp::Upsert)
            .expect("upsert 3");
        db.ack_pending_sync_outbox("ch-1", &[("rec-a".to_string(), 2)])
            .expect("stale ack");
        let still_pending = db
            .list_pending_sync_outbox("ch-1")
            .expect("list after stale");
        assert_eq!(still_pending.len(), 2);
        assert_eq!(
            still_pending
                .iter()
                .find(|r| r.recipe_id == "rec-a")
                .expect("rec-a")
                .revision,
            3
        );

        // Confirmar con la revisión actual sí la limpia.
        db.ack_pending_sync_outbox(
            "ch-1",
            &[("rec-a".to_string(), 3), ("rec-b".to_string(), 1)],
        )
        .expect("current ack");
        assert!(db
            .list_pending_sync_outbox("ch-1")
            .expect("empty")
            .is_empty());
        assert_eq!(db.list_pending_sync_outbox("ch-2").expect("ch-2").len(), 2);
    }

    #[test]
    fn collaborative_mailboxes_survive_reopen_and_lookup_is_case_insensitive() {
        let dir = std::env::temp_dir().join(format!("mailboxes-db-{}", new_uuid_v7()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("recetario.sqlite");

        {
            let mut db = Database::open(&path).expect("open");
            db.upsert_collaborative_mailbox(&CollaborativeMailboxRow {
                box_id: "Libro-Abuela".to_string(),
                relay_base_url: "https://cocinametu.es".to_string(),
                secret_seed_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
                owner_token_b64: "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB".to_string(),
                invite_url: "https://cocinametu.es/m/Libro-Abuela#hash".to_string(),
                created_at: 1_735_700_000,
            })
            .expect("upsert");
        }

        let reopened = Database::open(&path).expect("reopen");
        let found = reopened
            .get_collaborative_mailbox("libro-abuela")
            .expect("get")
            .expect("exists");
        assert_eq!(found.box_id, "Libro-Abuela");
        assert_eq!(
            reopened.list_collaborative_mailboxes().expect("list").len(),
            1
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
