export type EventListenerFn = (event: unknown) => void;

export interface FakeClassList {
  readonly tokens: Set<string>;
  readonly add: (...items: string[]) => void;
  readonly remove: (...items: string[]) => void;
  readonly has: (item: string) => boolean;
}

export interface FakeStyleDeclaration {
  readonly setProperty: (name: string, value: string) => void;
}

export interface FakeDomElementOptions {
  readonly insidePanel?: boolean;
  readonly isContentEditable?: boolean;
}

export interface FakeListenerTarget {
  readonly listeners: Map<string, EventListenerFn>;
  readonly addEventListener: (
    type: string,
    listener: EventListenerFn,
    options?: AddEventListenerOptions,
  ) => void;
}

export class FakeDomElement {
  public readonly tagName: string;
  public readonly insidePanel: boolean;
  public readonly isContentEditable: boolean;
  public readonly styleProperties: Map<string, string> = new Map<string, string>();
  public readonly attributes: Map<string, string> = new Map<string, string>();
  public readonly children: FakeDomElement[] = [];

  public readonly classList: FakeClassList = {
    tokens: new Set<string>(),
    add: (...items: string[]): void => {
      for (const item of items) {
        this.classList.tokens.add(item);
      }
    },
    remove: (...items: string[]): void => {
      for (const item of items) {
        this.classList.tokens.delete(item);
      }
    },
    has: (item: string): boolean => this.classList.tokens.has(item),
  };

  public readonly style: FakeStyleDeclaration = {
    setProperty: (name: string, value: string): void => {
      this.styleProperties.set(name, value);
    },
  };

  public removed = false;

  constructor(tagName: string, options: FakeDomElementOptions = {}) {
    this.tagName = tagName.toUpperCase();
    this.insidePanel = options.insidePanel ?? false;
    this.isContentEditable = options.isContentEditable ?? false;
  }

  public append(...nodes: FakeDomElement[]): void {
    this.children.push(...nodes);
  }

  public closest(selector: string): FakeDomElement | undefined {
    return selector === ".ui-panel, dialog" && this.insidePanel ? this : undefined;
  }

  public setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  public remove(): void {
    this.removed = true;
  }
}

export function createFakeListenerTarget(): FakeListenerTarget {
  const listeners = new Map<string, EventListenerFn>();
  return {
    listeners,
    addEventListener: (
      type: string,
      listener: EventListenerFn,
      options?: AddEventListenerOptions,
    ): void => {
      listeners.set(type, listener);
      options?.signal?.addEventListener("abort", () => {
        listeners.delete(type);
      });
    },
  };
}

export function withFakeDocument<T>(run: () => T): T {
  const restore = installFakeGlobals([
    ["document", { createElement: (tag: string): FakeDomElement => new FakeDomElement(tag) }],
  ]);
  try {
    return run();
  } finally {
    restore();
  }
}

export function installFakeGlobals(entries: readonly (readonly [string, unknown])[]): () => void {
  const target = globalThis as Record<string, unknown>;
  const saved = entries.map(
    ([key]) => [key, Object.getOwnPropertyDescriptor(target, key)] as const,
  );
  for (const [key, value] of entries) {
    Object.defineProperty(target, key, {
      configurable: true,
      writable: true,
      value,
    });
  }
  return (): void => {
    for (const [key, descriptor] of saved) {
      if (descriptor) {
        Object.defineProperty(target, key, descriptor);
      } else {
        Reflect.deleteProperty(target, key);
      }
    }
  };
}
