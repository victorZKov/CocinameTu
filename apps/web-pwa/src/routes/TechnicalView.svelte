<script lang="ts">
  import SiteFooter from '../components/SiteFooter.svelte';
  import SiteHeader from '../components/SiteHeader.svelte';

  let { onGo }: { onGo: (path: string) => void } = $props();
</script>

<div class="doc">
  <SiteHeader {onGo} />
  <main>
    <h1>Información técnica</h1>
    <p>
      CocinameTu es software libre (MIT o Apache-2.0). El código, la especificación y las
      instrucciones de instalación están en
      <a href="https://github.com/victorZKov/CocinameTu" rel="noopener">GitHub</a>.
    </p>

    <h2>Arquitectura</h2>
    <ul>
      <li>Lógica en Rust, compartida por la aplicación (Tauri v2) y la web (WebAssembly).</li>
      <li>Interfaz en Svelte 5, sin fuentes ni recursos de terceros.</li>
      <li>En la aplicación, los datos están en SQLite dentro del dispositivo, con búsqueda FTS5.</li>
      <li>
        En el navegador, las recetas se guardan en OPFS o IndexedDB, sin protección frente a quien
        use el mismo ordenador. No guardes recetas en un ordenador compartido.
      </li>
    </ul>

    <h2>Sin inteligencia artificial en la nube</h2>
    <p>
      La lectura de fotos usa el reconocimiento de texto del sistema del móvil. La separación de
      ingredientes y pasos, el cálculo de cantidades y la información nutricional se hacen en el
      dispositivo con código determinista.
    </p>

    <h2>Envío de recetas</h2>
    <ul>
      <li>
        El contenido se cifra en el dispositivo con XChaCha20-Poly1305. La clave va detrás de
        <code>#</code> en el enlace, y el navegador no manda esa parte al servidor.
      </li>
      <li>El servidor guarda el paquete cifrado hasta 90 días. Quien lo creó puede borrarlo antes.</li>
      <li>
        También se puede enviar sin servidor, con un archivo <code>.cocina</code> (contraseña
        opcional, Argon2id) o con un código QR que contiene la receta.
      </li>
    </ul>

    <h2>Conexión del móvil con el navegador</h2>
    <p>
      El código QR inicia un intercambio de claves híbrido X-Wing (X25519 y ML-KEM-768), firmado con
      Ed25519 y ML-DSA-65. Las sesiones de emparejamiento caducan a los 120 segundos.
    </p>
    <p>
      Sin cámara se puede escribir un código de 16 caracteres. Los 4 primeros identifican la sesión
      en el servidor. Los otros 12 son un secreto de 60 bits que se genera en el navegador y no se
      envía: de él se deriva la clave con Argon2id y 64 MiB de memoria. Este código caduca a los 10
      minutos.
    </p>

    <h2>Libro</h2>
    <p>
      Typst genera en el dispositivo dos PDF, interior y cubierta, con sangrado de 3 mm, lomo
      calculado según el papel y aviso de las fotos con poca resolución.
    </p>

    <h2>Servidor propio</h2>
    <p>
      Un único contenedor sirve la web y la API. No usa almacenamiento externo. El repositorio
      incluye el <code>Dockerfile</code> y el <code>docker-compose.yml</code>.
    </p>
  </main>
  <SiteFooter {onGo} />
</div>

<style>
  .doc {
    max-inline-size: 760px;
    margin-inline: auto;
    padding-inline: 1.1rem;
    padding-block-end: 3rem;
  }

  main {
    display: flex;
    flex-direction: column;
    gap: 0.9rem;
  }

  h2 {
    margin-block-start: 1rem;
    font-size: 1.3rem;
  }

  /* La columna no puede ser más ancha que la pantalla, y con la letra muy grande la sangría
     encoge. */
  ul {
    margin: 0;
    padding-inline-start: clamp(1rem, 100vw - 15rem, 1.3rem);
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    overflow-wrap: anywhere;
    gap: 0.5rem;
  }

  a {
    color: var(--color-action);
  }
</style>
