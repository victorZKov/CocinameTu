# BUZONES_SPEC.md — Buzones compartidos (Fase 9)

Estado: **en desarrollo**. Las reglas del apartado 1 las aprobó Victor el 2027-01-02.

Sustituye al buzón de la Fase 7 (`SHARING_SPEC.md`, canal D), que era una bandeja de entrada: solo leía quien la creaba y las recetas desaparecían al recogerlas. No cambia el envío de una receta suelta por enlace (canal A).

## 1. Qué es un buzón

Un buzón es un lugar común de recetas para varias personas.

1. Todos los miembros ven las recetas del buzón y pueden subir las suyas.
2. Una receta del buzón solo la cambia quien la subió. La quitan quien la subió o una persona encargada.
3. Si quien la subió la corrige, cambia para todos sin volver a subirla.
4. Cualquier miembro puede pulsar «Guardar en mis recetas». Eso crea una copia suya, independiente de la del buzón.
5. Las recetas del buzón se ven sin conexión.
6. Se entra con un enlace de invitación, y una persona encargada acepta a cada uno.
7. Un miembro puede salir y una persona encargada puede sacarlo. Deja de ver las recetas del buzón y conserva las copias que guardó.
8. Quien no tiene la app ve una página que le lleva a instalarla; después vuelve a tocar el enlace.
9. Las recetas no caducan. El buzón se borra cuando lo cierra quien lo creó o cuando sale el último miembro.
10. En la lista de recetas, las que están en un buzón llevan una marca con su nombre.
11. Una persona puede crear y estar en varios buzones, por ejemplo uno con cada rama de la familia. Son independientes: los miembros de uno no ven las recetas ni las personas del otro, ni saben que existe. Una receta puede ponerse en varios.
12. Quien crea el buzón es su primera persona encargada y puede nombrar a otras. Todas aceptan y sacan gente, invitan y quitan recetas. Solo quien lo creó puede cerrarlo; si ya no está, cualquier persona encargada. La última persona encargada tiene que nombrar a otra antes de salir.
13. Las recetas de quien sale se quedan en el buzón. Una persona encargada puede quitarlas.

## 2. Pantallas

### 2.1. Lista de recetas
- Salen juntas las recetas propias y las de los buzones. Buscar, cocinar y hacer el libro funcionan igual con todas.
- Marca: etiqueta con un icono y el **nombre del buzón**. Cada buzón tiene un color, pero el nombre va siempre escrito: el color solo no basta para quien no lo distingue ni para un lector de pantalla.
- Una receta propia sin subir no lleva marca. Una receta propia subida a un buzón sale **una vez**, con la marca.
- Una receta en dos buzones lleva las dos marcas.
- Filtro encima de la lista: «Todas», «Solo mías» y uno por buzón. No sale si no hay buzones.

### 2.2. Ficha de receta
- Propia: botón «Poner en un buzón», que pregunta en cuál si hay más de uno.
- De otra persona: «La puso Rosa en Familia Zaragoza» y el botón «Guardar en mis recetas». No hay «Corregir».
- Borrar una receta propia que está en un buzón pregunta: «¿Quitarla también del buzón?».

### 2.3. Buzones
- Sustituye a «Recibir recetas de la familia» en Ajustes. Con al menos un buzón, también se llega desde el filtro de la lista.
- Crear: se pide el nombre del buzón y el nombre con el que te verán los demás.
- Cada buzón: sus recetas, sus miembros, «Invitar», y «Salir» o «Cerrar el buzón».
- Las peticiones salen en Avisos (2.5) y en el buzón: «Rosa quiere entrar en Familia Zaragoza», con «Aceptar» y «No aceptar».

### 2.4. Invitación
- El enlace abre la app: «¿Quieres entrar en el buzón Familia Zaragoza?». Se pide el nombre y queda «Esperando a que te acepten».
- No hay avisos con la app cerrada: la petición y la respuesta se ven al abrirla. Con la app abierta en Inicio, Avisos o Buzones se mira cada 20 segundos.

### 2.5. Avisos
- Botón con una campana y la palabra «Avisos» en Inicio, con el número de avisos sin ver.
- Avisos que piden respuesta: alguien quiere entrar. Se quedan arriba hasta que se contestan.
- Avisos informativos: te han aceptado o no, recetas nuevas (agrupadas: «Rosa ha puesto 3 recetas en Familia Zaragoza»), alguien ha salido, te han sacado o se ha cerrado el buzón. Al tocarlos se abre la receta o el buzón.
- Una receta corregida o quitada no genera aviso.
- Se marcan como vistos al abrir la pantalla y se borran a los 30 días. Se guardan solo en el móvil (`space_notices`), que los crea al sincronizar: el servidor no los conoce.
- Cada buzón permite silenciar los avisos de recetas nuevas.

## 3. Datos en el móvil (`crates/db`)

- `spaces`: id, servidor, identidad, claves de época, estado del registro (`SpaceState`), color, cursores, silenciado y situación (`waiting`, `active`, `rejected`, `left`, `removed`, `closed`).
- `space_recipes`: buzón, id en el buzón, `recipe_id` local, si es mía, cabecera firmada vigente y cambio pendiente de enviar. Es lo que alimenta la marca y permite trabajar sin conexión.
- `space_notices`: avisos.

Las recetas ajenas se guardan en las tablas de recetas normales, para que búsqueda, cocina y libro no tengan un segundo camino. Son de solo lectura en la frontera Rust, no solo en la pantalla. Las notas y la valoración que ponga cada persona son locales y no se envían.

Estas tablas entran en «Guardar copia completa». Las claves privadas siguen la misma protección que el resto de la base de datos.

### 3.1. Contrato con las pantallas

Nombres de la interfaz TypeScript (`RecetarioBackend`), todos opcionales porque la web no los tiene. Los comandos de Tauri se llaman igual en `cmd_snake_case`.

- `listSpaces(): SpaceView[]` no usa la red. `syncSpaces(): { offline: boolean }` sí, y después hay que volver a pedir la lista, las recetas y los avisos.
- `createSpace(name, myName): SpaceView`, `renameSpace(spaceId, name)`, `closeSpace(spaceId)`, `leaveSpace(spaceId)`, `forgetSpace(spaceId)` (quita de la lista uno en el que ya no se está), `muteSpace(spaceId, muted)`.
- `previewSpaceInvite(text): { space_id, space_name, invited_by, status: SpaceStatus | null }`, `requestJoinSpace(text, myName): SpaceView`, `cancelJoinSpace(spaceId)`.
- `spaceInviteLink(spaceId): string` y `renewSpaceInvite(spaceId): string`.
- `admitToSpace(spaceId, memberId)`, `rejectFromSpace(spaceId, memberId)`, `setSpaceAdmin(spaceId, memberId, admin)`, `removeFromSpace(spaceId, memberId)`.
- `putRecipeInSpace(recipeId, spaceId)`, `retireRecipeFromSpace(recipeId, spaceId)`, `saveSpaceRecipeCopy(recipeId): string` (id de la copia).
- `listNotices(): SpaceNotice[]`, `markNoticesSeen()`.

```ts
type SpaceStatus = 'waiting' | 'active' | 'rejected' | 'left' | 'removed' | 'closed';
interface SpaceMemberView { member_id: string; name: string; admin: boolean; founder: boolean; me: boolean }
interface SpaceView {
  space_id: string; name: string; color: number; // 0 a 5
  status: SpaceStatus; my_name: string; admin: boolean; can_close: boolean; last_admin: boolean;
  members: SpaceMemberView[]; requests: { member_id: string; name: string }[];
  recipe_count: number; muted: boolean; unsent_changes: number;
}
interface RecipeSpaceMark { space_id: string; name: string; color: number; author_name: string; mine: boolean; can_retire: boolean }
// Las fichas y los elementos de la lista de recetas añaden: spaces: RecipeSpaceMark[]; read_only: boolean
interface SpaceNotice {
  id: string; space_id: string; space_name: string;
  kind: 'join_request' | 'admitted' | 'rejected' | 'new_recipes' | 'member_joined' | 'member_left' | 'became_admin' | 'removed' | 'closed';
  person: string | null; count: number; recipe_id: string | null; member_id: string | null; at: number; seen: boolean;
}
```

Los cambios de miembros necesitan conexión y dan error si no la hay. Poner, corregir y quitar recetas funciona sin conexión y se envía después.

## 4. Cifrado (`crates/crypto/src/spaces.rs`)

El servidor no puede leer recetas, nombres de buzón ni nombres de personas.

- **Identidad por buzón.** Cada móvil crea, para cada buzón, un par X-Wing, un par de firma `Ed25519 + ML-DSA-65` y un token de acceso. El identificador de miembro es la huella de la clave de firma. Quien sale y vuelve usa una identidad nueva.
- **Registro firmado.** Altas, bajas, cargos, nombre e invitación son apuntes numerados y encadenados por huella, cada uno firmado por quien lo hace. El servidor y los móviles aplican el registro con el mismo código (`SpaceState::apply`), que comprueba firma, orden y permiso. El servidor no puede añadir ni cambiar apuntes.
- **Clave de época.** Clave simétrica de 32 bytes con la que se cifran (`XChaCha20-Poly1305`) las recetas y los nombres. Al aceptar a alguien se le entregan todas, cifradas con su clave X-Wing.
- **Al sacar a alguien** se abre una época nueva y se reparte a los que quedan. Si sale por su cuenta, la abre el móvil de la primera persona encargada que sincronice. Lo que se suba después no lo puede leer quien salió. Lo anterior ya lo tuvo en su móvil: eso no se puede deshacer, y la app no promete lo contrario.
- **Recetas.** Cada versión va firmada sobre buzón, receta, número de versión, época, autor y huella del contenido cifrado. Retirarla es una cabecera firmada por el autor o por una persona encargada, y es definitiva.
- **Invitación.** `https://cocinametu.es/b/{id}#{secreto}`. Lo que va detrás de `#` no llega al servidor. El secreto descifra el nombre del buzón, quién invita y la huella del primer apunte, y cifra la petición de entrada, que solo entienden las personas encargadas. El enlace no da acceso a las recetas. Crear un enlace nuevo anula el anterior.

## 5. Servidor (`crates/relay-server`)

Rutas nuevas bajo `/v1/spaces/{id}`, separadas de `/v1/mailbox`. Los mensajes están en `crates/crypto/src/space_wire.rs`. «Miembro» son las cabeceras `x-space-member` y `x-space-token`; «invitación», `x-space-invite`.

| Ruta | Quién | Qué hace |
|---|---|---|
| `POST /v1/spaces` | cualquiera, con límite por IP | Crea el buzón con su primer apunte |
| `GET …/invite` | invitación | `InviteInfo` cifrado. Con un enlace anulado o un buzón inexistente responde el mismo `404 invite_not_found` |
| `PUT …/requests/{miembro}` | invitación | Pide entrar. Repetirla con el mismo token la sustituye |
| `GET …/requests/{miembro}` | token de quien pide | `waiting`, `admitted` o `rejected` |
| `GET …/requests` | persona encargada | Peticiones sin contestar |
| `DELETE …/requests/{miembro}` | persona encargada, o quien pide | No aceptar, o retirar la petición |
| `POST …/events` | miembro que firma | Añade un apunte. `409 space_conflict` si no es el siguiente |
| `GET …/changes?events_after=&recipes_after=&limit=` | miembro | Apuntes y recetas cambiadas. Quien ya no está recibe los apuntes hasta su baja y ninguna receta |
| `PUT …/recipes/{receta}` | miembro que firma | Sube una versión o la retirada. `409` si no es la siguiente |
| `GET …/recipes/{receta}/blob?version=` | miembro | Contenido cifrado. `404` si ya hay otra versión |

- El identificador es aleatorio, de 128 bits. El nombre no forma parte de él.
- El servidor guarda solo la huella de cada token. Al sacar a alguien, su token solo vale para leer los apuntes hasta su baja.
- Solo se guarda la última versión del contenido de cada receta. De las retiradas queda la cabecera.
- Al cerrar un buzón se borran los contenidos en el momento y el resto a los 30 días.
- Topes iniciales: 50 miembros, 500 recetas y 500 MiB por buzón; 20 peticiones pendientes, que caducan a los 30 días; 5.000 apuntes, de los que los 100 últimos quedan para bajas, cambios de clave y el cierre; 10.000 buzones; y un tope global de disco configurable. Cada uno tiene su propio código de error.

## 6. Enlaces que abren la app

- Android: `assetlinks.json` en la web e `intent-filter` con `autoVerify`. La firma es la misma en Play y en el APK de la web.
- iPhone: `apple-app-site-association` y el permiso «Associated Domains», que hay que activar en el identificador de la app y en el perfil de firma.
- Se aplican solo a `/b/`. Las recetas sueltas (`/s/`) se siguen abriendo en el navegador.
- La página también usa `cocinametu://b/{id}#{secreto}`, que abre la app sin depender de la comprobación de la web.
- Si el enlace se abre en el navegador, la página ofrece «Abrir CocinameTu» y las tiendas.

## 7. Ordenador conectado

En el ordenador conectado salen las recetas propias, también las que están en un buzón. Las de otras personas no se envían al ordenador: se ven en el móvil, igual que la gestión de los buzones.

## 8. Buzones antiguos

Ya no se crean. Si alguien tiene envíos sin recoger, en Ajustes sale «Recetas por recoger» hasta que los recoge. `/v1/mailbox` y `/m/` siguen atendiendo a la versión 1.0.3 hasta que no queden buzones antiguos, y después se borran.

## 9. Textos legales y tiendas

- Privacidad: el buzón guarda recetas cifradas hasta que se quitan; quién las ve; qué pasa al salir.
- Tiendas: revisar las respuestas sobre contenido compartido entre usuarios. Sacar a un miembro y quitar una receta cubren el control del contenido; falta un modo de avisar a soporte desde el buzón.

## 10. Orden de trabajo

1. `crates/crypto`: épocas, firmas, invitación y petición.
2. `crates/relay-server`: rutas, topes y pruebas de permisos.
3. `crates/db` y frontera Tauri: tablas, sincronización y solo lectura.
4. Pantallas y marca de la lista.
5. Enlaces que abren la app y página `/b/`.
6. Ordenador conectado, textos legales y retirada de la pantalla antigua.

Se da por terminada con una prueba entre un iPhone y un Android reales: crear, invitar, aceptar, subir, corregir, guardar copia, sacar a un miembro y trabajar sin conexión.
