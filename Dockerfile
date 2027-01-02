# ==============================================================================
# CocinameTu (cocinametu.es) — Imagen Unificada Zero-Cloud-AI & Post-Cuántica
# Compila el frontend Svelte 5 + WebAssembly (`wasm-web`) y el servidor ciego
# Axum (`recetario-relay-server`) en un único binario ligero sin dependencias IA.
# ==============================================================================

# rust:1.93-bookworm
FROM rust:1.93-bookworm@sha256:7c4ae649a84014c467d79319bbf17ce2632ae8b8be123ac2fb2ea5be46823f31 AS builder

# node:22.24.0-bookworm-slim
COPY --from=node:22.24.0-bookworm-slim@sha256:c88745c2d38bc82ba20d2bdfdb18423b1d2b8968dbcfc6dbae140044ed14b31e /usr/local/ /usr/local/

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates pkg-config \
    && corepack enable pnpm \
    && rustup target add wasm32-unknown-unknown \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /build

COPY Cargo.toml Cargo.lock ./
# `.cargo/config.toml` fija `getrandom_backend="wasm_js"` para wasm32; sin él `wasm-web` no compila.
COPY .cargo ./.cargo
# `apps/web-pwa` y `apps/ui-shared` extienden `../../tsconfig.base.json`.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml tsconfig.base.json ./
COPY assets ./assets
COPY crates ./crates
COPY apps ./apps

# 1. Instalar dependencias JS offline-friendly y compilar `wasm-web` + bundle estático `apps/web-pwa/dist`
RUN pnpm install --frozen-lockfile \
    && pnpm --filter @recetario/web-pwa build

# 2. Compilar el micro-servidor ciego en modo release
RUN cargo build --locked -p recetario-relay-server --release

# ==============================================================================
# Etapa Runtime Mínima (sin compiladores, usuario sin privilegios)
# ==============================================================================
# debian:bookworm-slim
FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home --shell /usr/sbin/nologin cocinametu \
    && mkdir -p /srv/www /var/lib/cocinametu \
    && chown -R cocinametu:cocinametu /var/lib/cocinametu

COPY --from=builder /build/target/release/recetario-relay-server /usr/local/bin/recetario-relay-server
COPY --from=builder /build/apps/web-pwa/dist /srv/www

RUN chmod 0555 /usr/local/bin/recetario-relay-server \
    && chmod -R a+rX,go-w /srv/www

# Aquí se monta la carpeta con la aplicación de Android (`docker-compose.yml`).
RUN mkdir -p /srv/www/descargas

USER cocinametu
WORKDIR /var/lib/cocinametu

# Almacén ciego en disco local (SHARING_SPEC §4): `index.sqlite`, `shares/`, `mailboxes/`, `print/`,
# `spaces.sqlite` y `spaces/` cuelgan de RELAY_DATA_DIR (alias: DATA_DIR). No hay almacenamiento de objetos externo.
#   MAX_STORAGE_GB  cuota total del almacén; al superarla se purga lo caducado y, si no basta, se responde 507.
#   SHARE_TTL_DAYS  caducidad por defecto y máxima de los enlaces compartidos (1-365); también los
#                   días sin actividad tras los que se borra un buzón sin sobres pendientes.
# Opcionales, sin valor por defecto en la imagen:
#   PRINT_CHECKOUT_BASE_URL     URL del checkout alojado de la imprenta; sin ella el servidor solo calcula
#                               presupuestos, rechaza los pedidos (503) y no acepta PDF de imprenta.
#   PRINT_CHECKOUT_MERCHANT_ID  identificador de comercio que se añade a la URL del checkout.
#   RELAY_PUBLIC_BASE_URL       origen público con el que se construyen las URL de los PDF (https://cocinametu.es).
#   PRINT_MAX_PDF_MB            tamaño máximo de cada PDF temporal de impresión (64).
ENV RELAY_BIND_ADDR=0.0.0.0:8787 \
    RELAY_STATIC_DIR=/srv/www \
    RELAY_DATA_DIR=/var/lib/cocinametu \
    MAX_STORAGE_GB=20 \
    SHARE_TTL_DAYS=90

EXPOSE 8787

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8787/healthz || exit 1

ENTRYPOINT ["/usr/local/bin/recetario-relay-server"]
