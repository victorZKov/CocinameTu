# Publicar CocinameTu en App Store y Google Play

Textos de las fichas, respuestas a los cuestionarios y pasos. Identificador en las dos tiendas: `es.cocinametu.app`. Versión: `1.1.0`. Empresa: Kovimatic Limited.

Las respuestas salen del código y de `apps/ui-shared/src/components/PrivacyText.svelte`. Si cambia lo que se guarda o se envía, hay que cambiar también las respuestas y la ficha.

## Ficha

| Campo | Texto | Límite |
|---|---|---|
| Nombre (las dos) | CocinameTu: recetas de familia | 30 |
| Subtítulo (Apple) | Cuéntala y queda escrita | 30 |
| Descripción breve (Google) | Cuenta tus recetas en voz alta y quedan escritas. Gratis y sin registrarse. | 80 |
| Palabras clave (Apple) | cocina,dictar,voz,libro,abuela,ingredientes,menú,cocinar,platos,comida,recetario,casera | 100 |
| Categoría | Comida y bebida | |
| Idioma principal | Español (España) | |
| Precio | Gratis, sin compras | |
| Web | https://cocinametu.es | |
| Asistencia | https://cocinametu.es/aviso-legal (correo soporte@kovimatic.ie) | |
| Privacidad | https://cocinametu.es/privacidad | |

### Descripción (las dos)

```
Cuenta tu receta en voz alta y CocinameTu la escribe: los ingredientes por un lado, los pasos por otro. Así las recetas de tu familia no se pierden.

AÑADE TUS RECETAS COMO TE RESULTE MÁS FÁCIL
• Díctala, como si se la contaras a alguien
• Haz una foto a la hoja de tu libreta
• Escríbela o pégala
• Tráela de una página de internet

TE AYUDA A DEJARLA BIEN
Si te falta una cantidad o un tiempo, te propone lo habitual. Tú decides si lo pones.

COCINA SIN PERDERTE
Un paso en cada pantalla, con letra grande y un reloj que avisa. Di cuántos coméis y las cantidades cambian solas.

ENVÍALA A QUIEN TE LA PIDE
Por WhatsApp o por correo. Quien la recibe la abre sin instalar nada.

UN BUZÓN PARA CADA FAMILIA
Crea un buzón, invita a los tuyos y juntad ahí vuestras recetas. Tú decides quién entra.

HAZ UN LIBRO
Elige las recetas, la tapa y la dedicatoria. La aplicación prepara el archivo para que lo lleves a una imprenta.

TUS RECETAS SON TUYAS
Se guardan en tu móvil. No hay que registrarse, no hay publicidad y no contamos lo que haces. Tu voz y tus fotos no salen del móvil para convertirse en receta.

El dictado necesita un móvil reciente. Si el tuyo no puede, no verás el botón y podrás hacer una foto o escribirla.

Las cantidades, los tiempos y los valores nutricionales se calculan de forma automática y pueden tener errores. Si tienes alergias, comprueba siempre los ingredientes.
```

### Novedades de la versión 1.1.0

```
Primera versión: dicta, fotografía o escribe tus recetas, cocínalas paso a paso, júntalas en un buzón con tu familia y haz un libro con ellas.
```

## Apple

### Privacidad de la app

Respuesta propuesta: **no se recopilan datos**.

- Recetas, fotos y voz se quedan en el móvil.
- La receta que se envía, los buzones y la copia para el ordenador pasan por el servidor cifradas, con una clave que el servidor no tiene.
- La dirección IP queda en el registro del servidor para que funcione y para frenar ataques. No se usa para identificar, seguir ni situar a nadie.

`PrivacyInfo.xcprivacy` declara las fechas de archivos (`C617.1`), el espacio en disco (`E174.1`, lo usa SQLite) y el tiempo desde el arranque (`35F9.1`).

### Cifrado

La app usa cifrado propio del programa, además del que trae el sistema: XChaCha20-Poly1305, X25519 con ML-KEM-768 (X-Wing), Ed25519 y ML-DSA-65. Son algoritmos publicados, no inventados por nosotros.

- ¿Usa cifrado? **Sí.** ¿Solo el del sistema operativo? **No.**
- Apple pide la declaración francesa (ANSSI) para vender en Francia una app así. **Decidido (Victor, 2027-01-02): se publica primero sin Francia**, en Apple y en Google Play. Hay que quitarla de la lista de países en las dos tiendas.
- No se ha puesto `ITSAppUsesNonExemptEncryption` hasta que Kovimatic confirme la respuesta: es una declaración legal de la empresa.

### Clasificación por edades

Todo «Ninguno» o «No»: violencia, sexo, drogas, apuestas, concursos, publicidad y acceso libre a internet. Las recetas pueden llevar vino o licor como ingrediente: responder «Poco frecuente» en referencias al alcohol. Las recetas se envían por enlace a una persona concreta o se ponen en un buzón privado, al que se entra con invitación y con permiso de una persona encargada. No hay muro público, chat ni perfiles. Una persona encargada puede quitar recetas y sacar a gente.

Pendiente antes de enviar a revisión: las dos tiendas piden que se pueda denunciar el contenido de otras personas, y la app todavía no tiene ese botón.

### Notas para quien revisa

```
No account or login is needed.

Main flow: tap "Empezar", go through the three short setup screens, then "Dictarla" (dictate), "Con una foto" (photo) or "Escribirla" (type) to add a recipe.

Dictation runs on the device. On iOS 26 or later it uses SpeechAnalyzer, and iOS may download the Spanish speech model the first time. Otherwise it uses SFSpeechRecognizer with requiresOnDeviceRecognition. Audio is never stored or sent. If on-device Spanish recognition is unavailable on the device, the dictation button is hidden.

"Ver las recetas en el ordenador" in Settings scans a code shown at https://cocinametu.es to view the recipes in a desktop browser. It is optional.

The app is in Spanish. It has no ads, purchases or tracking.
```

## Google

### Seguridad de los datos

- ¿Recopila o comparte datos? **No.** Google excluye lo que se procesa solo en el móvil y lo cifrado de extremo a extremo. La dirección IP no se usa para situar ni identificar a nadie.
- ¿Se cifran los datos en tránsito? **Sí.**
- ¿Se pueden borrar? No hay cuentas. Un envío se anula desde la receta y caduca a los 90 días. Una receta de un buzón se quita desde la receta, y al cerrar el buzón se borran todas.

### Contenido de la aplicación

| Pregunta | Respuesta |
|---|---|
| Anuncios | No |
| Acceso con usuario | No hace falta |
| Público | 18 años o más, no dirigida a niños |
| Noticias, salud, finanzas, administración pública | No |
| Permisos delicados | Ninguno con formulario propio. Cámara y micrófono se piden al usarlos |
| Clasificación de contenido | Utilidad. Los usuarios pueden enviarse recetas por enlace y compartirlas en buzones privados; no comparten ubicación |

### Firma

Google firma lo que se descarga de Play. Al crear la aplicación hay que **elegir nuestra clave actual** (`cocinametu-release.keystore`) como clave de firma y no dejar que Google cree otra. Si no, quien instaló el APK de la web no podrá actualizar desde Play sin desinstalar, y al desinstalar se borran sus recetas.

## Paquetes

- Android: `pnpm tauri android build --aab --ci --target aarch64 armv7` en `apps/tauri-app`, y firmarlo con `jarsigner`.
- iPhone: `pnpm tauri ios build --ci --export-method app-store-connect` en `apps/tauri-app`.

El identificador `es.cocinametu.app` está registrado en la cuenta de Apple de Kovimatic. La ficha de la app se crea a mano en App Store Connect, porque Apple no permite crearla con la clave de la API. La cuenta de Google Play es la de empresa de Kovimatic, la misma de goDomus, goPrevina y Mislata AI.

Cada envío a una tienda necesita un número de versión mayor en `tauri.conf.json`.

## Después de publicar

Poner las direcciones en `apps/web-pwa/src/appLinks.ts`. La portada cambia sola al botón de cada tienda.
