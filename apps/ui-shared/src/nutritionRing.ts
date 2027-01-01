export const RING_RADIUS = 32;
export const RING_CIRCUMFERENCE = 2 * Math.PI * RING_RADIUS;

/** Convierte una fracción normalizada `[0, 1]` calculada en Rust a `stroke-dashoffset`. */
export function ringDashOffset(fraction: number): number {
  const clamped = Number.isFinite(fraction) ? Math.max(0, Math.min(1, fraction)) : 0;
  return RING_CIRCUMFERENCE * (1 - clamped);
}

/** Redondea el porcentaje de cobertura devuelto por Rust (`[0, 100]`). */
export function roundCoveragePercent(coverage: number): number {
  return Number.isFinite(coverage) ? Math.round(coverage) : 0;
}
