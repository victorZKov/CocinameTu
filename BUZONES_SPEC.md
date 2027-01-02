# BUZONES_SPEC.md — Buzones compartidos (Fase 9)

Estado: **diseño, sin programar**. Las reglas del apartado 1 las aprobó Victor el 2027-01-02.

Sustituye al buzón de la Fase 7 (`SHARING_SPEC.md`, canal D), que era una bandeja de entrada: solo leía quien la creaba y las recetas desaparecían al recogerlas. No cambia el envío de una receta suelta por enlace (canal A).

## 1. Qué es un buzón

Un buzón es un lugar común de recetas para varias personas.

1. Todos los miembros ven las recetas del buzón y pueden subir las suyas.
2. Una receta del buzón solo la cambia quien la subió. La quitan quien la subió o quien creó el buzón.
3. Si quien la subió la corrige, cambia para todos sin volver a subirla.
4. Cualquier miembro puede pulsar «Guardar en mis recetas». Eso crea una copia suya, independiente de la del buzón.
5. Las recetas del buzón se ven sin conexión.
6. Se entra con un enlace de invitación, y quien creó el buzón acepta a cada persona.
7. Un miembro puede salir y quien creó el buzón puede sacarlo. Deja de ver las recetas del buzón y conserva las copias que guardó.
8. Quien no tiene la app ve una página que le lleva a instalarla; después vuelve a tocar el enlace.
9. Las recetas no caducan. El buzón se borra cuando lo cierra quien lo creó o cuando sale el último miembro.
10. En la lista de recetas, las que están en un buzón llevan una marca con su nombre.
11. Una persona puede crear y estar en varios buzones, por ejemplo uno con cada rama de la familia. Son independientes: los miembros de uno no ven las recetas ni las personas del otro, ni saben que existe. Una receta puede ponerse en varios.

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
- No hay avisos con la app cerrada: la petición y la respuesta se ven al abrirla.

### 2.5. Avisos
- Botón con una campana y la palabra «Avisos» en Inicio, con el número de avisos sin ver.
- Avisos que piden respuesta: alguien quiere entrar. Se quedan arriba hasta que se contestan.
- Avisos informativos: te han aceptado o no, recetas nuevas (agrupadas: «Rosa ha puesto 3 recetas en Familia Zaragoza»), alguien ha salido, te han sacado o se ha cerrado el buzón. Al tocarlos se abre la receta o el buzón.
- Una receta corregida o quitada no genera aviso.
- Se marcan como vistos al abrir la pantalla y se borran a los 30 días. Se guardan solo en el móvil (`mailbox_notices`), que los crea al sincronizar: el servidor no los conoce.
- Cada buzón permite silenciar los avisos de recetas nuevas.

## 3. Datos en el móvil (`crates/db`)

- `mailbox_spaces`: id, nombre, color, mi papel, época actual, versión de la lista de miembros, cursor de sincronización, estado (`esperando`, `dentro`, `fuera`).
- `mailbox_members`: buzón, miembro, nombre visible, claves públicas, papel, estado.
- `mailbox_keys`: buzón, época, clave.
- `mailbox_recipes`: buzón, id en el buzón, `recipe_id` local, autor, versión, huella del contenido. Es lo que alimenta la marca.
- `mailbox_outbox`: cambios sin enviar, para trabajar sin conexión.

Las recetas ajenas se guardan en las tablas de recetas normales, para que búsqueda, cocina y libro no tengan un segundo camino. Son de solo lectura en la frontera Rust, no solo en la pantalla. Las notas y la valoración que ponga cada persona son locales y no se envían.

Estas tablas entran en «Guardar copia completa». Las claves privadas siguen la misma protección que el resto de la base de datos.

## 4. Cifrado

El servidor no puede leer recetas, nombres de buzón ni nombres de personas.

- **Identidad por buzón.** Cada móvil crea, para cada buzón, un par X-Wing y un par de firma `Ed25519 + ML-DSA-65`. Así el servidor no puede relacionar a la misma persona en dos buzones por sus claves.
- **Clave de época.** Clave simétrica de 32 bytes con la que se cifran (`XChaCha20-Poly1305`) las recetas, el nombre y la lista de miembros. Quien creó el buzón la entrega a cada miembro cifrada con su clave X-Wing.
- **Al salir alguien** se crea una época nueva y se reparte a los que quedan. Lo que se suba después no lo puede leer quien salió. Lo anterior ya lo tuvo en su móvil: eso no se puede deshacer, y la app no promete lo contrario.
- **Lista de miembros.** La firma quien creó el buzón y lleva un número de versión que solo crece. Los móviles rechazan una versión anterior.
- **Recetas.** Cada versión va firmada por su autor sobre buzón, receta, número de versión, época y huella del contenido cifrado. Retirarla es una marca firmada por el autor o por quien creó el buzón. Los móviles comprueban la firma y el permiso: no dependen de que el servidor aplique las reglas.
- **Invitación.** `https://cocinametu.es/b/{id}#{secreto}.{huella}`. Lo que va detrás de `#` no llega al servidor. El secreto descifra el nombre del buzón y autentica la petición; la huella comprueba la clave de quien creó el buzón. El enlace no da acceso a las recetas.
- «Invitar» permite anular el enlace anterior y crear otro.

## 5. Servidor (`crates/relay-server`)

Rutas nuevas bajo `/v1/spaces`, separadas de `/v1/mailbox`:

| Ruta | Quién |
|---|---|
| `POST /v1/spaces` | cualquiera, con límite por IP |
| `GET /v1/spaces/{id}/invite` | quien tiene la invitación |
| `POST` / `GET /v1/spaces/{id}/requests` | quien pide entrar / quien creó el buzón |
| `PUT /v1/spaces/{id}/members` | quien creó el buzón |
| `GET /v1/spaces/{id}/changes?after=` | miembros |
| `PUT` / `DELETE /v1/spaces/{id}/recipes/{rid}` | autor, y quien creó el buzón para borrar |
| `DELETE /v1/spaces/{id}` | quien creó el buzón |

- El identificador es aleatorio, de 128 bits. El nombre ya no forma parte de él.
- Cada miembro se autentica con un token propio; el servidor guarda solo su huella. Al sacar a alguien deja de valer.
- Cada cambio recibe un número creciente, que sirve de cursor. Una versión que no sea la siguiente se rechaza con `409`.
- Topes iniciales: 50 miembros, 500 recetas y 500 MiB por buzón; 20 peticiones pendientes; y un tope global de disco. Al llegar a uno se responde con un error propio, que la app explica.

## 6. Enlaces que abren la app

- Android: `assetlinks.json` en la web e `intent-filter` con `autoVerify`. La firma es la misma en Play y en el APK de la web.
- iPhone: `apple-app-site-association` y el permiso «Associated Domains», que hay que activar en el identificador de la app y en el perfil de firma.
- Se aplican a `/b/` y a `/s/` (recetas sueltas), que hoy tampoco abren la app.
- Si el enlace se abre en el navegador, la página ofrece «Abrir CocinameTu» y las tiendas.

## 7. Ordenador conectado

Las recetas de los buzones se ven con su marca y son de solo lectura. Los buzones se gestionan en el móvil.

## 8. Buzones antiguos

La pantalla antigua desaparece. Si alguien tiene envíos sin recoger, la app los recoge antes de retirarla. `/v1/mailbox` y `/m/` siguen atendiendo a la versión 1.0.3 hasta que no queden buzones antiguos, y después se borran.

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

## 11. Pendiente de decidir

- **Segunda persona encargada.** Si quien creó el buzón pierde el móvil sin copia, nadie puede aceptar a gente nueva. Propuesta: poder nombrar a otro miembro «encargado», con los mismos permisos.
