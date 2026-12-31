# ==============================================================================
# CocinameTu (cocinametu.es) — Imagen Unificada Zero-Cloud-AI & Post-Cuántica
# Compila el frontend Svelte 5 + WebAssembly (`wasm-web`) y el servidor ciego
# Axum (`recetario-relay-server`) en un único binario ligero sin dependencias IA.
# ==============================================================================

FROM rust:1.93-bookworm AS builder

RUN apt-get update \
    && apt-get install -y --no-install-recommends curl ca-certificates gnupg pkg-config \
    && curl -fsSL https://deb.nodesource.com/setup_22.x | bash - \
    && apt-get install -y --no-install-recommends nodejs \
    && corepack enable \
    && rustup target add wasm32-unknown-unknown \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /build

COPY Cargo.toml Cargo.lock ./
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY assets ./assets
COPY crates ./crates
COPY apps ./apps

# 1. Instalar dependencias JS offline-friendly y compilar `wasm-web` + bundle estático `apps/web-pwa/dist`
RUN pnpm install --frozen-lockfile \
    && pnpm --filter @recetario/web-pwa build

# 2. Compilar el micro-servidor ciego en modo release
RUN cargo build -p recetario-relay-server --release

# ==============================================================================
# Etapa Runtime Mínima (sin compiladores, usuario sin privilegios)
# ==============================================================================
FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home --shell /usr/sbin/nologin cocinametu \
    && mkdir -p /srv/www /var/lib/cocinametu \
    && chown -R cocinametu:cocinametu /srv/www /var/lib/cocinametu

COPY --from=builder --chown=cocinametu:cocinametu /build/target/release/recetario-relay-server /usr/local/bin/recetario-relay-server
COPY --from=builder --chown=cocinametu:cocinametu /build/apps/web-pwa/dist /srv/www

USER cocinametu
WORKDIR /var/lib/cocinametu

ENV RELAY_BIND_ADDR=0.0.0.0:8787 \
    RELAY_STATIC_DIR=/srv/www \
    RELAY_DATA_DIR=/var/lib/cocinametu

EXPOSE 8787

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8787/healthz || exit 1

ENTRYPOINT ["/usr/local/bin/recetario-relay-server"]
