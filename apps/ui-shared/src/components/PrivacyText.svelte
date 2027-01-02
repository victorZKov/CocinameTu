<script lang="ts">
  import { COMPANY, SHARE_DAYS } from '../legal.js';
</script>

<!-- El mismo texto en la web (/privacidad) y en los ajustes de la aplicación. Cada dato sale de
     SHARING_SPEC.md y de crates/relay-server: si cambia el servidor, cambia este texto. -->
<div class="legal-text">
  <p>Última revisión: 2 de enero de 2027.</p>

  <h2>Lo más importante</h2>
  <ul>
    <li>Tus recetas y tus fotos se guardan en tu móvil. Nosotros no las tenemos.</li>
    <li>No hay que registrarse. No te pedimos correo ni teléfono.</li>
    <li>No hay publicidad ni contamos lo que haces.</li>
    <li>Cuando envías una receta, viaja cerrada con una clave que nosotros no tenemos.</li>
  </ul>

  <h2>Quién responde de tus datos</h2>
  <p>
    {COMPANY.name}, {COMPANY.address}. Para cualquier pregunta, escribe a
    <a href="mailto:{COMPANY.email}">{COMPANY.email}</a>.
  </p>

  <h2>Lo que se queda en tu móvil o en tu navegador</h2>
  <p>
    Tus recetas, tus fotos, tu nombre si lo pones y el tamaño de letra que elijas. Para borrar
    una receta, ábrela y pulsa «Borrar». Si quitas la aplicación del móvil, se borran todas.
  </p>
  <p>
    Si usas la web sin instalar la aplicación, se guardan en ese navegador y las borras en «Ajustes».
  </p>
  <p>
    Si tu móvil hace copias de seguridad en tu cuenta de Google o de Apple, tus recetas pueden ir en
    esa copia. Eso se cambia en los ajustes del móvil.
  </p>
  <p>
    La foto de una receta se lee dentro del propio móvil. No se envía a ningún sitio. Si abres la
    aplicación con la huella o con la cara, eso lo comprueba tu móvil: nosotros no recibimos nada.
  </p>
  <p>
    Cuando dictas, es tu móvil quien escribe lo que dices. Tu voz no se guarda ni se envía a ningún
    sitio. Solo se queda el texto, y si dejas una receta a medias puedes borrarla. La primera vez el
    móvil puede tener que descargar el español de Google o de Apple.
  </p>
  <p>La web no usa cookies.</p>

  <h2>Lo que pasa por nuestro servidor</h2>
  <ul>
    <li>
      <strong>Cuando envías una receta por enlace.</strong> Guardamos la receta cerrada con clave, su
      tamaño y la fecha. La clave va dentro del enlace y no nos llega. Quien tenga el enlace completo
      puede ver la receta. Se borra a los {SHARE_DAYS} días. Para borrarla antes desde la aplicación,
      abre la receta, pulsa «Enviar», entra en «Envíos anteriores de esta receta» y pulsa «Que deje
      de verse».
    </li>
    <li>
      <strong>Cuando compartes un buzón.</strong> Guardamos sus recetas, el nombre del buzón y el de
      cada persona cerrados con una clave que solo tienen los móviles de sus miembros. Sí podemos ver
      cuántas personas y cuántas recetas hay, cuánto ocupan y cuándo se cambian. Las recetas se quedan
      hasta que alguien las quita o hasta que se cierra el buzón. Quien está en el buzón ve todas sus
      recetas, también las que se pusieron antes de entrar. Si alguien sale, deja de recibirlas, pero
      conserva las copias que guardó, y las recetas que puso siguen en el buzón hasta que una persona
      encargada las quite.
    </li>
    <li>
      <strong>Cuando ves tus recetas en el ordenador.</strong> Pasa por el servidor una copia cerrada
      con clave, que no podemos leer. Se queda en su memoria hasta que pulsas «Desconectar» en el
      móvil o hasta que el servidor se reinicia.
    </li>
    <li>
      <strong>Cuando entras en la web o la aplicación se conecta con ella.</strong> Como en cualquier
      web, queda anotado el número de tu conexión a internet (la dirección IP), la hora, la página y
      el tipo de navegador. Sirve para que la web funcione y para frenar ataques. La lista tiene un
      tamaño fijo: al llenarse se borra lo más antiguo, normalmente en pocos días.
    </li>
  </ul>

  <h2>Otras empresas y otras webs</h2>
  <ul>
    <li>Scaleway (Francia) aloja el servidor por el que entran las visitas.</li>
    <li>
      CrowdSec (Francia) nos ayuda a frenar ataques. Si desde una conexión se ataca la web, le
      comunicamos su dirección IP y el tipo de ataque.
    </li>
    <li>
      Si guardas una receta de otra página de internet, la aplicación entra en esa página, y esa
      página ve tu conexión como si la visitaras.
    </li>
    <li>
      Si envías una receta por WhatsApp o por correo, el mensaje con el enlace lo lleva ese servicio,
      con sus propias normas.
    </li>
  </ul>
  <p>No vendemos datos ni los damos a nadie más, salvo que nos obligue la ley.</p>

  <h2>Por qué podemos usar estos datos</h2>
  <p>
    Las recetas que envías, los buzones y la copia para el ordenador, porque tú lo pides y hace falta para darte
    ese servicio (artículo 6.1.b del Reglamento General de Protección de Datos). La dirección IP,
    porque tenemos interés legítimo en que la web funcione y esté protegida (artículo 6.1.f).
  </p>

  <h2>Tus derechos</h2>
  <p>
    Puedes pedirnos ver tus datos, corregirlos, borrarlos, llevártelos, limitar su uso u oponerte a
    él. Escribe a <a href="mailto:{COMPANY.email}">{COMPANY.email}</a> y te respondemos en un mes como
    máximo. Como no sabemos quién eres, para borrar una receta enviada necesitamos su enlace. Mándalo
    sin la parte que va detrás del signo #, que es la clave.
  </p>
  <p>
    Si crees que no lo hacemos bien, puedes reclamar ante la Agencia Española de Protección de Datos
    (aepd.es) o ante la Data Protection Commission de Irlanda (dataprotection.ie).
  </p>
</div>
