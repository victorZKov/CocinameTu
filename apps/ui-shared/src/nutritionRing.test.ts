import { describe, expect, it } from 'vitest';
import { RING_CIRCUMFERENCE, ringDashOffset, roundCoveragePercent } from './nutritionRing.js';

describe('ringDashOffset', () => {
  it('draws a completely empty ring when the Rust fraction is 0', () => {
    expect(ringDashOffset(0)).toBeCloseTo(RING_CIRCUMFERENCE, 8);
  });

  it('draws half a ring when the Rust fraction is 0.5', () => {
    expect(ringDashOffset(0.5)).toBeCloseTo(RING_CIRCUMFERENCE * 0.5, 8);
  });

  it('draws a full ring when the Rust fraction is 1 and clamps out-of-range inputs', () => {
    expect(ringDashOffset(1)).toBeCloseTo(0, 8);
    expect(ringDashOffset(1.4)).toBeCloseTo(0, 8);
    expect(ringDashOffset(-0.2)).toBeCloseTo(RING_CIRCUMFERENCE, 8);
    expect(ringDashOffset(Number.NaN)).toBeCloseTo(RING_CIRCUMFERENCE, 8);
  });
});

describe('roundCoveragePercent', () => {
  it('rounds the 0-100 coverage returned by Rust without rescaling <= 1 values', () => {
    expect(roundCoveragePercent(0.8)).toBe(1);
    expect(roundCoveragePercent(1)).toBe(1);
    expect(roundCoveragePercent(91.6)).toBe(92);
    expect(roundCoveragePercent(100)).toBe(100);
  });
});
