import { svelte } from '@sveltejs/vite-plugin-svelte';
import type { Component } from 'svelte';
import { render } from 'svelte/server';
import { createServer } from 'vite';
import { afterAll, describe, expect, it } from 'vitest';
import type { RecipeCardItem, ScaledRecipe } from './types.js';

type AnySvelteComponent = Component<Record<string, unknown>>;

function makeBaseRecipe(): RecipeCardItem {
  return {
    doc: {
      schema_version: 1,
      id: 'rec-salmorejo',
      title: 'Salmorejo Cordobés',
      author_note: null,
      servings_base: 4,
      prep_minutes: 15,
      cook_minutes: 0,
      difficulty: 'easy',
      category: 'soup',
      flavors: { sweet: 1, salty: 2, sour: 2, bitter: 0, umami: 2, spicy: 0 },
      ingredients: [
        {
          id: 'ing-1',
          display_text: '1 kg de tomate',
          canonical_food_id: 'tomate',
          quantity_value: 1,
          quantity_unit: 'kg',
          normalized_grams: 1000,
          scaling_mode: 'linear',
          optional: false,
        },
        {
          id: 'ing-2',
          display_text: '1 diente de ajo',
          canonical_food_id: 'ajo',
          quantity_value: 1,
          quantity_unit: 'diente',
          normalized_grams: 5,
          scaling_mode: 'sublinear_spice',
          optional: false,
        },
        {
          id: 'ing-3',
          display_text: 'sal al gusto',
          canonical_food_id: 'sal',
          quantity_value: null,
          quantity_unit: null,
          normalized_grams: null,
          scaling_mode: 'linear',
          optional: false,
        },
      ],
      steps: [
        {
          step_number: 1,
          instruction: 'Triturar 1 kg de tomate con 1 diente de ajo y sal al gusto.',
          timer_seconds: null,
          temperature_celsius: null,
        },
      ],
    },
    slug: 'salmorejo-cordobes',
    total_minutes: 15,
    dietary_flags: [],
    times_cooked: 0,
    family_rating: null,
    cover_data_url: null,
  };
}

function makeScaledFor8(base: RecipeCardItem): ScaledRecipe {
  return {
    base_servings: 4,
    target_servings: 8,
    ingredients: [
      {
        item: {
          ...base.doc.ingredients[0]!,
          display_text: '2 kg de tomate',
          quantity_value: 2,
          normalized_grams: 2000,
        },
        applied_factor: 2,
        culinary_notice: null,
      },
      {
        item: {
          ...base.doc.ingredients[1]!,
          display_text: '1.6 dientes de ajo',
          quantity_value: 1.6,
          normalized_grams: 8,
        },
        applied_factor: 1.6,
        culinary_notice: null,
      },
      {
        item: {
          ...base.doc.ingredients[2]!,
          display_text: 'sal al gusto',
        },
        applied_factor: 2,
        culinary_notice: null,
      },
    ],
    steps: [
      {
        step_number: 1,
        instruction: 'Triturar 2 kg de tomate con 1.6 dientes de ajo y sal al gusto.',
        timer_seconds: null,
        temperature_celsius: null,
      },
    ],
    notices: [],
  };
}

describe('UI-07: scaled ingredients and steps display scaled display_text', () => {
  let serverPromise: ReturnType<typeof createServer> | null = null;
  let cacheDir: string | null = null;

  async function getServer() {
    if (!serverPromise) {
      const osSpec = 'node:os';
      const pathSpec = 'node:path';
      const os = (await import(/* @vite-ignore */ osSpec)) as { tmpdir: () => string };
      const path = (await import(/* @vite-ignore */ pathSpec)) as {
        join: (...parts: string[]) => string;
      };
      cacheDir = path.join(os.tmpdir(), `cocinametu-vitest-${crypto.randomUUID()}`);
      serverPromise = createServer({
        configFile: false,
        cacheDir,
        plugins: [svelte({ compilerOptions: { dev: false } })],
        server: { middlewareMode: true },
        appType: 'custom',
        optimizeDeps: { noDiscovery: true },
        logLevel: 'silent',
      });
    }
    return serverPromise;
  }

  afterAll(async () => {
    if (serverPromise) {
      const server = await serverPromise;
      await server.close();
    }
    if (cacheDir) {
      const fsSpec = 'node:fs';
      const fs = (await import(/* @vite-ignore */ fsSpec)) as {
        rmSync: (p: string, opts: { recursive: boolean; force: boolean }) => void;
      };
      fs.rmSync(cacheDir, { recursive: true, force: true });
    }
  });

  it('RecipeDetailView renders scaled display_text and scaled steps when servings change', async () => {
    const server = await getServer();
    const mod = (await server.ssrLoadModule(
      new URL('./views/RecipeDetailView.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };

    const item = makeBaseRecipe();
    const baseProps = {
      item,
      scaled: null,
      nutrition: null,
      selectedGoal: null,
      suggestions: [],
      onBack: () => {},
      onServingsChange: () => {},
      onSelectGoal: () => {},
      onSaveVariant: () => {},
      onPhoto: () => {},
      onSend: () => {},
      onEdit: () => {},
      onDelete: () => {},
      onCook: () => {},
    };

    const unscaledHtml = render(mod.default, { props: baseProps }).body;
    expect(unscaledHtml).toMatch(/<li[^>]*>1 kg de tomate<\/li>/);
    expect(unscaledHtml).toMatch(/<li[^>]*>1 diente de ajo<\/li>/);
    expect(unscaledHtml).toMatch(/<li[^>]*>sal al gusto<\/li>/);
    expect(unscaledHtml).toContain('Triturar 1 kg de tomate con 1 diente de ajo y sal al gusto.');

    const scaledHtml = render(mod.default, {
      props: {
        ...baseProps,
        scaled: makeScaledFor8(item),
      },
    }).body;

    expect(scaledHtml).toMatch(/<li[^>]*>2 kg de tomate<\/li>/);
    expect(scaledHtml).toMatch(/<li[^>]*>1\.6 dientes de ajo<\/li>/);
    expect(scaledHtml).toMatch(/<li[^>]*>sal al gusto<\/li>/);
    expect(scaledHtml).toContain('Triturar 2 kg de tomate con 1.6 dientes de ajo y sal al gusto.');
    expect(scaledHtml).not.toContain('1 kg de tomate');
    expect(scaledHtml).not.toContain('1 diente de ajo');
    expect(scaledHtml).not.toContain('2 kg 2 kg de tomate');
  });

  it('ActiveCookingView renders scaled ingredients and scaled steps', async () => {
    const server = await getServer();
    const mod = (await server.ssrLoadModule(
      new URL('./views/ActiveCookingView.svelte', import.meta.url).pathname,
    )) as { default: AnySvelteComponent };

    const item = makeBaseRecipe();
    const scaled = makeScaledFor8(item);
    const { body } = render(mod.default, {
      props: {
        recipe: { ...item.doc, steps: scaled.steps },
        ingredients: scaled.ingredients.map((entry) => entry.item.display_text),
        onSetWakeLock: async () => false,
        onExit: () => {},
      },
    });

    expect(body).toMatch(/<li[^>]*>2 kg de tomate<\/li>/);
    expect(body).toMatch(/<li[^>]*>1\.6 dientes de ajo<\/li>/);
    expect(body).toMatch(/<li[^>]*>sal al gusto<\/li>/);
    expect(body).not.toContain('1 kg de tomate');
  });

  it('RecipeDetailView and PublicShareViewerView do not compute or round ingredient quantities in TS', async () => {
    const fsSpec = 'node:fs';
    const fs = (await import(/* @vite-ignore */ fsSpec)) as {
      readFileSync: (path: string, enc: 'utf8') => string;
    };
    const detailSrc = fs.readFileSync(
      new URL('./views/RecipeDetailView.svelte', import.meta.url).pathname,
      'utf8',
    );
    const publicViewerSrc = fs.readFileSync(
      new URL('../../web-pwa/src/routes/PublicShareViewerView.svelte', import.meta.url).pathname,
      'utf8',
    );

    expect(detailSrc).toContain('entry.item');
    expect(detailSrc).toContain('ingredient.display_text');
    expect(detailSrc).not.toContain('quantity_value');
    expect(publicViewerSrc).toContain('entry.item.display_text');
    expect(publicViewerSrc).not.toContain('quantity_value');
    expect(publicViewerSrc).not.toContain('Math.round');
  });
});
