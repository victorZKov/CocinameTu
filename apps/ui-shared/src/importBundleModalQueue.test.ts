import { compile } from 'svelte/compiler';
import { createServer, type Plugin } from 'vite';
import { afterAll, describe, expect, it, vi } from 'vitest';

// No hay un DOM en las dependencias: se usa una imitación mínima, como en
// `phoneCodeDialogSession.test.ts`.
interface MockAttrMap {
  [key: string]: string;
}

class MockNode {
  childNodes: MockNode[] = [];
  parentNode: MockNode | null = null;
  nodeType = 1;
  nodeName = '';

  appendChild<T extends MockNode>(node: T): T {
    return this.insertBefore(node, null);
  }

  // Como en el navegador: un fragmento entrega sus hijos y un nodo solo tiene un padre.
  insertBefore<T extends MockNode>(node: T, ref: MockNode | null): T {
    if ((node as MockNode).nodeName === 'FRAGMENT') {
      for (const child of [...node.childNodes]) this.insertBefore(child, ref);
      return node;
    }
    node.parentNode?.removeChild(node);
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
    }
    if (deep) {
      for (const ch of this.childNodes) {
        copy.appendChild(ch.cloneNode(true));
      }
    }
    return copy;
  }

  set textContent(value: string) {
    for (const child of [...this.childNodes]) this.removeChild(child);
    if (value) this.appendChild(new MockText(value));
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

  addEventListener(): void {}
  removeEventListener(): void {}

  // Los piden los eventos de los formularios de la ventana.
  getRootNode(): MockNode {
    return this.parentNode?.getRootNode() ?? this;
  }
}

class MockText extends MockNode {
  override nodeType = 3;
  override nodeName = '#text';
  nodeValue: string;
  data: string;

  constructor(data: string) {
    super();
    this.nodeValue = data;
    this.data = data;
  }

  override cloneNode(): MockText {
    return new MockText(this.data);
  }
}

class MockComment extends MockNode {
  override nodeType = 8;
  override nodeName = '#comment';
  data: string;
  nodeValue: string;

  constructor(data: string) {
    super();
    this.data = data;
    this.nodeValue = data;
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
  // Svelte marca con `<!>` los huecos de sus plantillas.
  const tokenRe = /<!(?:--([\s\S]*?)--)?>|<(\/?)([a-zA-Z0-9-]+)([^>]*)>|([^<]+)/g;
  let match: RegExpExecArray | null;
  while ((match = tokenRe.exec(html)) !== null) {
    const parent = stack[stack.length - 1]!;
    if (match[1] !== undefined || match[0] === '<!>') {
      parent.appendChild(new MockComment(match[1] ?? ''));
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
  override nodeName: string;
  attributes: MockAttrMap = {};
  open = false;

  constructor(tagName: string) {
    super();
    this.tagName = tagName.toUpperCase();
    this.nodeName = this.tagName;
  }

  setAttribute(key: string, value: string): void {
    this.attributes[key] = String(value);
  }

  getAttribute(key: string): string | null {
    return this.attributes[key] ?? null;
  }

  focus(): void {}

  showModal(): void {
    this.open = true;
  }

  close(): void {
    this.open = false;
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

function textOf(node: MockNode): string {
  if (node instanceof MockText) return node.nodeValue;
  return node.childNodes.map(textOf).join('');
}

function pick(root: MockNode, tag: string): MockElement {
  const found = findElements(root, tag)[0];
  if (!found) throw new Error(`no hay <${tag}>`);
  return found;
}

function preview(token: string, title: string) {
  return {
    import_token: token,
    bundle_title: null,
    shared_by: null,
    recipes: [
      {
        index: 0,
        conflict: { kind: 'new' },
        card: {
          cover_data_url: 'data:image/webp;base64,AA==',
          total_minutes: 10,
          doc: { title, servings_base: 2, category: 'main' },
        },
      },
    ],
  };
}

const globalNames = ['Node', 'Element', 'Text', 'Comment', 'document', 'window', 'customElements'] as const;
const originalGlobals = globalNames.map((name) => [name, (globalThis as Record<string, unknown>)[name]]);

function installDomShim(): void {
  const g = globalThis as Record<string, unknown>;
  g.Node = MockNode;
  g.Element = MockElement;
  g.Text = MockText;
  g.Comment = MockComment;
  g.document = {
    createElement: (tag: string) => (tag === 'template' ? new MockTemplate() : new MockElement(tag)),
    createElementNS: (_ns: string, tag: string) => new MockElement(tag),
    createTextNode: (text: string) => new MockText(text),
    createComment: (text: string) => new MockComment(text),
    createDocumentFragment: () => new MockElement('fragment'),
    importNode: (node: MockNode, deep: boolean) => node.cloneNode(deep),
    addEventListener() {},
    removeEventListener() {},
  };
  g.window = globalThis;
  g.customElements = { get: () => undefined };
}

describe('UI-47: cola de avisos en la ventana de recibir recetas', () => {
  afterAll(() => {
    const g = globalThis as Record<string, unknown>;
    for (const [name, value] of originalGlobals) {
      if (value === undefined) delete g[name as string];
      else g[name as string] = value;
    }
  });

  it('enseña el segundo aviso y vuelve a abrirse si el primero se cerró con Escape', async () => {
    installDomShim();
    const fsSpec = 'node:fs';
    const fs = (await import(/* @vite-ignore */ fsSpec)) as {
      readFileSync: (path: string, enc: 'utf8') => string;
    };
    const modalPath = new URL('./components/ImportBundleModal.svelte', import.meta.url).pathname;
    const wrapperId = '\0virtual:import-queue-wrapper.svelte';
    const wrapperSource = `<script lang="ts">
  import Modal from ${JSON.stringify(modalPath)};
  let { backend, first } = $props();
  let current = $state.raw(first);
  export function show(next) { current = next; }
</script>
<Modal {backend} open={current !== null} initialPreview={current} onClose={() => {}} onImported={() => {}} />`;
    const toJs = (source: string, filename: string): string =>
      compile(source, { filename, generate: 'client', dev: false }).js.code;
    const plugin: Plugin = {
      name: 'svelte-client-harness',
      enforce: 'pre',
      resolveId: (id) => (id === 'virtual:import-queue-wrapper.svelte' ? wrapperId : null),
      load(id) {
        if (id === wrapperId) return toJs(wrapperSource, 'Wrapper.svelte');
        if (id.endsWith('.svelte')) return toJs(fs.readFileSync(id, 'utf8'), id);
        return null;
      },
    };
    const server = await createServer({
      configFile: false,
      plugins: [plugin],
      server: { middlewareMode: true },
      appType: 'custom',
      optimizeDeps: { noDiscovery: true },
      ssr: { noExternal: ['svelte'], resolve: { conditions: ['browser'] } },
      logLevel: 'silent',
    });
    try {
      const svelte = (await server.ssrLoadModule('svelte')) as {
        mount: (component: unknown, options: Record<string, unknown>) => { show: (next: unknown) => void };
        unmount: (instance: unknown) => void;
        flushSync: () => void;
      };
      const wrapper = (await server.ssrLoadModule('virtual:import-queue-wrapper.svelte')) as {
        default: unknown;
      };
      const target = new MockElement('div');
      const backend = { analyzeNutrition: vi.fn(async () => ({ kcal: 100 })) };
      const instance = svelte.mount(wrapper.default, {
        target,
        props: { backend, first: preview('t1', 'Croquetas') },
      });
      svelte.flushSync();
      const dialog = pick(target, 'dialog');
      expect(dialog.open).toBe(true);
      expect(textOf(dialog)).toContain('Croquetas');

      // Terminar o cancelar el primero: la ventana sigue abierta y cambia de aviso.
      instance.show(preview('t2', 'Flan'));
      svelte.flushSync();
      expect(textOf(dialog)).toContain('Flan');
      expect(textOf(dialog)).not.toContain('Croquetas');

      // Escape o pulsar fuera: el navegador cierra el `<dialog>` antes de que cambie la cola.
      dialog.close();
      instance.show(preview('t3', 'Arroz'));
      svelte.flushSync();
      expect(dialog.open).toBe(true);
      expect(textOf(dialog)).toContain('Arroz');

      svelte.unmount(instance);
    } finally {
      await server.close();
    }
  });
});
