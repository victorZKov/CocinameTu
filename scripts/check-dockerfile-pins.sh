#!/usr/bin/env bash
# Verifica que el Dockerfile no ejecute scripts remotos por tubería a un intérprete
# y que todas las referencias externas (`FROM` y `COPY --from=<imagen>`) estén
# fijadas por digest SHA-256 (`@sha256:...`).

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DOCKERFILE="${1:-${ROOT_DIR}/Dockerfile}"

if [[ ! -f "$DOCKERFILE" ]]; then
  echo "Error: no existe el archivo '$DOCKERFILE'." >&2
  exit 2
fi

if grep -nE '\|\s*(/[^[:space:]]*/)?(env[[:space:]]+)?(ba|da|z|k|a)?sh([[:space:]]|$)' "$DOCKERFILE"; then
  echo "Error: se detectó una tubería hacia un intérprete de shell en $DOCKERFILE." >&2
  exit 1
fi

stages=""
line_no=0
status=0

while IFS= read -r raw_line || [[ -n "$raw_line" ]]; do
  line_no=$((line_no + 1))
  # Recorta espacios iniciales
  line="${raw_line#"${raw_line%%[![:space:]]*}"}"

  # Ignora líneas vacías o comentarios
  if [[ -z "$line" || "$line" == \#* ]]; then
    continue
  fi

  if [[ "$line" =~ ^FROM[[:space:]]+([^[:space:]]+)([[:space:]]+[Aa][Ss][[:space:]]+([^[:space:]]+))? ]]; then
    image="${BASH_REMATCH[1]}"
    stage="${BASH_REMATCH[3]:-}"

    # Si `image` no es un alias de etapa previo, debe llevar @sha256:<64 hex>
    is_stage=0
    for s in $stages; do
      if [[ "$image" == "$s" ]]; then
        is_stage=1
        break
      fi
    done

    if [[ "$is_stage" -eq 0 && ! "$image" =~ @sha256:[0-9a-f]{64}$ ]]; then
      echo "Error ($DOCKERFILE:$line_no): FROM '$image' no está fijado con @sha256:<64 hex>." >&2
      status=1
    fi

    if [[ -n "$stage" ]]; then
      stages="$stages $stage"
    fi
  elif [[ "$line" =~ ^COPY[[:space:]]+.*--from=([^[:space:]]+) ]]; then
    source_ref="${BASH_REMATCH[1]}"
    is_stage=0
    for s in $stages; do
      if [[ "$source_ref" == "$s" ]]; then
        is_stage=1
        break
      fi
    done

    if [[ "$is_stage" -eq 0 && ! "$source_ref" =~ @sha256:[0-9a-f]{64}$ ]]; then
      echo "Error ($DOCKERFILE:$line_no): COPY --from='$source_ref' no está fijado con @sha256:<64 hex>." >&2
      status=1
    fi
  fi
done < "$DOCKERFILE"

if [[ "$status" -ne 0 ]]; then
  exit "$status"
fi

echo "✓ Dockerfile verificado: sin tuberías a shell y todas las imágenes fijadas por @sha256."
