import { compile } from 'svelte/compiler';
import { createServer, type Plugin } from 'vite';
import { afterAll, afterEach, describe, expect, it, vi } from 'vitest';
import type { CocinaFileExport, RecetarioBackend, RecipeCardItem, SetupState } from './types.js';

type EventListenerFn = (event: unknown) => void;

class MockNode {
  childNodes: MockNode[] = [];
  parentNode: MockNode | null = null;
  nodeType = 1;
  private listeners = new Map<string, Set<EventListenerFn>>();

  appendChild<T extends MockNode>(node: T): T {
    node.parentNode = this;
    this.childNodes.push(node);
    return node;
  }

  insertBefore<T extends MockNode>(node: T, ref: MockNode | null): T {
    node.parentNode = this;
    const idx = ref ? this.childNodes.indexOf(ref) : -1;
    if (idx >= 0) this.childNodes.splice(idx, 0, node);
    else this.childNodes.push(node);
    return node;
  }

  removeChild<T extends MockNode>(node: T): T {
    const idx = this.childNodes.indexOf(node);
    if (idx >= 0) this.childNodes.splice(idx, 1);
    node.parentNode = null;
    return node;
  }

  remove(): void {
    this.parentNode?.removeChild(this);
  }

  before(...nodes: MockNode[]): void {
    for (const node of nodes) {
      this.parentNode?.insertBefore(node, this);
    }
  }

  after(...nodes: MockNode[]): void {
    const next = this.nextSibling;
    for (const node of nodes) {
      this.parentNode?.insertBefore(node, next);
    }
  }

  cloneNode(deep = false): MockNode {
    const copy = new MockElement((this as unknown as { tagName?: string }).tagName ?? 'div');
    if (this instanceof MockElement) {
      copy.attributes = { ...this.attributes };
      copy.value = this.value;
    }
    if (deep) {
      for (const ch of this.childNodes) {
        copy.appendChild(ch.cloneNode(true));
      }
    }
    return copy;
  }

  get firstChild(): MockNode | null {
    return this.childNodes[0] ?? null;
  }

  get lastChild(): MockNode | null {
    return this.childNodes[this.childNodes.length - 1] ?? null;
  }

  get nextSibling(): MockNode | null {
    if (!this.parentNode) return null;
    const idx = this.parentNode.childNodes.indexOf(this);
    return this.parentNode.childNodes[idx + 1] ?? null;
  }

  get previousSibling(): MockNode | null {
    if (!this.parentNode) return null;
    const idx = this.parentNode.childNodes.indexOf(this);
    return this.parentNode.childNodes[idx - 1] ?? null;
  }

  get isConnected(): boolean {
    return true;
  }

  getRootNode(): MockNode {
    let cur: MockNode = this;
    while (cur.parentNode) {
      cur = cur.parentNode;
    }
    return cur;
  }

  addEventListener(type: string, listener: EventListenerFn): void {
    let set = this.listeners.get(type);
    if (!set) {
      set = new Set();
      this.listeners.set(type, set);
    }
    set.add(listener);
  }

  removeEventListener(type: string, listener: EventListenerFn): void {
    this.listeners.get(type)?.delete(listener);
  }

  dispatchEvent(eventOrType: string | { type: string }): void {
    const type = typeof eventOrType === 'string' ? eventOrType : eventOrType.type;
    const path: MockNode[] = [];
    let cur: MockNode | null = this;
    while (cur) {
      path.push(cur);
      cur = cur.parentNode;
    }
    const docNode = (globalThis as Record<string, unknown>).document as MockNode | undefined;
    if (docNode && !path.includes(docNode)) {
      path.push(docNode);
    }
    let stopped = false;
    const evt: {
      type: string;
      target: MockNode;
      currentTarget: MockNode;
      bubbles: boolean;
      composedPath: () => MockNode[];
      stopPropagation: () => void;
      preventDefault: () => void;
    } = {
      type,
      target: this,
      currentTarget: this,
      bubbles: true,
      composedPath: () => path,
      stopPropagation: () => {
        stopped = true;
      },
      preventDefault: () => {},
    };
    for (const currentTarget of path) {
      if (stopped) break;
      evt.currentTarget = currentTarget;
      for (const fn of [...(currentTarget.listeners.get(type) ?? [])]) {
        fn.call(currentTarget, evt);
      }
    }
  }
}

class MockText extends MockNode {
  override nodeType = 3;
  nodeName = '#text';
  data: string;

  constructor(data: string) {
    super();
    this.data = data;
  }

  get nodeValue(): string {
    return this.data;
  }

  set nodeValue(val: string) {
    this.data = String(val);
  }

  override cloneNode(): MockText {
    return new MockText(this.data);
  }
}

class MockComment extends MockNode {
  override nodeType = 8;
  nodeName = '#comment';
  data: string;

  constructor(data: string) {
    super();
    this.data = data;
  }

  get nodeValue(): string {
    return this.data;
  }

  override cloneNode(): MockComment {
    return new MockComment(this.data);
  }
}

const VOID_TAGS = new Set([
  'area',
  'base',
  'br',
  'col',
  'embed',
  'hr',
  'img',
  'input',
  'link',
  'meta',
  'param',
  'source',
  'track',
  'wbr',
]);

function parseHtmlFragment(html: string): MockElement {
  const root = new MockElement('fragment');
  const stack: MockElement[] = [root];
  const tokenRe = /<!--([\s\S]*?)-->|<(\/?)([a-zA-Z0-9-]+)([^>]*)>|([^<]+)/g;
  let match: RegExpExecArray | null;
  while ((match = tokenRe.exec(html)) !== null) {
    const parent = stack[stack.length - 1]!;
    if (match[1] !== undefined) {
      parent.appendChild(new MockComment(match[1]));
    } else if (match[3]) {
      const closing = match[2] === '/';
      const tag = match[3].toLowerCase();
      if (closing) {
        if (stack.length > 1) stack.pop();
      } else {
        const el = new MockElement(tag);
        const attrRe = /([a-zA-Z0-9_:-]+)(?:="([^"]*)"|='([^']*)')?/g;
        let am: RegExpExecArray | null;
        while ((am = attrRe.exec(match[4] ?? '')) !== null) {
          el.setAttribute(am[1]!, am[2] ?? am[3] ?? '');
        }
        parent.appendChild(el);
        if (!VOID_TAGS.has(tag) && !(match[4] ?? '').trim().endsWith('/')) {
          stack.push(el);
        }
      }
    } else if (match[5]) {
      parent.appendChild(new MockText(match[5]));
    }
  }
  return root;
}

class MockElement extends MockNode {
  tagName: string;
  nodeName: string;
  attributes: Record<string, string> = {};
  value = '';
  defaultValue = '';
  disabled = false;
  href = '';
  download = '';
  dataset: Record<string, string> = {};
  selectionStart: number | null = null;
  selectionEnd: number | null = null;

  constructor(tagName: string) {
    super();
    this.tagName = tagName.toUpperCase();
    this.nodeName = this.tagName;
  }

  get type(): string {
    return this.attributes.type ?? '';
  }

  set type(v: string) {
    this.attributes.type = v;
  }

  setAttribute(key: string, value: string): void {
    this.attributes[key] = String(value);
    if (key === 'disabled') this.disabled = value !== 'false';
  }

  removeAttribute(key: string): void {
    delete this.attributes[key];
    if (key === 'disabled') this.disabled = false;
  }

  getAttribute(key: string): string | null {
    return this.attributes[key] ?? null;
  }

  get textContent(): string {
    return this.childNodes
      .map((ch) => {
        if (ch instanceof MockText) return ch.data;
        if (ch instanceof MockElement) return ch.textContent;
        return '';
      })
      .join('');
  }

  open = false;

  showModal(): void {
    this.open = true;
  }

  close(): void {
    this.open = false;
  }

  focus(): void {}

  click(): void {
    if (!this.disabled) {
      this.dispatchEvent('click');
    }
  }

  set innerHTML(html: string) {
    this.childNodes = [];
    const frag = parseHtmlFragment(html);
    for (const ch of [...frag.childNodes]) {
      this.appendChild(ch);
    }
  }
}

class MockTemplate extends MockElement {
  content: MockElement;

  constructor() {
    super('template');
    this.content = new MockElement('fragment');
  }

  override set innerHTML(html: string) {
    this.content.innerHTML = html;
  }
}

class MockDocument extends MockNode {
  documentElement = new MockElement('html');
  body = new MockElement('body');

  createElement(tag: string): MockElement {
    return tag === 'template' ? new MockTemplate() : new MockElement(tag);
  }

  createElementNS(_ns: string, tag: string): MockElement {
    return new MockElement(tag);
  }

  createTextNode(text: string): MockText {
    return new MockText(text);
  }

  createComment(text: string): MockComment {
    return new MockComment(text);
  }

  importNode(node: MockNode, deep: boolean): MockNode {
    return node.cloneNode(deep);
  }
}

function findElements(root: MockNode, tagName: string): MockElement[] {
  const results: MockElement[] = [];
  const target = tagName.toUpperCase();
  const visit = (node: MockNode): void => {
    if (node instanceof MockElement && node.tagName === target) {
      results.push(node);
    }
    for (const ch of node.childNodes) {
      visit(ch);
    }
  };
  visit(root);
  return results;
}

async function flushMicrotasks(): Promise<void> {
  for (let i = 0; i < 8; i += 1) {
    await Promise.resolve();
  }
}

const originalGlobals = {
  Node: (globalThis as Record<string, unknown>).Node,
  Element: (globalThis as Record<string, unknown>).Element,
  HTMLElement: (globalThis as Record<string, unknown>).HTMLElement,
  Text: (globalThis as Record<string, unknown>).Text,
  Comment: (globalThis as Record<string, unknown>).Comment,
  document: (globalThis as Record<string, unknown>).document,
  window: (globalThis as Record<string, unknown>).window,
  localStorage: (globalThis as Record<string, unknown>).localStorage,
  customElements: (globalThis as Record<string, unknown>).customElements,
};

function installDomShim(): void {
  const g = globalThis as Record<string, unknown>;
  const doc = new MockDocument();
  const mem = new Map<string, string>();
  g.Node = MockNode;
  g.Element = MockElement;
  g.HTMLElement = MockElement;
  g.Text = MockText;
  g.Comment = MockComment;
  g.document = doc;
  g.window = globalThis;
  g.customElements = { get: () => undefined };
  g.localStorage = {
    getItem: (k: string) => mem.get(k) ?? null,
    setItem: (k: string, v: string) => {
      mem.set(k, v);
    },
    removeItem: (k: string) => {
      mem.delete(k);
    },
  };
}

function restoreDomShim(): void {
  const g = globalThis as Record<string, unknown>;
  for (const [key, value] of Object.entries(originalGlobals)) {
    if (value === undefined) delete g[key];
    else g[key] = value;
  }
}

function sampleRecipe(id: string, title: string): RecipeCardItem {
  return {
    doc: {
      schema_version: 1,
      id,
      title,
      author_note: null,
      servings_base: 4,
      prep_minutes: 10,
      cook_minutes: 15,
      difficulty: 'easy',
      category: 'main',
      flavors: { sweet: 1, salty: 2, sour: 0, bitter: 0, umami: 2, spicy: 0 },
      ingredients: [],
      steps: [],
    },
    slug: 'tortilla-de-patata',
    total_minutes: 25,
    dietary_flags: [],
    times_cooked: 0,
    family_rating: null,
    cover_data_url: null,
    variant_of_recipe_id: null,
  };
}

function makeCocinaExport(passwordProtected = false): CocinaFileExport {
  return {
    filename: 'copia-de-mis-recetas.cocina',
    bytes_b64: 'AQID',
    saved_path: null,
    byte_length: 3,
    recipe_count: 1,
    password_protected: passwordProtected,
  };
}

function makeBackendStub(
  exportCocinaFile = vi.fn(async (): Promise<CocinaFileExport> => makeCocinaExport()),
): RecetarioBackend {
  return {
    runtimeKind: 'wasm-pwa',
    canImportLinks: false,
    canMakeBook: false,
    setup: vi.fn(async (): Promise<SetupState> => ({
      done: true,
      lock: false,
      locked: false,
      way: null,
    })),
    finishSetup: vi.fn(async () => {}),
    writtenFields: vi.fn(),
    saveWrittenRecipe: vi.fn(),
    reviewRecipe: vi.fn(),
    applySuggestions: vi.fn(),
    draftFields: vi.fn(),
    rebuildDraft: vi.fn(),
    updateRecipe: vi.fn(),
    deleteRecipe: vi.fn(),
    setFamilyRating: vi.fn(),
    markCooked: vi.fn(),
    listRecipes: vi.fn(async () => []),
    searchHybrid: vi.fn(),
    parseCapture: vi.fn(),
    parseHtml: vi.fn(),
    saveRecipe: vi.fn(),
    scaleRecipe: vi.fn(),
    analyzeNutrition: vi.fn(),
    suggestVariants: vi.fn(),
    saveVariantAsNewRecipe: vi.fn(),
    attachPhotoDataUrl: vi.fn(),
    setCookingWakeLock: vi.fn(async () => false),
    previewBookStudio: vi.fn(),
    compileBookPdfs: vi.fn(),
    quotePrintOrder: vi.fn(),
    getBackupStatus: vi.fn(),
    createShareLink: vi.fn(),
    listShareLinks: vi.fn(async () => []),
    revokeShareLink: vi.fn(),
    exportCocinaFile,
    saveExportedFile: vi.fn(async () => null),
    encodeOfflineQr: vi.fn(),
    previewImport: vi.fn(),
    applyImport: vi.fn(),
    createCollaborativeMailbox: vi.fn(),
    submitToCollaborativeMailbox: vi.fn(),
  };
}

describe('SettingsView «Guardar una copia» and .cocina/.tar.zst delegation', () => {
  let serverPromise: ReturnType<typeof createServer> | null = null;
  let cacheDir: string | null = null;

  async function getClientHarness() {
    if (!serverPromise) {
      const osSpec = 'node:os';
      const pathSpec = 'node:path';
      const fsSpec = 'node:fs';
      const os = (await import(/* @vite-ignore */ osSpec)) as { tmpdir: () => string };
      const path = (await import(/* @vite-ignore */ pathSpec)) as {
        join: (...parts: string[]) => string;
      };
      const fs = (await import(/* @vite-ignore */ fsSpec)) as {
        readFileSync: (path: string, enc: 'utf8') => string;
      };
      cacheDir = path.join(os.tmpdir(), `cocinametu-vitest-${crypto.randomUUID()}`);

      const plugin: Plugin = {
        name: 'svelte-settings-client-harness',
        enforce: 'pre',
        load(id) {
          if (id.endsWith('.svelte')) {
            const src = fs.readFileSync(id, 'utf8');
            return compile(src, { filename: id, generate: 'client', dev: false }).js.code;
          }
          return null;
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

    const server = await serverPromise;
    const svelteClient = (await server.ssrLoadModule('svelte')) as {
      mount: (
        component: unknown,
        options: { target: unknown; props: Record<string, unknown> },
      ) => unknown;
      unmount: (instance: unknown) => void;
      flushSync: () => void;
    };
    const settingsMod = (await server.ssrLoadModule(
      new URL('./views/SettingsView.svelte', import.meta.url).pathname,
    )) as { default: unknown };

    return { svelteClient, SettingsView: settingsMod.default };
  }

  afterEach(() => {
    restoreDomShim();
    vi.restoreAllMocks();
  });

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

  it('(8) forwards typed passphrase as second argument to backend.exportCocinaFile and sends null when empty or whitespace', async () => {
    installDomShim();
    const { svelteClient, SettingsView } = await getClientHarness();

    const recipes = [sampleRecipe('r-1', 'Tortilla de patata')];

    // Case A: non-empty passphrase entered in #copy-pass
    const exportWithPass = vi.fn(async () => makeCocinaExport(true));
    const targetA = new MockElement('div');
    const instanceA = svelteClient.mount(SettingsView, {
      target: targetA,
      props: {
        backend: makeBackendStub(exportWithPass),
        recipes,
        panel: 'copy',
        setup: { done: true, lock: false, locked: false, way: null },
        onLockChanged: () => {},
        onGo: () => {},
        onBack: () => {},
        onNotify: () => {},
      },
    });
    svelteClient.flushSync();

    const passInputA = findElements(targetA, 'input').find(
      (el) => el.getAttribute('id') === 'copy-pass',
    );
    expect(passInputA).toBeDefined();
    passInputA!.value = 'clave-secreta-abuela';
    passInputA!.dispatchEvent('input');
    await flushMicrotasks();
    svelteClient.flushSync();

    const exportBtnA = findElements(targetA, 'button').find((btn) =>
      btn.textContent.includes('Guardar la copia'),
    );
    expect(exportBtnA).toBeDefined();
    exportBtnA!.click();
    await flushMicrotasks();

    expect(exportWithPass).toHaveBeenCalledTimes(1);
    expect(exportWithPass).toHaveBeenCalledWith(
      {
        recipe_ids: ['r-1'],
        bundle_title: 'Copia de mis recetas',
        shared_by: null,
        covers: {},
      },
      'clave-secreta-abuela',
    );
    svelteClient.unmount(instanceA);

    // Case B: empty password field sends null
    const exportEmpty = vi.fn(async () => makeCocinaExport(false));
    const targetB = new MockElement('div');
    const instanceB = svelteClient.mount(SettingsView, {
      target: targetB,
      props: {
        backend: makeBackendStub(exportEmpty),
        recipes,
        panel: 'copy',
        setup: { done: true, lock: false, locked: false, way: null },
        onLockChanged: () => {},
        onGo: () => {},
        onBack: () => {},
        onNotify: () => {},
      },
    });
    svelteClient.flushSync();

    const exportBtnB = findElements(targetB, 'button').find((btn) =>
      btn.textContent.includes('Guardar la copia'),
    );
    exportBtnB!.click();
    await flushMicrotasks();

    expect(exportEmpty).toHaveBeenCalledTimes(1);
    expect(exportEmpty).toHaveBeenCalledWith(
      {
        recipe_ids: ['r-1'],
        bundle_title: 'Copia de mis recetas',
        shared_by: null,
        covers: {},
      },
      null,
    );
    svelteClient.unmount(instanceB);

    // Case C: whitespace-only password field also sends null
    const exportSpaces = vi.fn(async () => makeCocinaExport(false));
    const targetC = new MockElement('div');
    const instanceC = svelteClient.mount(SettingsView, {
      target: targetC,
      props: {
        backend: makeBackendStub(exportSpaces),
        recipes,
        panel: 'copy',
        setup: { done: true, lock: false, locked: false, way: null },
        onLockChanged: () => {},
        onGo: () => {},
        onBack: () => {},
        onNotify: () => {},
      },
    });
    svelteClient.flushSync();

    const passInputC = findElements(targetC, 'input').find(
      (el) => el.getAttribute('id') === 'copy-pass',
    );
    passInputC!.value = '   ';
    passInputC!.dispatchEvent('input');
    await flushMicrotasks();
    svelteClient.flushSync();

    const exportBtnC = findElements(targetC, 'button').find((btn) =>
      btn.textContent.includes('Guardar la copia'),
    );
    exportBtnC!.click();
    await flushMicrotasks();

    expect(exportSpaces).toHaveBeenCalledTimes(1);
    expect(exportSpaces).toHaveBeenCalledWith(
      {
        recipe_ids: ['r-1'],
        bundle_title: 'Copia de mis recetas',
        shared_by: null,
        covers: {},
      },
      null,
    );
    svelteClient.unmount(instanceC);
  });

  async function openComputers(overrides: Record<string, unknown>) {
    installDomShim();
    const { svelteClient, SettingsView } = await getClientHarness();
    const target = new MockElement('div');
    const instance = svelteClient.mount(SettingsView, {
      target,
      props: {
        backend: {
          ...makeBackendStub(),
          requestWebPairing: vi.fn(),
          pairWebQrSession: vi.fn(),
          readQrPhoto: vi.fn(),
          ...overrides,
        },
        recipes: [],
        panel: 'computer',
        setup: { done: true, lock: false, locked: false, way: null },
        onLockChanged: () => {},
        onGo: () => {},
        onBack: () => {},
        onNotify: () => {},
      },
    });
    svelteClient.flushSync();
    await flushMicrotasks();
    svelteClient.flushSync();
    return { svelteClient, target, instance };
  }

  const computer = {
    channel_id: 'chan-1',
    device_label: 'Ordenador',
    relay_base_url: 'https://cocinametu.es',
    paired_at_unix: 1,
    last_synced_seq: 0,
    revoked: false,
    revocation_pending: false,
  };

  it('shows a computer as pending when the server could not be told to disconnect it', async () => {
    const listLinkedBrowsers = vi
      .fn()
      .mockResolvedValueOnce([computer])
      .mockResolvedValue([{ ...computer, revocation_pending: true }]);
    const revokeLinkedBrowser = vi.fn().mockRejectedValue(new Error('sin red'));
    const { svelteClient, target, instance } = await openComputers({
      listLinkedBrowsers,
      revokeLinkedBrowser,
    });
    expect(target.textContent).not.toContain('Pendiente de anular');

    findElements(target, 'button')
      .find((btn) => btn.textContent.includes('Desconectar'))!
      .click();
    await flushMicrotasks();
    svelteClient.flushSync();
    expect(revokeLinkedBrowser).not.toHaveBeenCalled();

    findElements(target, 'button')
      .find((btn) => btn.textContent.includes('Sí, desconectar'))!
      .click();
    await flushMicrotasks();
    svelteClient.flushSync();

    expect(revokeLinkedBrowser).toHaveBeenCalledWith('chan-1');
    expect(target.textContent).toContain('Pendiente de anular');
    expect(target.textContent).toContain('Todavía puede ver tus recetas.');
    svelteClient.unmount(instance);
  });

  it('tells how many changes made on the computer are missing', async () => {
    const { svelteClient, target, instance } = await openComputers({
      listLinkedBrowsers: vi.fn().mockResolvedValue([computer]),
      pullLinkedBrowsersSync: vi.fn().mockResolvedValue({
        saved_new: 1,
        already_present: 0,
        deleted: 0,
        conflicts_count: 0,
        import_previews: [],
        revoked_channels: [],
        updated_recipes: [],
        skipped_deltas: 2,
      }),
    });
    await flushMicrotasks();
    svelteClient.flushSync();

    expect(target.textContent).toContain('1 receta nueva recibida. Faltan 2 cambios');
    svelteClient.unmount(instance);
  });

  it('connects a computer with a typed code and keeps the code when it is rejected', async () => {
    const resolvePairingCode = vi
      .fn()
      .mockRejectedValueOnce({
        kind: 'sharing',
        detail: { code: 'pairing_code_mismatch', message: 'El código no coincide.' },
      })
      .mockResolvedValue('typed-code:1');
    const requestWebPairing = vi.fn().mockResolvedValue(null);
    const pairWebQrSession = vi.fn().mockResolvedValue(computer);
    const { svelteClient, target, instance } = await openComputers({
      resolvePairingCode,
      requestWebPairing,
      pairWebQrSession,
    });
    const button = (text: string) =>
      findElements(target, 'button').find((btn) => btn.textContent.includes(text));
    const settle = async () => {
      await flushMicrotasks();
      await flushMicrotasks();
      svelteClient.flushSync();
    };

    button('Escribir el código')!.click();
    await settle();
    expect(target.textContent).not.toContain('Hacer la foto');

    const field = findElements(target, 'input').find(
      (el) => el.getAttribute('id') === 'pairing-code',
    )!;
    field.value = '7k3m-9qwe-rt5a-ypas';
    field.dispatchEvent('input');
    findElements(target, 'form')[0]!.dispatchEvent('submit');
    await settle();
    expect(target.textContent).toContain('El código no coincide.');
    expect(field.value).toBe('7k3m-9qwe-rt5a-ypas');
    expect(pairWebQrSession).not.toHaveBeenCalled();

    findElements(target, 'form')[0]!.dispatchEvent('submit');
    await settle();
    expect(resolvePairingCode).toHaveBeenLastCalledWith(
      'https://cocinametu.es',
      '7k3m-9qwe-rt5a-ypas',
    );
    expect(requestWebPairing).toHaveBeenCalledWith('typed-code:1');
    expect(pairWebQrSession).toHaveBeenCalledWith(
      'https://cocinametu.es',
      'typed-code:1',
      'Ordenador',
      null,
    );
    expect(target.textContent).toContain('Hacer la foto');
    svelteClient.unmount(instance);
  });

  it('(9) no .ts or .svelte file under apps/ (excluding *.test.ts and wasm-pkg/) manually constructs .cocina or .tar.zst binary content or headers', async () => {
    const fsSpec = 'node:fs';
    const pathSpec = 'node:path';
    const fs = (await import(/* @vite-ignore */ fsSpec)) as {
      readdirSync: (
        dir: string,
        opts: { withFileTypes: true },
      ) => Array<{ name: string; isDirectory: () => boolean; isFile: () => boolean }>;
      readFileSync: (filePath: string, enc: 'utf8') => string;
    };
    const path = (await import(/* @vite-ignore */ pathSpec)) as {
      resolve: (...parts: string[]) => string;
      join: (...parts: string[]) => string;
      relative: (from: string, to: string) => string;
    };

    const appsRoot = path.resolve(new URL('../../', import.meta.url).pathname);
    const excludedDirs = new Set(['node_modules', 'dist', 'target', 'gen', 'wasm-pkg']);
    const collectedFiles: string[] = [];

    const walk = (dir: string): void => {
      for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        if (entry.isDirectory()) {
          if (!excludedDirs.has(entry.name)) {
            walk(path.join(dir, entry.name));
          }
          continue;
        }
        if (!entry.isFile()) continue;
        if (entry.name.endsWith('.test.ts')) continue;
        if (entry.name.endsWith('.ts') || entry.name.endsWith('.svelte')) {
          collectedFiles.push(path.join(dir, entry.name));
        }
      }
    };

    walk(appsRoot);
    expect(collectedFiles.length).toBeGreaterThan(20);

    const forbiddenBinaryMagic =
      /COCINA01|COCINAE1|CMTBAK01|CMTSHR01|COCINA1:|0x28\s*,\s*0xb5\s*,\s*0x2f\s*,\s*0xfd|28b52ffd|fd2fb528|['"]ustar['"]/i;

    for (const filePath of collectedFiles) {
      const rel = path.relative(appsRoot, filePath);
      const src = fs.readFileSync(filePath, 'utf8');

      expect(
        src,
        `${rel} must not contain binary magic headers for .cocina or .tar.zst`,
      ).not.toMatch(forbiddenBinaryMagic);

      expect(
        src,
        `${rel} must not compress backup archives in TypeScript via CompressionStream`,
      ).not.toContain('CompressionStream');

      if (/\.cocina\b|application\/vnd\.cocinametu\.bundle|\.tar\.zst/i.test(src)) {
        expect(
          src,
          `${rel} mentions .cocina/.tar.zst and must not serialize backup payloads manually with TextEncoder or JSON-in-Blob`,
        ).not.toMatch(/new\s+TextEncoder\s*\(/);
        expect(
          src,
          `${rel} mentions .cocina/.tar.zst and must not construct a Blob directly from JSON.stringify`,
        ).not.toMatch(/new\s+Blob\s*\(\s*\[\s*JSON\.stringify/);
      }
    }

    // Confirm Rust/Wasm delegation remains intact in both backends and SettingsView.
    const wasmBackendSrc = fs.readFileSync(
      path.join(appsRoot, 'web-pwa/src/wasmBackend.ts'),
      'utf8',
    );
    expect(wasmBackendSrc).toContain('wasm_export_cocina_file');

    const tauriBackendSrc = fs.readFileSync(
      path.join(appsRoot, 'tauri-app/src/tauriBackend.ts'),
      'utf8',
    );
    expect(tauriBackendSrc).toContain('cmd_export_cocina_file');
    expect(tauriBackendSrc).toContain('cmd_export_encrypted_backup');

    const settingsSrc = fs.readFileSync(
      path.join(appsRoot, 'ui-shared/src/views/SettingsView.svelte'),
      'utf8',
    );
    expect(settingsSrc).toContain('backend.exportCocinaFile');
    expect(settingsSrc).toContain('backend.exportEncryptedBackup');
  });
});
