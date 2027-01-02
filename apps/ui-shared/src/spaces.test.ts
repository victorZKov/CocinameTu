import { compile } from 'svelte/compiler';
import { createServer, type Plugin } from 'vite';
import { afterAll, afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { findElements, installMockDom, restoreDom, MockElement, type MockDocument } from './mockDom.js';
import { createSpaceSync } from './spaceSync.js';
import { noticeDay, noticeText, peopleNames, whoPutIt } from './spaceWords.js';
import type {
  RecetarioBackend,
  RecipeCardItem,
  RecipeSpaceMark,
  SpaceMemberView,
  SpaceNotice,
  SpaceView,
} from './types.js';

function mark(spaceId: string, author: string, mine: boolean, canRetire = mine): RecipeSpaceMark {
  const family = spaceId === 'fam';
  return {
    space_id: spaceId,
    name: family ? 'Familia García' : 'Amigos del pueblo',
    color: family ? 0 : 1,
    author_name: author,
    mine,
    can_retire: canRetire,
  };
}

function card(id: string, title: string, spaces?: RecipeSpaceMark[], readOnly = false): RecipeCardItem {
  return {
    doc: {
      schema_version: 1,
      id,
      title,
      author_note: null,
      servings_base: 4,
      prep_minutes: 0,
      cook_minutes: 50,
      difficulty: 'easy',
      category: 'main',
      flavors: { sweet: 0, salty: 0, sour: 0, bitter: 0, umami: 0, spicy: 0 },
      ingredients: [],
      steps: [],
    },
    slug: id,
    total_minutes: 50,
    dietary_flags: [],
    times_cooked: 0,
    family_rating: null,
    cover_data_url: null,
    ...(spaces ? { spaces, read_only: readOnly } : {}),
  };
}

function member(id: string, name: string, extra: Partial<SpaceMemberView> = {}): SpaceMemberView {
  return { member_id: id, name, admin: false, founder: false, me: false, ...extra };
}

function space(id: string, name: string, extra: Partial<SpaceView> = {}): SpaceView {
  return {
    space_id: id,
    name,
    color: 0,
    status: 'active',
    my_name: 'Victor',
    admin: true,
    can_close: true,
    last_admin: true,
    members: [member('yo', 'Victor', { admin: true, founder: true, me: true }), member('lola', 'Lola')],
    requests: [],
    recipe_count: 0,
    muted: false,
    unsent_changes: 0,
    ...extra,
  };
}

function notice(id: string, kind: SpaceNotice['kind'], extra: Partial<SpaceNotice> = {}): SpaceNotice {
  return {
    id,
    space_id: 'fam',
    space_name: 'Familia García',
    kind,
    person: 'Rosa',
    count: 1,
    recipe_id: null,
    member_id: null,
    at: Date.now() / 1000,
    seen: false,
    ...extra,
  };
}

/** Backend con memoria. `web` lo deja sin buzones. */
function makeBackend(web = false) {
  const data = {
    recipes: [
      card('lentejas', 'Lentejas', []),
      card('croquetas', 'Croquetas', [mark('fam', 'Rosa', false)], true),
      card('arroz', 'Arroz al horno', [mark('fam', 'Victor', true), mark('ami', 'Victor', true)]),
      card('gachas', 'Gachas', [mark('ami', 'Paco', false)], true),
    ],
    spaces: [space('fam', 'Familia García'), space('ami', 'Amigos del pueblo', { color: 1 })],
    notices: [] as SpaceNotice[],
  };
  const base = {
    runtimeKind: 'tauri',
    canImportLinks: false,
    canMakeBook: false,
    setup: vi.fn(async () => ({ done: true, lock: false, locked: false, way: null })),
    listRecipes: vi.fn(async () => structuredClone(data.recipes)),
    searchHybrid: vi.fn(async (query: string) => ({
      items: data.recipes.filter((item) => item.doc.title.toLowerCase().includes(query)),
      detected_filters: {},
      elapsed_ms: 1,
    })),
    scaleRecipe: vi.fn(async () => ({
      base_servings: 4,
      target_servings: 4,
      ingredients: [],
      steps: [],
      notices: [],
    })),
    analyzeNutrition: vi.fn(async () => null),
    listShareLinks: vi.fn(async () => []),
    deleteRecipe: vi.fn(async (id: string) => {
      data.recipes = data.recipes.filter((item) => item.doc.id !== id);
    }),
  };
  const change = (id: string, next: (item: SpaceView) => SpaceView) => {
    data.spaces = data.spaces.map((item) => (item.space_id === id ? next(item) : item));
  };
  const mailboxes = {
    listSpaces: vi.fn(async () => structuredClone(data.spaces)),
    syncSpaces: vi.fn(async () => ({ offline: false })),
    listNotices: vi.fn(async () => structuredClone(data.notices)),
    markNoticesSeen: vi.fn(async () => {
      data.notices = data.notices.map((item) => ({ ...item, seen: true }));
    }),
    createSpace: vi.fn(async (name: string, myName: string) => {
      const created = space('nuevo', name, { my_name: myName });
      data.spaces = [...data.spaces, created];
      return created;
    }),
    previewSpaceInvite: vi.fn(async () => ({
      space_id: 'vec',
      space_name: 'Vecinos',
      invited_by: 'Rosa',
      status: null,
    })),
    requestJoinSpace: vi.fn(async (_text: string, myName: string) => {
      const joined = space('vec', 'Vecinos', { status: 'waiting', my_name: myName, members: [] });
      data.spaces = [...data.spaces, joined];
      return joined;
    }),
    admitToSpace: vi.fn(async (id: string) => change(id, (item) => ({ ...item, requests: [] }))),
    rejectFromSpace: vi.fn(async (id: string) => change(id, (item) => ({ ...item, requests: [] }))),
    leaveSpace: vi.fn(async (id: string) => change(id, (item) => ({ ...item, status: 'left' }))),
    putRecipeInSpace: vi.fn(async () => {}),
    retireRecipeFromSpace: vi.fn(async () => {}),
    saveSpaceRecipeCopy: vi.fn(async (id: string) => {
      const source = data.recipes.find((item) => item.doc.id === id)!;
      data.recipes = [...data.recipes, card('copia', source.doc.title, [])];
      return 'copia';
    }),
  };
  const backend = (web ? base : { ...base, ...mailboxes }) as unknown as RecetarioBackend &
    typeof base &
    typeof mailboxes;
  return { data, backend };
}

describe('Buzones compartidos en la aplicación', () => {
  let serverPromise: ReturnType<typeof createServer> | null = null;
  let cacheDir: string | null = null;
  let doc: MockDocument;
  let close: (() => void) | null = null;

  async function getServer() {
    if (!serverPromise) {
      const [osSpec, pathSpec, fsSpec] = ['node:os', 'node:path', 'node:fs'];
      const os = (await import(/* @vite-ignore */ osSpec!)) as { tmpdir: () => string };
      const path = (await import(/* @vite-ignore */ pathSpec!)) as {
        join: (...parts: string[]) => string;
      };
      const fs = (await import(/* @vite-ignore */ fsSpec!)) as {
        readFileSync: (path: string, enc: 'utf8') => string;
      };
      cacheDir = path.join(os.tmpdir(), `cocinametu-vitest-${crypto.randomUUID()}`);
      const plugin: Plugin = {
        name: 'svelte-spaces-client-harness',
        enforce: 'pre',
        load(id) {
          if (!id.endsWith('.svelte')) return null;
          return compile(fs.readFileSync(id, 'utf8'), { filename: id, generate: 'client', dev: false })
            .js.code;
        },
      };
      serverPromise = createServer({
        configFile: false,
        cacheDir,
        plugins: [plugin],
        server: { middlewareMode: true },
        appType: 'custom',
        optimizeDeps: { noDiscovery: true },
        ssr: { noExternal: ['svelte'], resolve: { conditions: ['browser'] } },
        logLevel: 'silent',
      });
    }
    return serverPromise;
  }

  beforeEach(() => {
    doc = installMockDom();
  });

  afterEach(() => {
    close?.();
    close = null;
    restoreDom();
  });

  afterAll(async () => {
    await (await serverPromise)?.close();
    if (!cacheDir) return;
    const fsSpec = 'node:fs';
    const fs = (await import(/* @vite-ignore */ fsSpec)) as {
      rmSync: (p: string, opts: { recursive: boolean; force: boolean }) => void;
    };
    fs.rmSync(cacheDir, { recursive: true, force: true });
  });

  async function open(backend: unknown) {
    const server = await getServer();
    const svelte = (await server.ssrLoadModule('svelte')) as {
      mount: (component: unknown, options: unknown) => { openInvite: (link: string) => void };
      unmount: (instance: unknown) => void;
      flushSync: () => void;
    };
    const shell = (await server.ssrLoadModule(
      new URL('./AppShell.svelte', import.meta.url).pathname,
    )) as { default: unknown };
    const app = svelte.mount(shell.default, { target: doc.body, props: { backend } });
    close = () => svelte.unmount(app);

    const settle = async () => {
      for (let round = 0; round < 6; round += 1) {
        svelte.flushSync();
        await new Promise((done) => setTimeout(done, 0));
      }
      svelte.flushSync();
    };
    const main = () => findElements(doc.body, 'main')[0]!;
    /** Texto de la pantalla, con los espacios juntados. */
    const text = () => main().textContent.replace(/\s+/g, ' ');
    const title = () => findElements(main(), 'h1')[0]?.textContent ?? '';
    const buttons = () => findElements(doc.body, 'button');
    const name = (el: MockElement) =>
      (el.getAttribute('aria-label') ?? el.textContent).replace(/\s+/g, ' ').trim();
    const has = (label: string | RegExp) => buttons().some((el) => fits(name(el), label));
    const fits = (value: string, label: string | RegExp) =>
      typeof label === 'string' ? value === label : label.test(value);
    const press = async (label: string | RegExp) => {
      const found = buttons().find((el) => fits(name(el), label));
      if (!found) throw new Error(`No hay botón ${label}: ${buttons().map(name).join(' | ')}`);
      found.click();
      await settle();
    };
    const write = async (id: string, value: string) => {
      const field = [...findElements(doc.body, 'input'), ...findElements(doc.body, 'textarea')].find(
        (el) => el.getAttribute('id') === id,
      )!;
      field.value = value;
      field.dispatchEvent('input');
      await settle();
    };
    const submit = async () => {
      findElements(main(), 'form')[0]!.dispatchEvent('submit');
      await settle();
    };
    await settle();
    return { app, settle, text, title, has, press, write, submit };
  }

  const rows = () =>
    findElements(findElements(doc.body, 'main')[0]!, 'strong').map((el) => el.textContent);

  it('sin los métodos de buzones no aparece nada nuevo', async () => {
    const { backend } = makeBackend(true);
    const ui = await open(backend);
    expect(ui.has(/Avisos/)).toBe(false);
    await ui.press('Recetas');
    expect(ui.has('Solo mías')).toBe(false);
    await ui.press('Ajustes');
    expect(ui.text()).not.toMatch(/buz[oó]n/i);
    ui.app.openInvite('https://cocinametu.es/b/a#b');
    await ui.settle();
    expect(ui.title()).toBe('Ajustes');
  });

  it('la lista dice quién puso cada receta y en qué buzón, y se filtra junto con la búsqueda', async () => {
    const { backend } = makeBackend();
    const ui = await open(backend);
    await ui.press('Recetas');
    expect(ui.text()).toContain('50 minutos · La puso Rosa');
    expect(ui.text()).toContain('50 minutos · La pusiste tú');

    await ui.press('Solo mías');
    expect(rows()).toEqual(['Lentejas', 'Arroz al horno']);
    await ui.press('Familia García');
    expect(rows()).toEqual(['Croquetas', 'Arroz al horno']);
    expect(ui.text()).toContain('2 recetas en «Familia García»');

    const search = findElements(doc.body, 'input').find((el) => el.getAttribute('type') === 'search')!;
    search.value = 'croq';
    search.dispatchEvent('input');
    await ui.settle();
    expect(rows()).toEqual(['Croquetas']);
    await ui.press('Amigos del pueblo');
    expect(rows()).toEqual([]);
    await ui.press('Ver todas');
    expect(rows()).toHaveLength(4);
  });

  it('sin buzones activos no hay filtros', async () => {
    const { data, backend } = makeBackend();
    data.spaces = [space('fam', 'Familia García', { status: 'waiting' })];
    const ui = await open(backend);
    await ui.press('Recetas');
    expect(ui.has('Todas')).toBe(false);
  });

  it('una receta de otra persona no se corrige ni se borra, y se puede guardar una copia', async () => {
    const { backend } = makeBackend();
    const ui = await open(backend);
    await ui.press('Recetas');
    await ui.press(/^Croquetas/);
    expect(ui.text()).toContain('La puso Rosa en Familia García.');
    for (const label of ['Corregir', 'Borrar', 'Poner foto', 'Quitar del buzón']) {
      expect(ui.has(label)).toBe(false);
    }
    await ui.press('Guardar en mis recetas');
    expect(backend.saveSpaceRecipeCopy).toHaveBeenCalledWith('croquetas');
    expect(ui.has('Corregir')).toBe(true);
  });

  it('con permiso, quitar una receta ajena pregunta antes y vuelve a la lista', async () => {
    const { data, backend } = makeBackend();
    data.recipes = [card('croquetas', 'Croquetas', [mark('fam', 'Rosa', false, true)], true)];
    backend.retireRecipeFromSpace.mockImplementation(async () => {
      data.recipes = [];
    });
    const ui = await open(backend);
    await ui.press('Recetas');
    await ui.press(/^Croquetas/);
    await ui.press('Quitar del buzón');
    expect(backend.retireRecipeFromSpace).not.toHaveBeenCalled();
    await ui.press('Sí, quitarla');
    expect(backend.retireRecipeFromSpace).toHaveBeenCalledWith('croquetas', 'fam');
    expect(ui.title()).toBe('Tus recetas');
  });

  it('poner en un buzón pregunta en cuál solo si hay más de uno', async () => {
    const { data, backend } = makeBackend();
    const ui = await open(backend);
    await ui.press('Recetas');
    await ui.press(/^Lentejas/);
    await ui.press('Poner en un buzón');
    expect(ui.title()).toBe('¿En qué buzón la pones?');
    await ui.press(/Amigos del pueblo Ponerla aquí/);
    expect(backend.putRecipeInSpace).toHaveBeenCalledWith('lentejas', 'ami');
    expect(ui.title()).toBe('Lentejas');

    data.spaces = [data.spaces[0]!];
    await ui.press('Volver');
    await ui.press(/^Lentejas/);
    await ui.press('Poner en un buzón');
    expect(backend.putRecipeInSpace).toHaveBeenLastCalledWith('lentejas', 'fam');
  });

  it('borrar una receta mía que está en buzones pregunta si se quita también de ellos', async () => {
    for (const also of [true, false]) {
      const { backend } = makeBackend();
      const ui = await open(backend);
      await ui.press('Recetas');
      await ui.press(/^Arroz/);
      await ui.press('Borrar');
      expect(backend.deleteRecipe).not.toHaveBeenCalled();
      await ui.press(also ? 'Borrarla y quitarla de los buzones' : 'Borrarla y dejarla en los buzones');
      expect(backend.retireRecipeFromSpace.mock.calls).toEqual(
        also
          ? [
              ['arroz', 'fam'],
              ['arroz', 'ami'],
            ]
          : [],
      );
      expect(backend.deleteRecipe).toHaveBeenCalledWith('arroz');
      expect(ui.title()).toBe('Tus recetas');
      close?.();
      close = null;
      doc = installMockDom();
    }
  });

  it('una receta mía que dejé solo en el buzón se puede quitar sin decir que la conservo', async () => {
    const { data, backend } = makeBackend();
    data.recipes = [card('arroz', 'Arroz al horno', [mark('fam', 'Victor', true)], true)];
    const ui = await open(backend);
    await ui.press('Recetas');
    await ui.press(/^Arroz/);
    expect(ui.text()).toContain('La pusiste tú en Familia García.');
    expect(ui.text()).not.toContain('Si la corrige');
    expect(ui.has('Corregir')).toBe(false);
    await ui.press('Quitar del buzón');
    expect(doc.body.textContent).not.toContain('Tú la sigues teniendo');
  });

  it('crear un buzón pide los dos nombres y abre el buzón', async () => {
    const { backend } = makeBackend();
    const ui = await open(backend);
    await ui.press('Ajustes');
    await ui.press(/^Buzones/);
    await ui.press('Crear un buzón');
    await ui.submit();
    expect(ui.text()).toContain('Escribe un nombre para el buzón.');
    expect(backend.createSpace).not.toHaveBeenCalled();
    await ui.write('space-name', ' Primos ');
    await ui.submit();
    // El nombre propio se propone con el último usado.
    expect(backend.createSpace).toHaveBeenCalledWith('Primos', 'Victor');
    expect(ui.title()).toBe('Primos');
    expect(ui.has('Invitar a alguien')).toBe(true);
  });

  it('una invitación abierta desde fuera pide el nombre y queda esperando', async () => {
    const { backend } = makeBackend();
    const ui = await open(backend);
    ui.app.openInvite('Entra: https://cocinametu.es/b/a#b');
    await ui.settle();
    expect(ui.title()).toBe('¿Quieres entrar en el buzón Vecinos?');
    expect(ui.text()).toContain('Te invita Rosa.');
    await ui.write('join-name', 'Vic');
    await ui.submit();
    expect(backend.requestJoinSpace).toHaveBeenCalledWith('Entra: https://cocinametu.es/b/a#b', 'Vic');
    expect(ui.title()).toBe('Esperando a que te acepten');
    // «Atrás» no vuelve al formulario.
    await ui.press('Volver');
    expect(ui.title()).toMatch(/cocinamos/);
  });

  it('una invitación espera a que se abra la aplicación y a que se acabe el formulario', async () => {
    const { backend } = makeBackend();
    // La pantalla de cierre pide identificarse nada más salir.
    let recognised = (): void => {};
    const unlock = vi.fn(() => new Promise<void>((done) => (recognised = done)));
    backend.setup.mockResolvedValue({ done: true, lock: true, locked: true, way: null });
    const ui = await open({ ...backend, unlock });
    ui.app.openInvite('enlace');
    await ui.settle();
    expect(backend.previewSpaceInvite).not.toHaveBeenCalled();
    expect(backend.syncSpaces).not.toHaveBeenCalled();
    recognised();
    await ui.settle();
    expect(backend.previewSpaceInvite).toHaveBeenCalledTimes(1);
    expect(backend.syncSpaces).toHaveBeenCalled();

    await ui.press('Ahora no');
    await ui.press('Escribirla');
    ui.app.openInvite('otro');
    await ui.settle();
    expect(backend.previewSpaceInvite).toHaveBeenCalledTimes(1);
    await ui.press(/^Volver/);
    expect(backend.previewSpaceInvite).toHaveBeenCalledTimes(2);
  });

  it('una persona encargada acepta o no acepta desde Avisos', async () => {
    const { data, backend } = makeBackend();
    data.spaces = [space('fam', 'Familia García', { requests: [{ member_id: 'rosa', name: 'Rosa' }] })];
    data.notices = [
      notice('1', 'join_request', { member_id: 'rosa' }),
      notice('2', 'new_recipes', { person: 'Lola', recipe_id: 'croquetas' }),
    ];
    const ui = await open(backend);
    await ui.press('Avisos 2 sin ver');
    expect(ui.text()).toContain('Rosa quiere entrar en Familia García');
    expect(ui.text()).toContain('Lola ha puesto 1 receta en Familia García.');
    expect(backend.markNoticesSeen).toHaveBeenCalledTimes(1);
    expect(ui.text()).toContain('Nuevo');

    await ui.press('No aceptar a Rosa en Familia García');
    expect(backend.rejectFromSpace).not.toHaveBeenCalled();
    await ui.press('Volver');
    await ui.press(/Avisos/);
    await ui.press('Aceptar a Rosa en Familia García');
    expect(backend.admitToSpace).toHaveBeenCalledWith('fam', 'rosa');
    expect(ui.text()).not.toContain('quiere entrar');

    await ui.press(/^.*Lola ha puesto/);
    expect(ui.title()).toBe('Croquetas');
  });

  it('sin avisos lo dice', async () => {
    const { backend } = makeBackend();
    const ui = await open(backend);
    await ui.press('Avisos');
    expect(ui.text()).toContain('No hay avisos.');
    expect(backend.markNoticesSeen).not.toHaveBeenCalled();
  });

  it('la última persona encargada tiene que nombrar a otra antes de salir', async () => {
    const { data, backend } = makeBackend();
    const ui = await open(backend);
    await ui.press('Ajustes');
    await ui.press(/^Buzones/);
    await ui.press(/Familia García/);
    await ui.press('Salir del buzón');
    await ui.press('Elegir a una persona');
    expect(ui.title()).toBe('Personas de Familia García');
    expect(backend.leaveSpace).not.toHaveBeenCalled();

    data.spaces = [space('fam', 'Familia García', { last_admin: false })];
    await ui.press('Volver');
    await ui.press('Salir del buzón');
    await ui.press('Sí, salir');
    expect(backend.leaveSpace).toHaveBeenCalledWith('fam');
    expect(ui.title()).toBe('Has salido de este buzón');
  });

  it('sin permisos del backend no salen invitar, cambiar el nombre ni cerrar', async () => {
    const { data, backend } = makeBackend();
    data.spaces = [space('fam', 'Familia García', { admin: false, can_close: false, last_admin: false })];
    const ui = await open(backend);
    await ui.press('Ajustes');
    await ui.press(/^Buzones/);
    await ui.press(/Familia García/);
    for (const label of ['Invitar a alguien', 'Cambiar el nombre', 'Cerrar el buzón para todos']) {
      expect(ui.has(label)).toBe(false);
    }
  });

  it('sin internet solo lo dice la pantalla de buzones, y un fallo se explica', async () => {
    const { backend } = makeBackend();
    backend.syncSpaces.mockResolvedValue({ offline: true });
    backend.createSpace.mockRejectedValue({ kind: 'space', detail: { message: 'No hay internet.' } });
    const ui = await open(backend);
    expect(doc.body.textContent).not.toMatch(/internet\b(?!<)/);
    await ui.press('Ajustes');
    await ui.press(/^Buzones/);
    expect(ui.text()).toContain('Ahora no hay internet.');
    await ui.press('Crear un buzón');
    await ui.write('space-name', 'Primos');
    await ui.submit();
    expect(doc.body.textContent).toContain('No hay internet.');
    expect(ui.title()).toBe('Crear un buzón');
  });

  it('no cambia la receta mientras se cocina aunque la quiten del buzón', async () => {
    const { data, backend } = makeBackend();
    const ui = await open({ ...backend, setCookingWakeLock: vi.fn(async () => false) });
    await ui.press('Recetas');
    await ui.press(/^Croquetas/);
    await ui.press('Empezar a cocinar');
    data.recipes = data.recipes.filter((item) => item.doc.id !== 'croquetas');
    const before = backend.syncSpaces.mock.calls.length;
    doc.dispatchEvent('visibilitychange');
    await ui.settle();
    expect(backend.syncSpaces.mock.calls.length).toBe(before + 1);
    expect(doc.body.textContent).toContain('Croquetas');
    expect(doc.body.textContent).not.toContain('Esta receta ya no está');
  });
});

describe('createSpaceSync', () => {
  it('no monta dos peticiones y repite una sola vez tras un cambio', async () => {
    const release: Array<() => void> = [];
    const sync = vi.fn(
      () => new Promise<{ offline: boolean }>((done) => release.push(() => done({ offline: false }))),
    );
    const done = vi.fn(async () => {});
    const request = createSpaceSync(sync, done);
    const flush = () => new Promise((next) => setTimeout(next, 0));

    request();
    request();
    request(true);
    request(true);
    expect(sync).toHaveBeenCalledTimes(1);
    release[0]!();
    await flush();
    expect(sync).toHaveBeenCalledTimes(2);
    release[1]!();
    await flush();
    expect(sync).toHaveBeenCalledTimes(2);
    expect(done).toHaveBeenCalledTimes(2);
    request();
    expect(sync).toHaveBeenCalledTimes(3);
  });

  it('un fallo no impide la siguiente', async () => {
    const sync = vi.fn().mockRejectedValueOnce(new Error('x')).mockResolvedValue({ offline: true });
    const done = vi.fn().mockRejectedValueOnce(new Error('y')).mockResolvedValue(undefined);
    const request = createSpaceSync(sync, done);
    request();
    await new Promise((next) => setTimeout(next, 0));
    request();
    await new Promise((next) => setTimeout(next, 0));
    expect(done.mock.calls).toEqual([['failed'], ['offline']]);
  });
});

describe('Frases de los buzones', () => {
  it('nombra a las personas', () => {
    expect(whoPutIt([])).toBe('');
    expect(whoPutIt([mark('fam', 'Rosa', false), mark('ami', 'Paco', false)])).toBe(
      'La pusieron Rosa y Paco',
    );
    const people = ['Ana', 'Lola', 'Eva', 'Paco', 'Inés'].map((name) => member(name, name));
    expect(peopleNames([member('a', 'Ana'), member('yo', 'Victor', { me: true })])).toBe('Tú y Ana');
    expect(peopleNames(people)).toBe('Ana, Lola, Eva y 2 más');
  });

  it('dice qué ha pasado y qué día', () => {
    expect(noticeText(notice('1', 'new_recipes', { count: 3 }))).toBe(
      'Rosa ha puesto 3 recetas en Familia García.',
    );
    const now = new Date(2027, 0, 5, 9);
    const at = (day: number, hour: number) => new Date(2027, 0, day, hour).getTime() / 1000;
    expect(noticeDay(at(5, 1), now)).toBe('Hoy');
    expect(noticeDay(at(4, 23), now)).toBe('Ayer');
    expect(noticeDay(at(2, 10), now)).toBe('2 de enero');
  });
});
