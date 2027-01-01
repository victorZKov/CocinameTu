import { compile } from 'svelte/compiler';
import { createServer, type Plugin } from 'vite';
import { afterAll, afterEach, describe, expect, it, vi } from 'vitest';

interface MockAttrMap {
  [key: string]: string;
}

class MockNode {
  childNodes: MockNode[] = [];
  parentNode: MockNode | null = null;
  nodeType = 1;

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

  addEventListener(): void {}
  removeEventListener(): void {}
}

class MockText extends MockNode {
  override nodeType = 3;
  nodeName = '#text';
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
  nodeName = '#comment';
  data: string;

  constructor(data: string) {
    super();
    this.data = data;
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

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (err: unknown) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (err: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flushMicrotasks(): Promise<void> {
  for (let i = 0; i < 6; i += 1) {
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
};

function installDomShim(): void {
  const g = globalThis as Record<string, unknown>;
  g.Node = MockNode;
  g.Element = MockElement;
  g.HTMLElement = MockElement;
  g.Text = MockText;
  g.Comment = MockComment;
  g.document = {
    createElement(tag: string) {
      return tag === 'template' ? new MockTemplate() : new MockElement(tag);
    },
    createElementNS(_ns: string, tag: string) {
      return new MockElement(tag);
    },
    createTextNode(text: string) {
      return new MockText(text);
    },
    createComment(text: string) {
      return new MockComment(text);
    },
    importNode(node: MockNode, deep: boolean) {
      return node.cloneNode(deep);
    },
    addEventListener() {},
    removeEventListener() {},
  };
  g.window = globalThis;
}

function restoreDomShim(): void {
  const g = globalThis as Record<string, unknown>;
  for (const [key, value] of Object.entries(originalGlobals)) {
    if (value === undefined) delete g[key];
    else g[key] = value;
  }
}

describe('UI-25: PhoneCodeDialog timer cancellation and stale QR session isolation', () => {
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
      const dialogPath = new URL(
        '../../web-pwa/src/components/PhoneCodeDialog.svelte',
        import.meta.url,
      ).pathname;
      const wrapperVirtualId = '\0virtual:phone-code-dialog-wrapper.svelte';
      const wrapperSource = `<script lang="ts">
  import PhoneCodeDialog from ${JSON.stringify(dialogPath)};
  let { backend, open = true, onClose, onConnected } = $props();
  export function setOpen(next: boolean): void {
    open = next;
  }
</script>
<PhoneCodeDialog {backend} {open} {onClose} {onConnected} />`;

      const plugin: Plugin = {
        name: 'svelte-client-harness',
        enforce: 'pre',
        resolveId(id) {
          if (id === 'virtual:phone-code-dialog-wrapper.svelte') return wrapperVirtualId;
          return null;
        },
        load(id) {
          if (id === wrapperVirtualId) {
            return compile(wrapperSource, {
              filename: 'Wrapper.svelte',
              generate: 'client',
              dev: false,
            }).js.code;
          }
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
      ) => { setOpen?: (next: boolean) => void };
      unmount: (instance: unknown) => void;
      flushSync: () => void;
    };
    const wrapperMod = (await server.ssrLoadModule(
      'virtual:phone-code-dialog-wrapper.svelte',
    )) as { default: unknown };

    return { svelteClient, Wrapper: wrapperMod.default };
  }

  afterEach(() => {
    vi.useRealTimers();
    restoreDomShim();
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

  it('cancels renewal timers and closes active stream when dialog unmounts or closes', async () => {
    vi.useFakeTimers();
    installDomShim();
    const { svelteClient, Wrapper } = await getClientHarness();

    const stopStream = vi.fn();
    const startQrWebSession = vi.fn(async () => ({
      session: {
        sessionId: 'qrs-1',
        qrUri: 'https://cocinametu.es/q/1',
        viewBoxSize: 21,
        pathD: 'M1 1h1v1h-1z',
        ttlSeconds: 30,
        relayOnline: true,
      },
      stopStream,
    }));

    const target = new MockElement('div');
    const instance = svelteClient.mount(Wrapper, {
      target,
      props: {
        open: true,
        backend: { startQrWebSession },
        onClose: vi.fn(),
        onConnected: vi.fn(),
      },
    });
    svelteClient.flushSync();
    await flushMicrotasks();

    expect(startQrWebSession).toHaveBeenCalledTimes(1);
    expect(findElements(target, 'path')[0]?.getAttribute('d')).toBe('M1 1h1v1h-1z');

    svelteClient.unmount(instance);
    expect(stopStream).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(120_000);
    expect(startQrWebSession).toHaveBeenCalledTimes(1);
  });

  it('stops stream and skips timer when unmounted while startQrWebSession is still pending', async () => {
    vi.useFakeTimers();
    installDomShim();
    const { svelteClient, Wrapper } = await getClientHarness();

    const pending = deferred<{
      session: {
        sessionId: string;
        qrUri: string;
        viewBoxSize: number;
        pathD: string;
        ttlSeconds: number;
        relayOnline: boolean;
      };
      stopStream: () => void;
    }>();
    let capturedPaired: (() => void) | undefined;
    let capturedExpired: (() => void) | undefined;
    const stopStream = vi.fn();
    const onConnected = vi.fn();

    const startQrWebSession = vi.fn(
      (onPaired: () => void, onExpired: () => void) => {
        capturedPaired = onPaired;
        capturedExpired = onExpired;
        return pending.promise;
      },
    );

    const target = new MockElement('div');
    const instance = svelteClient.mount(Wrapper, {
      target,
      props: {
        open: true,
        backend: { startQrWebSession },
        onClose: vi.fn(),
        onConnected,
      },
    });
    svelteClient.flushSync();
    expect(startQrWebSession).toHaveBeenCalledTimes(1);

    // Unmount before the server answers.
    svelteClient.unmount(instance);

    pending.resolve({
      session: {
        sessionId: 'qrs-stale',
        qrUri: 'https://cocinametu.es/q/stale',
        viewBoxSize: 21,
        pathD: 'M9 9',
        ttlSeconds: 10,
        relayOnline: true,
      },
      stopStream,
    });
    await flushMicrotasks();

    expect(stopStream).toHaveBeenCalledTimes(1);
    capturedPaired?.();
    capturedExpired?.();
    expect(onConnected).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(60_000);
    expect(startQrWebSession).toHaveBeenCalledTimes(1);
  });

  it('prevents a late response from an earlier session from overwriting a newer QR session', async () => {
    vi.useFakeTimers();
    installDomShim();
    const { svelteClient, Wrapper } = await getClientHarness();

    type SessionResult = {
      session: {
        sessionId: string;
        qrUri: string;
        viewBoxSize: number;
        pathD: string;
        ttlSeconds: number;
        relayOnline: boolean;
      };
      stopStream: () => void;
    };

    const first = deferred<SessionResult>();
    const second = deferred<SessionResult>();
    const stopFirst = vi.fn();
    const stopSecond = vi.fn();
    const onConnected = vi.fn();
    const pairedCallbacks: Array<() => void> = [];
    const expiredCallbacks: Array<() => void> = [];

    const startQrWebSession = vi.fn((onPaired: () => void, onExpired: () => void) => {
      pairedCallbacks.push(onPaired);
      expiredCallbacks.push(onExpired);
      if (pairedCallbacks.length === 1) return first.promise;
      if (pairedCallbacks.length === 2) return second.promise;
      return Promise.resolve({
        session: {
          sessionId: 'qrs-3',
          qrUri: 'https://cocinametu.es/q/3',
          viewBoxSize: 25,
          pathD: 'M3 3',
          ttlSeconds: 60,
          relayOnline: true,
        },
        stopStream: vi.fn(),
      });
    });

    const target = new MockElement('div');
    const instance = svelteClient.mount(Wrapper, {
      target,
      props: {
        open: true,
        backend: { startQrWebSession },
        onClose: vi.fn(),
        onConnected,
      },
    });
    svelteClient.flushSync();
    expect(startQrWebSession).toHaveBeenCalledTimes(1);

    // Close and re-open before session 1 finishes.
    instance.setOpen?.(false);
    svelteClient.flushSync();
    instance.setOpen?.(true);
    svelteClient.flushSync();
    expect(startQrWebSession).toHaveBeenCalledTimes(2);

    // Session 2 responds first and becomes visible.
    second.resolve({
      session: {
        sessionId: 'qrs-2',
        qrUri: 'https://cocinametu.es/q/2',
        viewBoxSize: 29,
        pathD: 'M2 2',
        ttlSeconds: 60,
        relayOnline: true,
      },
      stopStream: stopSecond,
    });
    await flushMicrotasks();
    svelteClient.flushSync();

    expect(findElements(target, 'path')[0]?.getAttribute('d')).toBe('M2 2');
    expect(findElements(target, 'svg')[0]?.getAttribute('viewBox')).toBe('0 0 29 29');

    // Session 1 responds late: must be discarded without overwriting Session 2.
    first.resolve({
      session: {
        sessionId: 'qrs-1',
        qrUri: 'https://cocinametu.es/q/1',
        viewBoxSize: 21,
        pathD: 'M1 1',
        ttlSeconds: 10,
        relayOnline: true,
      },
      stopStream: stopFirst,
    });
    await flushMicrotasks();
    svelteClient.flushSync();

    expect(stopFirst).toHaveBeenCalledTimes(1);
    expect(stopSecond).not.toHaveBeenCalled();
    expect(findElements(target, 'path')[0]?.getAttribute('d')).toBe('M2 2');
    expect(findElements(target, 'svg')[0]?.getAttribute('viewBox')).toBe('0 0 29 29');

    // Late callbacks from Session 1 are ignored.
    pairedCallbacks[0]?.();
    expiredCallbacks[0]?.();
    expect(onConnected).not.toHaveBeenCalled();
    expect(startQrWebSession).toHaveBeenCalledTimes(2);

    // Session 1's shorter 10s TTL must not trigger a renewal; only Session 2's 60s TTL runs.
    await vi.advanceTimersByTimeAsync(15_000);
    expect(startQrWebSession).toHaveBeenCalledTimes(2);

    await vi.advanceTimersByTimeAsync(45_000);
    await flushMicrotasks();
    expect(startQrWebSession).toHaveBeenCalledTimes(3);

    svelteClient.unmount(instance);
  });
});
