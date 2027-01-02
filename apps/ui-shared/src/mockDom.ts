// DOM mínimo para las pruebas que montan la aplicación entera.

type EventListenerFn = (event: unknown) => void;

export class MockNode {
  childNodes: MockNode[] = [];
  parentNode: MockNode | null = null;
  nodeType = 1;
  private listeners = new Map<string, Set<EventListenerFn>>();

  appendChild<T extends MockNode>(node: T): T {
    return this.insertBefore(node, null);
  }

  insertBefore<T extends MockNode>(node: T, ref: MockNode | null): T {
    if (node.nodeType === 11) {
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

  get parentElement(): MockNode | null {
    return this.parentNode;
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

  /** Llama a los oyentes de este nodo con `event` tal cual. */
  emit(type: string, event: unknown): void {
    for (const fn of [...(this.listeners.get(type) ?? [])]) fn(event);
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

export class MockText extends MockNode {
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

export class MockComment extends MockNode {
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

export function parseHtmlFragment(html: string): MockElement {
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

export class MockElement extends MockNode {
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
    if (this.tagName === 'FRAGMENT') this.nodeType = 11;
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

  className = '';
  style = { setProperty() {}, removeProperty() {} };
  tabIndex = 0;
  inert = false;
  checked = false;

  focus(): void {
    const doc = (globalThis as Record<string, unknown>).document as MockDocument | undefined;
    if (doc) doc.activeElement = this;
  }

  select(): void {}

  hasAttribute(key: string): boolean {
    return key in this.attributes;
  }

  closest(): MockElement | null {
    return null;
  }

  matches(): boolean {
    return false;
  }

  /** Solo entiende el nombre de una etiqueta, con o sin antepasado. */
  querySelector(selector: string): MockElement | null {
    const tag = selector.split(' ').at(-1)!;
    return /^[a-z0-9]+$/.test(tag) ? (findElements(this, tag)[0] ?? null) : null;
  }

  append(node: MockNode): void {
    node.parentNode?.removeChild(node);
    this.appendChild(node);
  }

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

export class MockTemplate extends MockElement {
  content: MockElement;

  constructor() {
    super('template');
    this.content = new MockElement('fragment');
  }

  override set innerHTML(html: string) {
    this.content.innerHTML = html;
  }
}

export class MockDocument extends MockNode {
  documentElement = new MockElement('html');
  body = new MockElement('body');
  title = '';
  hidden = false;
  activeElement: MockElement | null = null;

  querySelector(selector: string): MockElement | null {
    return this.body.querySelector(selector);
  }

  createElement(tag: string): MockElement {
    return tag === 'template' ? new MockTemplate() : new MockElement(tag);
  }

  createElementNS(_ns: string, tag: string): MockElement {
    return new MockElement(tag);
  }

  createDocumentFragment(): MockElement {
    return new MockElement('fragment');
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

export function findElements(root: MockNode, tagName: string): MockElement[] {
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

class NoObserver {
  observe(): void {}
  disconnect(): void {}
}

/** Historial que avisa en la siguiente vuelta, como el del navegador. */
class MockHistory {
  private entries: unknown[] = [null];
  private at = 0;

  constructor(private readonly events: MockNode) {}

  get state(): unknown {
    return this.entries[this.at];
  }

  pushState(state: unknown): void {
    this.entries = [...this.entries.slice(0, this.at + 1), state];
    this.at += 1;
  }

  replaceState(state: unknown): void {
    this.entries[this.at] = state;
  }

  back(): void {
    this.go(-1);
  }

  go(delta: number): void {
    const next = this.at + delta;
    if (delta === 0 || next < 0 || next >= this.entries.length) return;
    this.at = next;
    queueMicrotask(() => this.events.emit('popstate', { state: this.state }));
  }
}

const replaced = [
  'Node',
  'Element',
  'HTMLElement',
  'HTMLDialogElement',
  'HTMLMediaElement',
  'Text',
  'Comment',
  'document',
  'window',
  'history',
  'localStorage',
  'customElements',
  'MutationObserver',
  'ResizeObserver',
  'addEventListener',
  'removeEventListener',
  'scrollTo',
];
const originals = new Map(replaced.map((key) => [key, (globalThis as Record<string, unknown>)[key]]));

export function installMockDom(): MockDocument {
  const g = globalThis as Record<string, unknown>;
  const events = new MockNode();
  const doc = new MockDocument();
  const store = new Map<string, string>();
  Object.assign(g, {
    Node: MockNode,
    Element: MockElement,
    HTMLElement: MockElement,
    HTMLDialogElement: MockElement,
    HTMLMediaElement: class {},
    Text: MockText,
    Comment: MockComment,
    document: doc,
    window: globalThis,
    history: new MockHistory(events),
    customElements: { get: () => undefined },
    MutationObserver: NoObserver,
    ResizeObserver: NoObserver,
    addEventListener: events.addEventListener.bind(events),
    removeEventListener: events.removeEventListener.bind(events),
    scrollTo: () => {},
    localStorage: {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => store.set(key, value),
      removeItem: (key: string) => store.delete(key),
    },
  });
  return doc;
}

export function restoreDom(): void {
  const g = globalThis as Record<string, unknown>;
  for (const [key, value] of originals) {
    if (value === undefined) delete g[key];
    else g[key] = value;
  }
}
