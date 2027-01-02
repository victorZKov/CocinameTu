//! Buzones compartidos en el móvil (`BUZONES_SPEC.md` §3): buzones, recetas que están en ellos y avisos.
//!
//! Las recetas ajenas están en las tablas de recetas normales. Una receta es de solo lectura si alguna
//! fila de `space_recipes` que apunta a ella es de otra persona o está separada (`detached`).

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use recetario_domain::{new_uuid_v7, RecipeDocV1};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};

use crate::{current_unix_timestamp, Database, DbError, SaveRecipeInput, StoredRecipe};

/// Colores distintos que puede tener la marca de un buzón.
pub const SPACE_COLORS: u8 = 6;
/// Los avisos informativos se borran pasado este tiempo.
pub const SPACE_NOTICE_TTL_SECS: i64 = 30 * 24 * 3600;

macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }

        impl FromStr for $name {
            type Err = DbError;
            fn from_str(raw: &str) -> Result<Self, DbError> {
                match raw {
                    $($text => Ok(Self::$variant),)+
                    other => Err(DbError::Sqlite(format!(
                        "valor desconocido para {}: {other}", stringify!($name)
                    ))),
                }
            }
        }
    };
}

text_enum!(
    /// Situación de esta persona en un buzón.
    SpaceStatus {
        Waiting => "waiting",
        Active => "active",
        Rejected => "rejected",
        Left => "left",
        Removed => "removed",
        Closed => "closed",
    }
);

text_enum!(SpaceNoticeKind {
    JoinRequest => "join_request",
    Admitted => "admitted",
    Rejected => "rejected",
    NewRecipes => "new_recipes",
    MemberJoined => "member_joined",
    MemberLeft => "member_left",
    BecameAdmin => "became_admin",
    Removed => "removed",
    Closed => "closed",
});

text_enum!(
    /// Cambio de una receta que falta por enviar.
    SpacePendingOp {
        Put => "put",
        Retire => "retire",
    }
);

text_enum!(
    /// Si el contenido de la cabecera vigente está guardado en este móvil.
    SpaceContent {
        Stored => "stored",
        Missing => "missing",
        Unreadable => "unreadable",
    }
);

/// Buzón guardado. No implementa `Debug` porque contiene claves privadas.
#[derive(Clone)]
pub struct SpaceRow {
    pub space_id: String,
    pub relay_base_url: String,
    pub identity_b64: String,
    pub keys_json: String,
    pub state_json: Option<String>,
    pub name: String,
    pub my_name: String,
    pub color: u8,
    pub status: SpaceStatus,
    pub admin: bool,
    pub muted: bool,
    pub caught_up: bool,
    pub recipes_cursor: u64,
    pub invite_secret_b64: Option<String>,
    pub genesis_hash_b64: Option<String>,
    pub unsent_genesis_json: Option<String>,
    pub requests_json: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceRecipeRow {
    pub space_id: String,
    pub space_recipe_id: String,
    pub recipe_id: Option<String>,
    pub mine: bool,
    pub detached: bool,
    pub author_name: String,
    pub header_json: Option<String>,
    pub content: SpaceContent,
    pub announce: bool,
    pub pending: Option<SpacePendingOp>,
    pub revision: i64,
    pub inflight_json: Option<String>,
    pub inflight_revision: i64,
}

/// Valoración, receta de la que es variante, contenido y autor de la versión que se sustituye.
type PreviousContent = (Option<u8>, Option<String>, String, Option<String>);

/// Aviso que hay que crear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSpaceNotice {
    pub kind: SpaceNoticeKind,
    pub person: Option<String>,
    pub member_id: Option<String>,
    pub at: i64,
}

/// Resultado de aplicar apuntes del registro.
pub struct SpaceLogUpdate {
    pub state_json: String,
    pub keys_json: String,
    pub name: String,
    pub admin: bool,
    pub status: SpaceStatus,
    pub notices: Vec<NewSpaceNotice>,
}

/// Aviso tal como lo muestra la pantalla «Avisos» (`BUZONES_SPEC.md` §3.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceNotice {
    pub id: String,
    pub space_id: String,
    pub space_name: String,
    pub kind: SpaceNoticeKind,
    pub person: Option<String>,
    pub count: u32,
    pub recipe_id: Option<String>,
    pub member_id: Option<String>,
    pub at: i64,
    pub seen: bool,
}

/// Marca de un buzón en una receta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeSpaceMark {
    pub space_id: String,
    pub name: String,
    pub color: u8,
    pub author_name: String,
    pub mine: bool,
    pub can_retire: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecipeSpaces {
    pub marks: Vec<RecipeSpaceMark>,
    pub read_only: bool,
}

/// Recetas de un buzón y cambios sin enviar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpaceCounts {
    pub recipes: u32,
    pub unsent: u32,
}

const SPACE_COLUMNS: &str = "space_id, relay_base_url, identity_b64, keys_json, state_json, name,
    my_name, color, status, admin, muted, caught_up, recipes_cursor, invite_secret_b64,
    genesis_hash_b64, unsent_genesis_json, requests_json, created_at";

const SPACE_RECIPE_COLUMNS: &str = "space_id, space_recipe_id, recipe_id, mine, detached,
    author_name, header_json, content, announce, pending, revision, inflight_json,
    inflight_revision";

fn number<T, U>(value: T, column: &str) -> Result<U, DbError>
where
    U: TryFrom<T>,
    U::Error: std::fmt::Display,
{
    U::try_from(value).map_err(|err| DbError::NumericConversion {
        column: column.to_string(),
        detail: err.to_string(),
    })
}

fn decode_space(row: &Row<'_>) -> Result<SpaceRow, DbError> {
    Ok(SpaceRow {
        space_id: row.get(0)?,
        relay_base_url: row.get(1)?,
        identity_b64: row.get(2)?,
        keys_json: row.get(3)?,
        state_json: row.get(4)?,
        name: row.get(5)?,
        my_name: row.get(6)?,
        color: row.get(7)?,
        status: row.get::<_, String>(8)?.parse()?,
        admin: row.get(9)?,
        muted: row.get(10)?,
        caught_up: row.get(11)?,
        recipes_cursor: number(row.get::<_, i64>(12)?, "recipes_cursor")?,
        invite_secret_b64: row.get(13)?,
        genesis_hash_b64: row.get(14)?,
        unsent_genesis_json: row.get(15)?,
        requests_json: row.get(16)?,
        created_at: row.get(17)?,
    })
}

fn decode_space_recipe(row: &Row<'_>) -> Result<SpaceRecipeRow, DbError> {
    Ok(SpaceRecipeRow {
        space_id: row.get(0)?,
        space_recipe_id: row.get(1)?,
        recipe_id: row.get(2)?,
        mine: row.get(3)?,
        detached: row.get(4)?,
        author_name: row.get(5)?,
        header_json: row.get(6)?,
        content: row.get::<_, String>(7)?.parse()?,
        announce: row.get(8)?,
        pending: row
            .get::<_, Option<String>>(9)?
            .map(|raw| raw.parse())
            .transpose()?,
        revision: row.get(10)?,
        inflight_json: row.get(11)?,
        inflight_revision: row.get(12)?,
    })
}

fn load_space(conn: &Connection, space_id: &str) -> Result<Option<SpaceRow>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SPACE_COLUMNS} FROM spaces WHERE space_id = ?1"
    ))?;
    let mut rows = stmt.query(params![space_id])?;
    rows.next()?.map(decode_space).transpose()
}

fn load_space_recipe(
    conn: &Connection,
    space_id: &str,
    space_recipe_id: &str,
) -> Result<Option<SpaceRecipeRow>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SPACE_RECIPE_COLUMNS} FROM space_recipes
         WHERE space_id = ?1 AND space_recipe_id = ?2"
    ))?;
    let mut rows = stmt.query(params![space_id, space_recipe_id])?;
    rows.next()?.map(decode_space_recipe).transpose()
}

fn upsert_space_recipe(tx: &Transaction<'_>, row: &SpaceRecipeRow) -> Result<(), DbError> {
    tx.execute(
        &format!(
            "INSERT INTO space_recipes ({SPACE_RECIPE_COLUMNS})
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(space_id, space_recipe_id) DO UPDATE SET
                recipe_id = excluded.recipe_id,
                mine = excluded.mine,
                detached = excluded.detached,
                author_name = excluded.author_name,
                header_json = excluded.header_json,
                content = excluded.content,
                announce = excluded.announce,
                pending = excluded.pending,
                revision = excluded.revision,
                inflight_json = excluded.inflight_json,
                inflight_revision = excluded.inflight_revision"
        ),
        params![
            row.space_id,
            row.space_recipe_id,
            row.recipe_id,
            row.mine,
            row.detached,
            row.author_name,
            row.header_json,
            row.content.as_str(),
            row.announce,
            row.pending.map(SpacePendingOp::as_str),
            row.revision,
            row.inflight_json,
            row.inflight_revision,
        ],
    )?;
    Ok(())
}

/// Borra del móvil la receta que dejaba de estar en un buzón si no es del usuario ni está en otro.
/// Devuelve si la ha borrado. La fila del buzón ya no tiene que apuntar a ella.
fn drop_unlinked_recipe(
    tx: &Transaction<'_>,
    recipe_id: &str,
    owned: bool,
) -> Result<bool, DbError> {
    if owned
        || tx
            .query_row(
                "SELECT 1 FROM space_recipes WHERE recipe_id = ?1 LIMIT 1",
                params![recipe_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some()
    {
        return Ok(false);
    }
    // Ingredientes, pasos, fotos, historial y vector se borran en cascada.
    tx.execute(
        "DELETE FROM recipes_fts WHERE recipe_id = ?1",
        params![recipe_id],
    )?;
    tx.execute("DELETE FROM recipes WHERE id = ?1", params![recipe_id])?;
    Ok(true)
}

fn insert_notice(
    tx: &Transaction<'_>,
    space_id: &str,
    notice: &NewSpaceNotice,
) -> Result<(), DbError> {
    tx.execute(
        "INSERT INTO space_notices (id, space_id, kind, person, member_id, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            new_uuid_v7(),
            space_id,
            notice.kind.as_str(),
            notice.person,
            notice.member_id,
            notice.at
        ],
    )?;
    Ok(())
}

/// Las recetas nuevas de una misma persona se juntan en un aviso mientras no se haya visto.
fn announce_recipe(
    tx: &Transaction<'_>,
    space_id: &str,
    author_name: &str,
    recipe_id: &str,
    at: i64,
) -> Result<(), DbError> {
    let grouped = tx.execute(
        "UPDATE space_notices SET count = count + 1, recipe_id = NULL, at = ?3
         WHERE space_id = ?1 AND kind = 'new_recipes' AND person = ?2 AND seen = 0",
        params![space_id, author_name, at],
    )?;
    if grouped == 0 {
        tx.execute(
            "INSERT INTO space_notices (id, space_id, kind, person, recipe_id, at)
             VALUES (?1, ?2, 'new_recipes', ?3, ?4, ?5)",
            params![new_uuid_v7(), space_id, author_name, recipe_id, at],
        )?;
    }
    Ok(())
}

/// Deja de estar en el buzón: borra las recetas ajenas, las claves y lo que estaba por enviar.
/// Devuelve los `id` de las recetas borradas del móvil.
fn end_membership(
    tx: &Transaction<'_>,
    space_id: &str,
    status: SpaceStatus,
) -> Result<Vec<String>, DbError> {
    let linked: Vec<(String, bool)> = {
        let mut stmt = tx.prepare(
            "SELECT recipe_id, mine = 1 AND detached = 0 FROM space_recipes
             WHERE space_id = ?1 AND recipe_id IS NOT NULL",
        )?;
        let rows = stmt.query_map(params![space_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    tx.execute(
        "DELETE FROM space_recipes WHERE space_id = ?1",
        params![space_id],
    )?;
    let mut deleted = Vec::new();
    for (recipe_id, owned) in linked {
        if drop_unlinked_recipe(tx, &recipe_id, owned)? {
            deleted.push(recipe_id);
        }
    }
    tx.execute(
        "DELETE FROM space_notices WHERE space_id = ?1 AND kind = 'join_request'",
        params![space_id],
    )?;
    tx.execute(
        "UPDATE spaces SET status = ?2, identity_b64 = '', keys_json = '{}', state_json = NULL,
                admin = 0, caught_up = 0, recipes_cursor = 0, invite_secret_b64 = NULL,
                genesis_hash_b64 = NULL, unsent_genesis_json = NULL, requests_json = '[]'
         WHERE space_id = ?1",
        params![space_id, status.as_str()],
    )?;
    Ok(deleted)
}

/// Impide cambiar una receta de solo lectura.
pub(crate) fn ensure_recipe_editable(conn: &Connection, recipe_id: &str) -> Result<(), DbError> {
    if is_read_only(conn, recipe_id)? {
        return Err(DbError::ReadOnlyRecipe(recipe_id.to_string()));
    }
    Ok(())
}

pub(crate) fn is_read_only(conn: &Connection, recipe_id: &str) -> Result<bool, DbError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM space_recipes
             WHERE recipe_id = ?1 AND (mine = 0 OR detached = 1) LIMIT 1",
            params![recipe_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Anota que hay que volver a enviar la receta a los buzones en los que está.
pub(crate) fn mark_recipe_changed(conn: &Connection, recipe_id: &str) -> Result<usize, DbError> {
    Ok(conn.execute(
        "UPDATE space_recipes SET pending = 'put', revision = revision + 1 WHERE recipe_id = ?1",
        params![recipe_id],
    )?)
}

impl Database {
    /// Guarda un buzón nuevo o sustituye todos los datos del que ya existía con ese identificador.
    pub fn save_space(&mut self, space: &SpaceRow) -> Result<(), DbError> {
        self.conn.execute(
            &format!(
                "INSERT INTO spaces ({SPACE_COLUMNS})
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
                 ON CONFLICT(space_id) DO UPDATE SET
                    relay_base_url = excluded.relay_base_url,
                    identity_b64 = excluded.identity_b64,
                    keys_json = excluded.keys_json,
                    state_json = excluded.state_json,
                    name = excluded.name,
                    my_name = excluded.my_name,
                    color = excluded.color,
                    status = excluded.status,
                    admin = excluded.admin,
                    muted = excluded.muted,
                    caught_up = excluded.caught_up,
                    recipes_cursor = excluded.recipes_cursor,
                    invite_secret_b64 = excluded.invite_secret_b64,
                    genesis_hash_b64 = excluded.genesis_hash_b64,
                    unsent_genesis_json = excluded.unsent_genesis_json,
                    requests_json = excluded.requests_json,
                    created_at = excluded.created_at"
            ),
            params![
                space.space_id,
                space.relay_base_url,
                space.identity_b64,
                space.keys_json,
                space.state_json,
                space.name,
                space.my_name,
                space.color,
                space.status.as_str(),
                space.admin,
                space.muted,
                space.caught_up,
                number::<_, i64>(space.recipes_cursor, "recipes_cursor")?,
                space.invite_secret_b64,
                space.genesis_hash_b64,
                space.unsent_genesis_json,
                space.requests_json,
                space.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_space(&self, space_id: &str) -> Result<Option<SpaceRow>, DbError> {
        load_space(&self.conn, space_id)
    }

    /// Buzones por orden de entrada, incluidos aquellos en los que ya no se está.
    pub fn list_spaces(&self) -> Result<Vec<SpaceRow>, DbError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SPACE_COLUMNS} FROM spaces ORDER BY created_at, space_id"
        ))?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(decode_space(row)?);
        }
        Ok(out)
    }

    /// Color menos usado entre los buzones guardados.
    pub fn next_space_color(&self) -> Result<u8, DbError> {
        let mut used = [0_u32; SPACE_COLORS as usize];
        for space in self.list_spaces()? {
            if let Some(count) = used.get_mut(usize::from(space.color)) {
                *count += 1;
            }
        }
        Ok((0..SPACE_COLORS)
            .min_by_key(|color| used[usize::from(*color)])
            .unwrap_or(0))
    }

    /// Quita el buzón de la lista, con sus avisos. Devuelve las recetas ajenas borradas del móvil.
    pub fn delete_space(&mut self, space_id: &str) -> Result<Vec<String>, DbError> {
        let tx = self.conn.transaction()?;
        let deleted = end_membership(&tx, space_id, SpaceStatus::Left)?;
        tx.execute("DELETE FROM spaces WHERE space_id = ?1", params![space_id])?;
        tx.commit()?;
        Ok(deleted)
    }

    pub fn set_space_muted(&mut self, space_id: &str, muted: bool) -> Result<bool, DbError> {
        Ok(self.conn.execute(
            "UPDATE spaces SET muted = ?2 WHERE space_id = ?1",
            params![space_id, muted],
        )? > 0)
    }

    /// El servidor ha confirmado que el buzón creado en este móvil existe.
    pub fn confirm_space_created(&mut self, space_id: &str) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE spaces SET unsent_genesis_json = NULL WHERE space_id = ?1",
            params![space_id],
        )?;
        Ok(())
    }

    /// Guarda el estado del registro, las claves y los avisos en una transacción. Si `status` indica
    /// que ya no se está en el buzón, borra además las recetas ajenas y devuelve sus `id`.
    pub fn apply_space_log(
        &mut self,
        space_id: &str,
        update: &SpaceLogUpdate,
    ) -> Result<Vec<String>, DbError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE spaces SET state_json = ?2, keys_json = ?3, name = ?4, admin = ?5, status = ?6,
                    invite_secret_b64 = CASE WHEN ?6 = 'waiting' THEN invite_secret_b64 END,
                    requests_json = CASE WHEN ?5 THEN requests_json ELSE '[]' END
             WHERE space_id = ?1",
            params![
                space_id,
                update.state_json,
                update.keys_json,
                update.name,
                update.admin,
                update.status.as_str()
            ],
        )?;
        if !update.admin {
            tx.execute(
                "DELETE FROM space_notices WHERE space_id = ?1 AND kind = 'join_request'",
                params![space_id],
            )?;
        }
        for notice in &update.notices {
            insert_notice(&tx, space_id, notice)?;
        }
        let deleted = match update.status {
            SpaceStatus::Waiting | SpaceStatus::Active => Vec::new(),
            ended => end_membership(&tx, space_id, ended)?,
        };
        tx.commit()?;
        Ok(deleted)
    }

    /// Deja de estar en el buzón sin que haya un apunte que lo diga. Devuelve las recetas borradas.
    pub fn end_space(
        &mut self,
        space_id: &str,
        status: SpaceStatus,
    ) -> Result<Vec<String>, DbError> {
        let tx = self.conn.transaction()?;
        let deleted = end_membership(&tx, space_id, status)?;
        tx.commit()?;
        Ok(deleted)
    }

    /// No se ha aceptado la petición de entrada.
    pub fn reject_space(&mut self, space_id: &str, at: i64) -> Result<(), DbError> {
        let tx = self.conn.transaction()?;
        end_membership(&tx, space_id, SpaceStatus::Rejected)?;
        insert_notice(
            &tx,
            space_id,
            &NewSpaceNotice {
                kind: SpaceNoticeKind::Rejected,
                person: None,
                member_id: None,
                at,
            },
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Guarda las peticiones sin contestar. Crea el aviso de las nuevas y quita el de las contestadas.
    /// `people` son los pares identificador y nombre de quienes esperan.
    pub fn set_space_requests(
        &mut self,
        space_id: &str,
        requests_json: &str,
        people: &[(String, String)],
        at: i64,
    ) -> Result<(), DbError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE spaces SET requests_json = ?2 WHERE space_id = ?1",
            params![space_id, requests_json],
        )?;
        let known: HashSet<String> = {
            let mut stmt = tx.prepare(
                "SELECT member_id FROM space_notices
                 WHERE space_id = ?1 AND kind = 'join_request' AND member_id IS NOT NULL",
            )?;
            let rows = stmt.query_map(params![space_id], |row| row.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        for gone in known
            .iter()
            .filter(|id| !people.iter().any(|(member_id, _)| member_id == *id))
        {
            tx.execute(
                "DELETE FROM space_notices
                 WHERE space_id = ?1 AND kind = 'join_request' AND member_id = ?2",
                params![space_id, gone],
            )?;
        }
        for (member_id, name) in people.iter().filter(|(id, _)| !known.contains(id)) {
            insert_notice(
                &tx,
                space_id,
                &NewSpaceNotice {
                    kind: SpaceNoticeKind::JoinRequest,
                    person: Some(name.clone()),
                    member_id: Some(member_id.clone()),
                    at,
                },
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Recetas de los buzones
    // -----------------------------------------------------------------------

    pub fn get_space_recipe(
        &self,
        space_id: &str,
        space_recipe_id: &str,
    ) -> Result<Option<SpaceRecipeRow>, DbError> {
        load_space_recipe(&self.conn, space_id, space_recipe_id)
    }

    /// Todas las filas de un buzón, incluidas las de recetas retiradas.
    pub fn list_space_recipes(&self, space_id: &str) -> Result<Vec<SpaceRecipeRow>, DbError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SPACE_RECIPE_COLUMNS} FROM space_recipes WHERE space_id = ?1 ORDER BY rowid"
        ))?;
        let mut rows = stmt.query(params![space_id])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(decode_space_recipe(row)?);
        }
        Ok(out)
    }

    pub fn space_counts(&self, space_id: &str) -> Result<SpaceCounts, DbError> {
        self.conn
            .query_row(
                "SELECT COUNT(recipe_id), COUNT(pending) FROM space_recipes WHERE space_id = ?1",
                params![space_id],
                |row| {
                    Ok(SpaceCounts {
                        recipes: row.get(0)?,
                        unsent: row.get(1)?,
                    })
                },
            )
            .map_err(DbError::from)
    }

    /// Guarda las filas que cambian con una página de cabeceras y avanza el cursor en la misma
    /// transacción. `None` si el cursor guardado ya no es `expected_cursor`: la página no se aplica.
    /// Devuelve los `id` de las recetas borradas del móvil.
    pub fn apply_space_headers(
        &mut self,
        space_id: &str,
        expected_cursor: u64,
        cursor: u64,
        caught_up: bool,
        rows: &[SpaceRecipeRow],
    ) -> Result<Option<Vec<String>>, DbError> {
        let tx = self.conn.transaction()?;
        let moved = tx.execute(
            "UPDATE spaces SET recipes_cursor = ?3, caught_up = MAX(caught_up, ?4)
             WHERE space_id = ?1 AND recipes_cursor = ?2 AND status = 'active'",
            params![
                space_id,
                number::<_, i64>(expected_cursor, "recipes_cursor")?,
                number::<_, i64>(cursor, "recipes_cursor")?,
                caught_up
            ],
        )?;
        if moved == 0 {
            return Ok(None);
        }
        let mut deleted = Vec::new();
        for row in rows {
            let previous = load_space_recipe(&tx, space_id, &row.space_recipe_id)?;
            upsert_space_recipe(&tx, row)?;
            if let Some((recipe_id, owned)) = previous.and_then(|old| {
                let owned = old.mine && !old.detached;
                old.recipe_id
                    .filter(|id| row.recipe_id.as_ref() != Some(id))
                    .map(|id| (id, owned))
            }) {
                if drop_unlinked_recipe(&tx, &recipe_id, owned)? {
                    deleted.push(recipe_id);
                }
            }
        }
        tx.commit()?;
        Ok(Some(deleted))
    }

    /// Guarda el contenido descargado de una receta del buzón. `None` si entretanto ha llegado otra
    /// versión o ya no hace falta. Conserva la valoración y las veces cocinada. El segundo valor
    /// indica si la receta no estaba en el móvil.
    pub fn save_space_recipe_content(
        &mut self,
        space_id: &str,
        space_recipe_id: &str,
        header_json: &str,
        input: &SaveRecipeInput,
    ) -> Result<Option<(StoredRecipe, bool)>, DbError> {
        let tx = self.conn.transaction()?;
        let Some(mut row) = load_space_recipe(&tx, space_id, space_recipe_id)?.filter(|row| {
            row.header_json.as_deref() == Some(header_json) && row.content == SpaceContent::Missing
        }) else {
            return Ok(None);
        };
        // Quien llama elige el `id` local; si la fila ya tenía uno, no puede cambiar.
        if row.recipe_id.as_ref().is_some_and(|id| *id != input.doc.id) {
            return Ok(None);
        }
        let now = input.timestamp_unix.unwrap_or_else(current_unix_timestamp);
        let existing: Option<PreviousContent> = tx
            .query_row(
                "SELECT family_rating, variant_of_recipe_id, raw_json, shared_by FROM recipes
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![input.doc.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let is_new = existing.is_none();
        let mut input = input.clone();
        let mut own_change = false;
        if let Some((rating, variant_of, raw_json, shared_by)) = existing {
            input.family_rating = rating;
            input.variant_of_recipe_id = variant_of;
            if row.mine {
                let old: RecipeDocV1 = serde_json::from_str(&raw_json)?;
                own_change = !old.has_same_content_ignoring_ids(&input.doc);
                input.shared_by = shared_by.clone();
            }
            if own_change {
                tx.execute(
                    "INSERT INTO recipe_history (id, recipe_id, raw_json, shared_by, reason, replaced_at)
                     VALUES (?1, ?2, ?3, ?4, 'space_update', ?5)",
                    params![new_uuid_v7(), input.doc.id, raw_json, shared_by, now],
                )?;
            }
        }
        let stored = Self::write_recipe_in_tx(&tx, &input)?;
        if own_change {
            // La versión descargada de una receta propia hay que enviarla a los otros buzones.
            tx.execute(
                "UPDATE space_recipes SET pending = 'put', revision = revision + 1
                 WHERE recipe_id = ?1 AND space_id != ?2",
                params![input.doc.id, space_id],
            )?;
        }
        let muted: bool = tx.query_row(
            "SELECT muted FROM spaces WHERE space_id = ?1",
            params![space_id],
            |r| r.get(0),
        )?;
        if row.announce && is_new && !row.mine && !muted {
            announce_recipe(&tx, space_id, &row.author_name, &input.doc.id, now)?;
        }
        row.recipe_id = Some(input.doc.id.clone());
        row.content = SpaceContent::Stored;
        row.announce = false;
        upsert_space_recipe(&tx, &row)?;
        tx.commit()?;
        Ok(Some((stored, is_new)))
    }

    /// Une una receta propia que ya está en el móvil con la que tiene el servidor, sin escribirla.
    pub fn link_own_space_recipe(
        &mut self,
        space_id: &str,
        space_recipe_id: &str,
        header_json: &str,
        recipe_id: &str,
    ) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE space_recipes SET recipe_id = ?4, content = 'stored', announce = 0
             WHERE space_id = ?1 AND space_recipe_id = ?2 AND header_json = ?3 AND mine = 1
               AND recipe_id IS NULL",
            params![space_id, space_recipe_id, header_json, recipe_id],
        )?;
        Ok(())
    }

    /// El contenido firmado no se puede leer: no se vuelve a pedir hasta que haya otra versión.
    pub fn mark_space_recipe_unreadable(
        &mut self,
        space_id: &str,
        space_recipe_id: &str,
        header_json: &str,
    ) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE space_recipes SET content = 'unreadable'
             WHERE space_id = ?1 AND space_recipe_id = ?2 AND header_json = ?3",
            params![space_id, space_recipe_id, header_json],
        )?;
        Ok(())
    }

    /// Pone una receta propia en un buzón y la deja pendiente de enviar. No hace nada si ya estaba.
    pub fn put_recipe_in_space(
        &mut self,
        space_id: &str,
        recipe_id: &str,
        space_recipe_id: &str,
    ) -> Result<(), DbError> {
        let tx = self.conn.transaction()?;
        ensure_recipe_editable(&tx, recipe_id)?;
        let exists = tx
            .query_row(
                "SELECT 1 FROM recipes WHERE id = ?1 AND deleted_at IS NULL",
                params![recipe_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists {
            return Err(DbError::RecipeNotFound(recipe_id.to_string()));
        }
        tx.execute(
            "INSERT INTO space_recipes (space_id, space_recipe_id, recipe_id, mine, author_name, pending)
             SELECT space_id, ?2, ?3, 1, my_name, 'put' FROM spaces
             WHERE space_id = ?1 AND status = 'active'
               AND NOT EXISTS (SELECT 1 FROM space_recipes WHERE space_id = ?1 AND recipe_id = ?3)",
            params![space_id, space_recipe_id, recipe_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Quita una receta de un buzón y deja la retirada pendiente de enviar. Si no es del usuario y no
    /// está en otro buzón, la borra del móvil: devuelve su `id`.
    pub fn retire_recipe_from_space(
        &mut self,
        space_id: &str,
        recipe_id: &str,
    ) -> Result<Option<String>, DbError> {
        let tx = self.conn.transaction()?;
        let space_recipe_id: Option<String> = tx
            .query_row(
                "SELECT space_recipe_id FROM space_recipes WHERE space_id = ?1 AND recipe_id = ?2",
                params![space_id, recipe_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(row) = space_recipe_id
            .map(|id| load_space_recipe(&tx, space_id, &id))
            .transpose()?
            .flatten()
        else {
            return Ok(None);
        };
        if row.header_json.is_none() && row.inflight_json.is_none() {
            tx.execute(
                "DELETE FROM space_recipes WHERE space_id = ?1 AND space_recipe_id = ?2",
                params![space_id, row.space_recipe_id],
            )?;
        } else {
            tx.execute(
                "UPDATE space_recipes SET recipe_id = NULL, pending = 'retire',
                        revision = revision + 1, content = 'stored', announce = 0
                 WHERE space_id = ?1 AND space_recipe_id = ?2",
                params![space_id, row.space_recipe_id],
            )?;
        }
        let deleted = drop_unlinked_recipe(&tx, recipe_id, row.mine && !row.detached)?;
        tx.commit()?;
        Ok(deleted.then(|| recipe_id.to_string()))
    }

    /// Guarda la cabecera que se va a enviar, para reconocerla si se pierde la respuesta.
    pub fn note_space_recipe_sending(
        &mut self,
        space_id: &str,
        space_recipe_id: &str,
        header_json: &str,
        revision: i64,
    ) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE space_recipes SET inflight_json = ?3, inflight_revision = ?4
             WHERE space_id = ?1 AND space_recipe_id = ?2",
            params![space_id, space_recipe_id, header_json, revision],
        )?;
        Ok(())
    }

    /// La cabecera anotada no ha salido del móvil: el servidor no puede tenerla.
    pub fn forget_space_recipe_sending(
        &mut self,
        space_id: &str,
        space_recipe_id: &str,
        header_json: &str,
    ) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE space_recipes SET inflight_json = NULL
             WHERE space_id = ?1 AND space_recipe_id = ?2 AND inflight_json = ?3",
            params![space_id, space_recipe_id, header_json],
        )?;
        Ok(())
    }

    /// El servidor ha aceptado la cabecera enviada. Si la receta ha cambiado entretanto, sigue pendiente.
    pub fn ack_space_recipe(
        &mut self,
        space_id: &str,
        space_recipe_id: &str,
        header_json: &str,
    ) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE space_recipes SET header_json = inflight_json, inflight_json = NULL,
                    pending = CASE WHEN inflight_revision = revision THEN NULL ELSE pending END
             WHERE space_id = ?1 AND space_recipe_id = ?2 AND inflight_json = ?3",
            params![space_id, space_recipe_id, header_json],
        )?;
        Ok(())
    }

    /// El servidor no admite el cambio. Una receta que nunca llegó a entrar deja de estar en el buzón;
    /// una retirada sin permiso se deshace y la receta se vuelve a descargar.
    pub fn drop_refused_space_change(
        &mut self,
        space_id: &str,
        space_recipe_id: &str,
    ) -> Result<(), DbError> {
        let tx = self.conn.transaction()?;
        if let Some(mut row) = load_space_recipe(&tx, space_id, space_recipe_id)? {
            if row.header_json.is_none() {
                // Su receta vuelve a ser propia aunque se hubiera borrado: es la única copia.
                tx.execute(
                    "DELETE FROM space_recipes WHERE space_id = ?1 AND space_recipe_id = ?2",
                    params![space_id, space_recipe_id],
                )?;
            } else {
                row.pending = None;
                row.inflight_json = None;
                row.content = SpaceContent::Missing;
                upsert_space_recipe(&tx, &row)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Anota que la foto de una receta propia ha cambiado.
    pub fn mark_space_recipe_changed(&mut self, recipe_id: &str) -> Result<bool, DbError> {
        ensure_recipe_editable(&self.conn, recipe_id)?;
        Ok(mark_recipe_changed(&self.conn, recipe_id)? > 0)
    }

    /// Borra una receta propia que está en algún buzón de «mis recetas»: sigue en el móvil como receta
    /// de solo lectura del buzón. Devuelve `false` si no está en ninguno.
    pub fn detach_recipe_from_mine(&mut self, recipe_id: &str) -> Result<bool, DbError> {
        ensure_recipe_editable(&self.conn, recipe_id)?;
        Ok(self.conn.execute(
            "UPDATE space_recipes SET detached = 1 WHERE recipe_id = ?1",
            params![recipe_id],
        )? > 0)
    }

    pub fn is_recipe_read_only(&self, recipe_id: &str) -> Result<bool, DbError> {
        is_read_only(&self.conn, recipe_id)
    }

    pub fn read_only_recipe_ids(&self) -> Result<HashSet<String>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT recipe_id FROM space_recipes
             WHERE recipe_id IS NOT NULL AND (mine = 0 OR detached = 1)",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        rows.collect::<Result<_, _>>().map_err(DbError::from)
    }

    /// Marcas de una receta, o de todas las que están en algún buzón.
    pub fn recipe_spaces(
        &self,
        recipe_id: Option<&str>,
    ) -> Result<HashMap<String, RecipeSpaces>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT r.recipe_id, s.space_id, s.name, s.color, r.author_name, r.mine, s.admin,
                    r.detached
             FROM space_recipes r INNER JOIN spaces s ON s.space_id = r.space_id
             WHERE r.recipe_id IS NOT NULL AND (?1 IS NULL OR r.recipe_id = ?1)
             ORDER BY s.created_at, s.space_id",
        )?;
        let mut rows = stmt.query(params![recipe_id])?;
        let mut out: HashMap<String, RecipeSpaces> = HashMap::new();
        while let Some(row) = rows.next()? {
            let mine: bool = row.get(5)?;
            let admin: bool = row.get(6)?;
            let detached: bool = row.get(7)?;
            let entry = out.entry(row.get(0)?).or_default();
            entry.read_only |= !mine || detached;
            entry.marks.push(RecipeSpaceMark {
                space_id: row.get(1)?,
                name: row.get(2)?,
                color: row.get(3)?,
                author_name: row.get(4)?,
                mine,
                can_retire: mine || admin,
            });
        }
        Ok(out)
    }

    // -----------------------------------------------------------------------
    // Avisos
    // -----------------------------------------------------------------------

    /// Avisos vigentes: primero las peticiones de entrada y después el resto, del más reciente al más
    /// antiguo. Borra los informativos caducados.
    pub fn list_space_notices(&mut self, now: i64) -> Result<Vec<SpaceNotice>, DbError> {
        self.conn.execute(
            "DELETE FROM space_notices WHERE kind != 'join_request' AND at < ?1",
            params![now.saturating_sub(SPACE_NOTICE_TTL_SECS)],
        )?;
        let mut stmt = self.conn.prepare(
            "SELECT n.id, n.space_id, s.name, n.kind, n.person, n.count, r.id, n.member_id, n.at, n.seen
             FROM space_notices n
             INNER JOIN spaces s ON s.space_id = n.space_id
             LEFT JOIN recipes r ON r.id = n.recipe_id AND r.deleted_at IS NULL
             ORDER BY n.kind = 'join_request' DESC, n.at DESC, n.id DESC",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(SpaceNotice {
                id: row.get(0)?,
                space_id: row.get(1)?,
                space_name: row.get(2)?,
                kind: row.get::<_, String>(3)?.parse()?,
                person: row.get(4)?,
                count: row.get(5)?,
                recipe_id: row.get(6)?,
                member_id: row.get(7)?,
                at: row.get(8)?,
                seen: row.get(9)?,
            });
        }
        Ok(out)
    }

    pub fn mark_space_notices_seen(&mut self) -> Result<(), DbError> {
        self.conn
            .execute("UPDATE space_notices SET seen = 1 WHERE seen = 0", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use recetario_domain::{
        Difficulty, DishCategory, FlavorProfile, IngredientItem, ScalingMode, StepItem,
    };

    fn doc(title: &str) -> RecipeDocV1 {
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: title.to_string(),
            author_note: None,
            servings_base: 2,
            prep_minutes: 5,
            cook_minutes: 10,
            difficulty: Difficulty::Easy,
            category: DishCategory::Main,
            flavors: FlavorProfile::default(),
            ingredients: vec![IngredientItem {
                id: new_uuid_v7(),
                display_text: "2 huevos".to_string(),
                canonical_food_id: None,
                quantity_value: Some(2.0),
                quantity_unit: None,
                normalized_grams: None,
                scaling_mode: ScalingMode::Linear,
                optional: false,
            }],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Batir y cuajar.".to_string(),
                timer_seconds: None,
                temperature_celsius: None,
            }],
        }
    }

    fn own(db: &mut Database, title: &str) -> String {
        db.save_recipe(&SaveRecipeInput::from_doc(doc(title)))
            .expect("guardar")
            .doc
            .id
    }

    fn space(id: &str) -> SpaceRow {
        SpaceRow {
            space_id: id.to_string(),
            relay_base_url: "https://cocinametu.es".to_string(),
            identity_b64: "identidad".to_string(),
            keys_json: "{}".to_string(),
            state_json: Some("{}".to_string()),
            name: format!("Buzón {id}"),
            my_name: "Ana".to_string(),
            color: 0,
            status: SpaceStatus::Active,
            admin: false,
            muted: false,
            caught_up: true,
            recipes_cursor: 0,
            invite_secret_b64: None,
            genesis_hash_b64: None,
            unsent_genesis_json: None,
            requests_json: "[]".to_string(),
            created_at: 1,
        }
    }

    /// Receta de otra persona, recibida y descargada.
    fn foreign(db: &mut Database, space_id: &str, srid: &str, title: &str) -> String {
        let cursor = db.get_space(space_id).unwrap().unwrap().recipes_cursor;
        let row = SpaceRecipeRow {
            space_id: space_id.to_string(),
            space_recipe_id: srid.to_string(),
            recipe_id: None,
            mine: false,
            detached: false,
            author_name: "Luis".to_string(),
            header_json: Some(format!("cabecera {srid}")),
            content: SpaceContent::Missing,
            announce: true,
            pending: None,
            revision: 1,
            inflight_json: None,
            inflight_revision: 0,
        };
        db.apply_space_headers(space_id, cursor, cursor + 1, true, &[row])
            .expect("cabeceras")
            .expect("cursor vigente");
        let (stored, is_new) = db
            .save_space_recipe_content(
                space_id,
                srid,
                &format!("cabecera {srid}"),
                &SaveRecipeInput::from_doc(doc(title)),
            )
            .expect("guardar")
            .expect("versión vigente");
        assert!(is_new);
        stored.doc.id
    }

    #[test]
    fn a_database_from_the_previous_version_keeps_its_recipes() {
        let dir = std::env::temp_dir().join(format!("buzones-v6-{}", new_uuid_v7()));
        std::fs::create_dir_all(&dir).expect("crear carpeta");
        let path = dir.join("recetario.sqlite");
        let recipe_id = {
            let mut db = Database::open(&path).expect("abrir");
            let id = own(&mut db, "Tortilla");
            db.set_family_rating(&id, Some(4)).expect("valorar");
            db.conn
                .execute_batch(
                    "DROP TABLE space_notices; DROP TABLE space_recipes; DROP TABLE spaces;
                     DELETE FROM schema_migrations WHERE version = 7;",
                )
                .expect("volver a la versión 6");
            id
        };
        let mut db = Database::open(&path).expect("migrar");
        let stored = db.get_recipe(&recipe_id).unwrap().expect("receta");
        assert_eq!(
            (stored.doc.title.as_str(), stored.family_rating),
            ("Tortilla", Some(4))
        );
        assert!(db.list_spaces().unwrap().is_empty());
        db.save_space(&space("a")).expect("usar las tablas nuevas");
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn colors_repeat_as_little_as_possible() {
        let mut db = Database::open_in_memory().unwrap();
        let mut used = Vec::new();
        for n in 0..12 {
            let mut row = space(&format!("s{n}"));
            row.color = db.next_space_color().unwrap();
            used.push(row.color);
            db.save_space(&row).unwrap();
        }
        for color in 0..SPACE_COLORS {
            assert_eq!(used.iter().filter(|c| **c == color).count(), 2);
        }
        db.delete_space("s3").unwrap();
        assert_eq!(db.next_space_color().unwrap(), used[3]);
    }

    #[test]
    fn foreign_recipes_are_read_only_except_for_the_rating() {
        let mut db = Database::open_in_memory().unwrap();
        db.save_space(&space("a")).unwrap();
        let id = foreign(&mut db, "a", "r1", "Paella");
        assert!(db.is_recipe_read_only(&id).unwrap());

        let mut changed = db.get_recipe(&id).unwrap().unwrap().doc;
        changed.title = "Otra".to_string();
        let input = SaveRecipeInput::from_doc(changed);
        let refused = DbError::ReadOnlyRecipe(id.clone());
        assert_eq!(db.save_recipe(&input).unwrap_err(), refused);
        assert_eq!(db.update_recipe(&input).unwrap_err(), refused);
        assert_eq!(db.soft_delete_recipe(&id, None).unwrap_err(), refused);
        assert_eq!(db.put_recipe_in_space("a", &id, "r2").unwrap_err(), refused);
        db.set_family_rating(&id, Some(5)).unwrap();

        // Importar un documento con el mismo identificador crea otra receta.
        db.import_shared_recipe(&input, None).unwrap();
        assert_eq!(db.get_recipe(&id).unwrap().unwrap().doc.title, "Paella");
        assert_eq!(db.list_active_recipes().unwrap().len(), 2);
    }

    #[test]
    fn a_recipe_stays_while_another_space_has_it() {
        let mut db = Database::open_in_memory().unwrap();
        for id in ["a", "b"] {
            db.save_space(&space(id)).unwrap();
        }
        let mine = own(&mut db, "Mía");
        db.put_recipe_in_space("a", &mine, "m1").unwrap();
        db.put_recipe_in_space("b", &mine, "m2").unwrap();
        let theirs = foreign(&mut db, "a", "r1", "Suya");
        assert_eq!(db.recipe_spaces(None).unwrap()[&mine].marks.len(), 2);

        // Borrada de «mis recetas», sigue como receta de los buzones hasta salir del último.
        assert!(db.detach_recipe_from_mine(&mine).unwrap());
        assert!(db.is_recipe_read_only(&mine).unwrap());
        assert_eq!(
            db.end_space("a", SpaceStatus::Left).unwrap(),
            vec![theirs.clone()]
        );
        assert!(db.get_recipe(&theirs).unwrap().is_none());
        assert!(db.get_recipe(&mine).unwrap().is_some());
        let row = db.get_space("a").unwrap().unwrap();
        assert!(row.identity_b64.is_empty() && row.state_json.is_none());
        assert_eq!(
            db.end_space("b", SpaceStatus::Closed).unwrap(),
            vec![mine.clone()]
        );
        assert!(db.get_recipe(&mine).unwrap().is_none());
    }

    #[test]
    fn a_change_made_while_sending_stays_pending() {
        let mut db = Database::open_in_memory().unwrap();
        db.save_space(&space("a")).unwrap();
        let id = own(&mut db, "Mía");
        db.put_recipe_in_space("a", &id, "m1").unwrap();
        let revision = |db: &Database| db.get_space_recipe("a", "m1").unwrap().unwrap().revision;
        let first = revision(&db);
        db.note_space_recipe_sending("a", "m1", "v1", first)
            .unwrap();
        let mut doc = db.get_recipe(&id).unwrap().unwrap().doc;
        doc.title = "Mía, corregida".to_string();
        db.update_recipe(&SaveRecipeInput::from_doc(doc)).unwrap();
        db.ack_space_recipe("a", "m1", "v1").unwrap();
        let row = db.get_space_recipe("a", "m1").unwrap().unwrap();
        assert_eq!(row.header_json.as_deref(), Some("v1"));
        assert_eq!(row.pending, Some(SpacePendingOp::Put));

        let second = revision(&db);
        db.note_space_recipe_sending("a", "m1", "v2", second)
            .unwrap();
        db.ack_space_recipe("a", "m1", "v2").unwrap();
        assert_eq!(db.space_counts("a").unwrap().unsent, 0);
    }

    #[test]
    fn new_recipes_from_the_same_person_share_a_notice_until_seen() {
        let mut db = Database::open_in_memory().unwrap();
        db.save_space(&space("a")).unwrap();
        foreign(&mut db, "a", "r1", "Uno");
        foreign(&mut db, "a", "r2", "Dos");
        let now = current_unix_timestamp();
        let notices = db.list_space_notices(now).unwrap();
        assert_eq!((notices.len(), notices[0].count), (1, 2));
        db.mark_space_notices_seen().unwrap();
        foreign(&mut db, "a", "r3", "Tres");
        let notices = db.list_space_notices(now).unwrap();
        assert_eq!(notices.iter().filter(|n| !n.seen).count(), 1);

        db.set_space_requests("a", "[]", &[("p1".to_string(), "Eva".to_string())], now)
            .unwrap();
        // Pasado el plazo solo quedan las peticiones sin contestar.
        let later = db
            .list_space_notices(now + SPACE_NOTICE_TTL_SECS + 60)
            .unwrap();
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].kind, SpaceNoticeKind::JoinRequest);
        db.set_space_requests("a", "[]", &[], now).unwrap();
        assert!(db.list_space_notices(now).unwrap().is_empty());
    }
}
