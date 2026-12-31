<script lang="ts">
  import type { DishCategory } from '../types.js';

  interface Props {
    category: DishCategory;
    size?: number;
  }

  let { category, size = 56 }: Props = $props();

  const meta: Record<DishCategory, { label: string; stroke: string; accent: string }> = {
    starter: { label: 'Entrantes y tapas', stroke: '#0E6945', accent: '#26C485' },
    soup: { label: 'Plato de cuchara', stroke: '#9E340D', accent: '#FF6B35' },
    main: { label: 'Plato principal', stroke: '#7A5200', accent: '#FFB800' },
    dessert: { label: 'Postre casero', stroke: '#9B1B3F', accent: '#E83F6F' },
    sauce: { label: 'Salsa y despensa', stroke: '#0E6945', accent: '#26C485' },
    drink: { label: 'Bebida casera', stroke: '#9B1B3F', accent: '#E83F6F' },
  };

  let current = $derived(meta[category]);
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 64 64"
  fill="none"
  aria-hidden="true"
  class="cat-illustration"
>
  <circle cx="32" cy="32" r="28" fill="#FFFFFF" fill-opacity="0.72" />
  {#if category === 'soup'}
    <path
      d="M14 33h36c0 10.5-8 17-18 17s-18-6.5-18-17Z"
      fill={current.accent}
      fill-opacity="0.22"
      stroke={current.stroke}
      stroke-width="2.6"
      stroke-linejoin="round"
    />
    <path
      d="M23 25c0-3 2.5-4.5 2.5-7.5M32 25c0-3 2.5-4.5 2.5-7.5M41 25c0-3 2.5-4.5 2.5-7.5"
      stroke={current.stroke}
      stroke-width="2.4"
      stroke-linecap="round"
    />
  {:else if category === 'dessert'}
    <path
      d="M18 42h28l-3-14c-4 2.5-7.5 2.5-11 0-3.5 2.5-7 2.5-11 0l-3 14Z"
      fill={current.accent}
      fill-opacity="0.24"
      stroke={current.stroke}
      stroke-width="2.6"
      stroke-linejoin="round"
    />
    <circle cx="32" cy="20" r="4" fill={current.accent} stroke={current.stroke} stroke-width="2.2" />
  {:else if category === 'starter'}
    <ellipse
      cx="32"
      cy="36"
      rx="18"
      ry="11"
      fill={current.accent}
      fill-opacity="0.22"
      stroke={current.stroke}
      stroke-width="2.6"
    />
    <circle cx="26" cy="35" r="3.2" fill={current.accent} />
    <circle cx="36" cy="33" r="3.2" fill={current.stroke} />
    <path d="M31 24c2-4 6-5 9-4-1 4-4 6-9 4Z" fill={current.accent} />
  {:else if category === 'sauce'}
    <rect
      x="22"
      y="22"
      width="20"
      height="26"
      rx="6"
      fill={current.accent}
      fill-opacity="0.22"
      stroke={current.stroke}
      stroke-width="2.6"
    />
    <path d="M25 18h14" stroke={current.stroke} stroke-width="2.8" stroke-linecap="round" />
  {:else if category === 'drink'}
    <path
      d="M22 18h20l-3 28H25L22 18Z"
      fill={current.accent}
      fill-opacity="0.22"
      stroke={current.stroke}
      stroke-width="2.6"
      stroke-linejoin="round"
    />
    <path d="M35 13l5 5" stroke={current.stroke} stroke-width="2.4" stroke-linecap="round" />
  {:else}
    <path
      d="M16 38a16 16 0 0 1 32 0H16Z"
      fill={current.accent}
      fill-opacity="0.22"
      stroke={current.stroke}
      stroke-width="2.6"
      stroke-linejoin="round"
    />
    <circle cx="32" cy="19" r="3" fill={current.stroke} />
    <path d="M12 42h40" stroke={current.stroke} stroke-width="2.8" stroke-linecap="round" />
  {/if}
</svg>
