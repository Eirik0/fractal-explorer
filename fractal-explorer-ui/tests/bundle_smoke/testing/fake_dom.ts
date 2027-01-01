import { type Listener } from "./fake_transport.ts";

const SIMPLE_TOKEN_RE = /^[A-Za-z0-9_-]+$/u;
const SIMPLE_TAG_RE = /^[A-Za-z][A-Za-z0-9-]*$/u;

export class FakeElement {
  public readonly tagName: string;
  public readonly classList: FakeClassList = new FakeClassList();
  public readonly children: FakeElement[] = [];
  public readonly dataset: Record<string, string> = {};
  public readonly style: FakeStyle = new FakeStyle();
  readonly #attributes = new Map<string, string>();
  readonly #listeners = new Map<string, Listener[]>();
  public parent: FakeElement | undefined = undefined;
  public id = "";
  public type = "";
  public value = "";
  public checked = false;
  public disabled = false;
  public selected = false;
  public textContent = "";
  public title = "";
  public ariaLabel = "";
  public htmlFor = "";
  public min = "";
  public max = "";
  public step = "";
  public width = 0;
  public height = 0;
  public open = false;
  public scrollTop = 0;
  public tabIndex = 0;
  public inputMode = "";
  public spellcheck = false;
  public autocomplete = "";
  public alt = "";
  public draggable = false;
  public decoding = "";

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public addEventListener(type: string, listener: Listener): void {
    const list = this.#listeners.get(type) ?? [];
    list.push(listener);
    this.#listeners.set(type, list);
  }

  public close(): void {
    if (!this.open) return;
    this.open = false;
    this.dispatch("close");
  }

  public showModal(): void {
    this.open = true;
  }

  public dispatch(type: string, event: unknown = {}): void {
    for (const listener of this.#listeners.get(type) ?? []) {
      listener(event);
    }
  }

  public setAttribute(name: string, value: string): void {
    this.#attributes.set(name, value);
  }

  public getAttribute(name: string): string | undefined {
    return this.#attributes.get(name);
  }

  public removeAttribute(name: string): void {
    this.#attributes.delete(name);
  }

  public after(...nodes: (FakeElement | string)[]): void {
    const parent = this.parent;
    if (!parent) return;
    const index = parent.children.indexOf(this);
    if (index === -1) return;
    const elements: FakeElement[] = [];
    for (const node of nodes) {
      if (typeof node !== "string") {
        node.parent = parent;
        elements.push(node);
      }
    }
    parent.children.splice(index + 1, 0, ...elements);
  }

  public focus(): void {
    // No-op in minimal DOM shim.
  }

  public blur(): void {
    // No-op in minimal DOM shim.
  }

  public contains(node: unknown): boolean {
    if (node === this) return true;
    for (const child of this.children) {
      if (child.contains(node)) return true;
    }
    return false;
  }

  public before(...nodes: (FakeElement | string)[]): void {
    const parent = this.parent;
    if (!parent) return;
    const index = parent.children.indexOf(this);
    if (index === -1) return;
    const elements: FakeElement[] = [];
    for (const node of nodes) {
      if (typeof node !== "string") {
        node.parent = parent;
        elements.push(node);
      }
    }
    parent.children.splice(index, 0, ...elements);
  }

  public replaceChildren(...nodes: (FakeElement | string)[]): void {
    for (const child of this.children) {
      child.parent = undefined;
    }
    this.children.length = 0;
    this.append(...nodes);
  }

  public append(...nodes: (FakeElement | string)[]): void {
    for (const node of nodes) {
      if (typeof node !== "string") {
        node.parent = this;
        this.children.push(node);
      }
    }
  }

  public remove(): void {
    const parent = this.parent;
    if (!parent) return;
    const index = parent.children.indexOf(this);
    if (index !== -1) {
      parent.children.splice(index, 1);
    }
    this.parent = undefined;
  }

  public scrollIntoView(): void {
    // No-op in minimal DOM shim.
  }

  public transferControlToOffscreen(): FakeOffscreenCanvas {
    return new FakeOffscreenCanvas(this.width, this.height);
  }

  public querySelector(selector: string): FakeElement | undefined {
    return this.querySelectorAll(selector)[0];
  }

  public querySelectorAll(selector: string): FakeElement[] {
    const matches: FakeElement[] = [];
    this.#collectMatches(selector, matches);
    return matches;
  }

  #collectMatches(selector: string, matches: FakeElement[]): void {
    for (const child of this.children) {
      if (child.#matchesSelector(selector)) {
        matches.push(child);
      }
      child.#collectMatches(selector, matches);
    }
  }

  #matchesSelector(selector: string): boolean {
    if (selector.startsWith("#") && SIMPLE_TOKEN_RE.test(selector.slice(1))) {
      return this.id === selector.slice(1);
    }
    if (selector.startsWith(".") && SIMPLE_TOKEN_RE.test(selector.slice(1))) {
      return this.classList.has(selector.slice(1));
    }
    if (SIMPLE_TAG_RE.test(selector)) {
      return this.tagName === selector.toUpperCase();
    }
    throw new Error(`Unsupported FakeElement selector "${selector}"`);
  }
}

export class FakeOffscreenCanvas {
  public readonly context: FakeContext2d = new FakeContext2d();
  public width: number;
  public height: number;

  constructor(width: number, height: number) {
    this.width = width;
    this.height = height;
  }

  public getContext(type: string): FakeContext2d | undefined {
    return type === "2d" ? this.context : undefined;
  }
}

export function buildMinimalDom(): {
  readonly documentRoot: FakeElement;
  readonly byId: ReadonlyMap<string, FakeElement>;
} {
  const documentRoot = new FakeElement("main");
  const byId = new Map<string, FakeElement>();

  const viewportStage = registerElement(byId, "div", "viewport-stage");
  viewportStage.append(
    registerElement(byId, "canvas", "fractal-canvas"),
    registerElement(byId, "canvas", "overlay-canvas"),
  );
  documentRoot.append(
    viewportStage,
    registerElement(byId, "button", "settings-button"),
    registerElement(byId, "button", "presets-button"),
    registerElement(byId, "button", "diagnostics-button"),
    registerElement(byId, "button", "reset-view-button"),
    registerElement(byId, "button", "help-button"),
  );

  const settingsPane = registerElement(byId, "div", "settings-pane");
  const tabIds = ["general-tab", "fractal-tab", "render-tab", "overlay-tab", "colors-tab"];
  for (const tabId of tabIds) {
    const tabButton = new FakeElement("button");
    tabButton.classList.add("tab-button");
    if (tabId === "fractal-tab") {
      tabButton.classList.add("active");
    }
    tabButton.setAttribute("aria-controls", tabId);
    settingsPane.append(tabButton);
  }

  const groups: readonly (readonly [string, readonly string[]])[] = [
    ["general-tab", ["panel-theme-settings", "display-settings"]],
    ["fractal-tab", ["fractal-settings", "fractal-parameters"]],
    ["render-tab", ["render-settings"]],
    ["overlay-tab", ["overlay-live-settings", "overlay-fade-settings", "overlay-style-settings"]],
    ["colors-tab", ["palette-overview", "color-editor", "color-editor-controls"]],
  ];
  for (const [tabId, childIds] of groups) {
    const tabContent = registerElement(byId, "div", tabId);
    for (const childId of childIds) {
      tabContent.append(registerElement(byId, "fieldset", childId));
    }
    settingsPane.append(tabContent);
  }
  documentRoot.append(settingsPane);

  return { documentRoot, byId };
}

function registerElement(byId: Map<string, FakeElement>, tag: string, id: string): FakeElement {
  const element = new FakeElement(tag);
  element.id = id;
  byId.set(id, element);
  return element;
}

class FakeClassList {
  readonly #classes = new Set<string>();

  public has(token: string): boolean {
    return this.#classes.has(token);
  }

  public contains(token: string): boolean {
    return this.#classes.has(token);
  }

  public add(...tokens: string[]): void {
    for (const token of tokens) {
      this.#classes.add(token);
    }
  }

  public remove(...tokens: string[]): void {
    for (const token of tokens) {
      this.#classes.delete(token);
    }
  }

  public toggle(token: string, force?: boolean): boolean {
    if (force === true) {
      this.#classes.add(token);
      return true;
    }
    if (force === false) {
      this.#classes.delete(token);
      return false;
    }
    if (this.#classes.has(token)) {
      this.#classes.delete(token);
      return false;
    }
    this.#classes.add(token);
    return true;
  }
}

class FakeStyle {
  readonly #properties = new Map<string, string>();
  public background = "";
  public backgroundColor = "";

  public setProperty(name: string, value: string): void {
    this.#properties.set(name, value);
  }

  public getPropertyValue(name: string): string {
    return this.#properties.get(name) ?? "";
  }
}

interface FakeImageData {
  readonly data: Uint8ClampedArray;
  readonly width: number;
  readonly height: number;
}

interface PutImageDataCall {
  readonly imageData: FakeImageData;
  readonly dirtyX: number | undefined;
  readonly dirtyY: number | undefined;
  readonly dirtyWidth: number | undefined;
  readonly dirtyHeight: number | undefined;
}

class FakeContext2d {
  public readonly putImageDataCalls: PutImageDataCall[] = [];
  public readonly drawImageCalls: FakeOffscreenCanvas[] = [];
  public imageSmoothingEnabled = true;
  public imageSmoothingQuality = "medium";

  public setTransform(): void {
    // No-op in minimal 2D context shim.
  }

  public drawImage(source: FakeOffscreenCanvas): void {
    this.drawImageCalls.push(source);
  }

  public createImageData(width: number, height: number): FakeImageData {
    return { data: new Uint8ClampedArray(width * height * 4), width, height };
  }

  public putImageData(imageData: FakeImageData, ...coords: readonly number[]): void {
    const [, , dirtyX, dirtyY, dirtyWidth, dirtyHeight] = coords;
    this.putImageDataCalls.push({ imageData, dirtyX, dirtyY, dirtyWidth, dirtyHeight });
  }

  public clearRect(): void {
    // No-op in minimal 2D context shim.
  }
}
