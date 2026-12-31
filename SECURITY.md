# Política de Seguridad (`SECURITY.md`)

En **CocinameTu** la privacidad familiar y el cifrado de extremo a extremo (*Local-First & Zero-Cloud-AI*) son pilares esenciales del proyecto. Agradecemos cualquier auditoría responsable sobre nuestros crates criptográficos (`crates/crypto`, `crates/wasm-web`), el servidor ciego (`crates/relay-server`) o las aplicaciones cliente (`apps/tauri-app`, `apps/web-pwa`).

## Versiones con Soporte de Seguridad

Las correcciones de seguridad se aplican y publican de forma continua sobre la rama principal:

| Versión / Rama | Recibe correcciones de seguridad |
| :--- | :---: |
| Rama `main` (y despliegue activo en `cocinametu.es`) | Sí |
| Commits o ramas anteriores no integradas en `main` | No |

## Cómo Comunicar una Vulnerabilidad de Forma Privada

Utiliza exclusivamente el canal oficial de **avisos privados de vulnerabilidades de GitHub**:

1. Entra en la pestaña **Security** del repositorio (`https://github.com/victorZKov/CocinameTu/security`).
2. Pulsa en **Report a vulnerability** (`https://github.com/victorZKov/CocinameTu/security/advisories/new`).
3. Envía el formulario privado para abrir un borrador de aviso accesible únicamente para quien mantiene el proyecto y para ti.

## Qué Incluir en el Aviso

Para poder reproducir, evaluar y corregir el problema con rapidez, incluye en la medida de lo posible:

- **Componente afectado:** crate o paquete concreto (por ejemplo `crates/crypto`, `crates/relay-server`, `crates/wasm-web` o `apps/web-pwa`) y hash del commit revisado.
- **Pasos de reproducción:** prueba de concepto mínima, test en Rust o petición HTTP que demuestre el fallo.
- **Impacto estimado:** qué garantía de seguridad o privacidad se ve comprometida (exposición de metadatos en el relay, validación criptográfica, cabeceras web, denegación de servicio o agotamiento de almacenamiento).
- **Mitigación propuesta (opcional):** si ya has identificado la causa raíz o una corrección candidata.

## Compromiso de Divulgación Responsable

- **No abras incidencias públicas (`Issues`), discusiones ni *Pull Requests* públicos** para informar de vulnerabilidades de seguridad antes de que la corrección esté publicada en `main`.
- Confirmaremos la recepción del aviso privado a través del propio panel de *GitHub Security Advisories*, trabajaremos contigo en la validación del parche y publicaremos el aviso coordinado una vez desplegada la versión corregida.
