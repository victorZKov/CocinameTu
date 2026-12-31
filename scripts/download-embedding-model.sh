#!/usr/bin/env bash
# Descarga reproducible de modelos de embeddings locales para crates/local-embed (Candle)
# con verificación estricta SHA-256. No sube los .safetensors a Git (.gitignore).
#
# Uso:
#   ./scripts/download-embedding-model.sh [bge-micro-v2 | multilingual-e5-small]

set -euo pipefail

PROFILE="${1:-bge-micro-v2}"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET_DIR="${ROOT_DIR}/assets/models/${PROFILE}"

compute_sha256() {
  local file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$file" | awk '{print $1}'
  else
    echo "Error: se requiere sha256sum o shasum para verificar integridad." >&2
    exit 1
  fi
}

download_and_verify() {
  local url="$1"
  local dest="$2"
  local expected_sha="$3"

  if [[ -f "$dest" ]]; then
    local current_sha
    current_sha="$(compute_sha256 "$dest")"
    if [[ "$current_sha" == "$expected_sha" ]]; then
      echo "✓ Ya descargado y verificado: $(basename "$dest")"
      return 0
    fi
    rm -f "$dest"
  fi

  echo "↓ Descargando $(basename "$dest") ..."
  local tmp_file="${dest}.part"
  curl -fL --retry 3 --retry-delay 2 "$url" -o "$tmp_file"

  local actual_sha
  actual_sha="$(compute_sha256 "$tmp_file")"
  if [[ "$actual_sha" != "$expected_sha" ]]; then
    rm -f "$tmp_file"
    echo "✗ Error SHA-256 en $(basename "$dest"):" >&2
    echo "  Esperado: ${expected_sha}" >&2
    echo "  Recibido: ${actual_sha}" >&2
    exit 1
  fi

  mv "$tmp_file" "$dest"
  echo "✓ Verificado SHA-256: $(basename "$dest")"
}

case "$PROFILE" in
  bge-micro-v2)
    REPO="TaylorAI/bge-micro-v2"
    SHA_CONFIG="86d7047bf568a9263c7020fb4950741b19b1df3de3539385d83d9e3df1e56c5b"
    SHA_TOKENIZER="cb374d6bc042c22455946f4e09a89d29882a199fdaf8fb25be00dc8b8857a448"
    SHA_WEIGHTS="792472b64c3ca1c725e55f6a9d2a58143d4ce6b3ffde05bf55bc8427cb3733c8"
    ;;
  multilingual-e5-small)
    REPO="intfloat/multilingual-e5-small"
    SHA_CONFIG="69137736cab8b8903a07fe8afaafdda25aac55415a12a55d1bffa9f581abf959"
    SHA_TOKENIZER="0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39"
    SHA_WEIGHTS="1a55775f53449dac10a2bcbc312469fac40b96d53198c407081a831f81c98477"
    ;;
  *)
    echo "Perfil desconocido: '${PROFILE}'. Usa 'bge-micro-v2' (~34 MB) o 'multilingual-e5-small'." >&2
    exit 2
    ;;
esac

mkdir -p "$TARGET_DIR"
BASE_URL="https://huggingface.co/${REPO}/resolve/main"

download_and_verify "${BASE_URL}/config.json" "${TARGET_DIR}/config.json" "$SHA_CONFIG"
download_and_verify "${BASE_URL}/tokenizer.json" "${TARGET_DIR}/tokenizer.json" "$SHA_TOKENIZER"
download_and_verify "${BASE_URL}/model.safetensors" "${TARGET_DIR}/model.safetensors" "$SHA_WEIGHTS"

echo "Modelo '${PROFILE}' listo y verificado en ${TARGET_DIR}"
