import assert from "node:assert/strict";
import { readdirSync } from "node:fs";

import {
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST,
  SERVER_INIT,
  type ServerInit,
} from "../src/core_protocol/protocol_api.ts";
import { type WorkerMessage } from "../src/core_worker/worker_api.ts";

export const DIST_DIR_URL: URL = new URL("../../target/ui-dist/", import.meta.url);
export const ASSETS_DIR_URL: URL = new URL("../../target/ui-dist/assets/", import.meta.url);
export const WEB_DIST_DIR_URL: URL = new URL("../../target/web-dist/", import.meta.url);
export const WEB_ASSETS_DIR_URL: URL = new URL("../../target/web-dist/assets/", import.meta.url);
export const GOLDEN_CLIENT_MESSAGES_URL: URL = new URL(
  "../../crates/fractal_state/src/client-messages.golden.json",
  import.meta.url,
);

export type Listener = (event: unknown) => void;

const WEB_SOCKET_OPEN = 1;
export const createdSockets: FakeWebSocket[] = [];

export class FakeElement {
  public readonly tagName: string;
  public readonly classList: FakeClassList = new FakeClassList();
  public readonly children: FakeElement[] = [];
  public readonly dataset: Record<string, string> = {};
  public readonly style: FakeStyle = new FakeStyle();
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

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
  }

  public addEventListener(type: string, listener: Listener): void {
    const list = this.#listeners.get(type) ?? [];
    list.push(listener);
    this.#listeners.set(type, list);
  }

  public dispatch(type: string, event: unknown = {}): void {
    for (const listener of this.#listeners.get(type) ?? []) {
      listener(event);
    }
  }

  public setAttribute(): void {
    // No-op in minimal DOM shim.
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

  public replaceChildren(...nodes: (FakeElement | string)[]): void {
    for (const child of this.children) {
      child.parent = undefined;
    }
    this.children.length = 0;
    this.append(...nodes);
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
    if (selector.startsWith("#")) {
      return this.id === selector.slice(1);
    }
    if (selector.startsWith(".")) {
      return this.classList.has(selector.slice(1));
    }
    return this.tagName === selector.toUpperCase();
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

export class FakeWorker {
  public readonly postedMessages: WorkerMessage[] = [];
  readonly #listeners = new Map<string, WorkerListenerEntry[]>();

  public addEventListener(
    type: string,
    listener: Listener,
    options?: { readonly once?: boolean },
  ): void {
    const list = this.#listeners.get(type) ?? [];
    list.push({ listener, once: options?.once === true });
    this.#listeners.set(type, list);
  }

  public postMessage(message: WorkerMessage): void {
    this.postedMessages.push(message);
  }

  public emitMessage(data: unknown): void {
    const list = this.#listeners.get("message") ?? [];
    const remaining: WorkerListenerEntry[] = [];
    for (const entry of list) {
      if (!entry.once) remaining.push(entry);
    }
    this.#listeners.set("message", remaining);
    for (const entry of list) {
      entry.listener({ data });
    }
  }
}

export class FakeWebSocket {
  public readonly url: string;
  public readonly sentPayloads: string[] = [];
  public readonly sentBinaryPayloads: ArrayBuffer[] = [];
  readonly #listeners = new Map<string, Listener[]>();
  public binaryType = "";
  public readyState: number = WEB_SOCKET_OPEN;

  constructor(url: string) {
    this.url = url;
    createdSockets.push(this);
  }

  public addEventListener(type: string, listener: Listener): void {
    const list = this.#listeners.get(type) ?? [];
    list.push(listener);
    this.#listeners.set(type, list);
  }

  public close(): void {
    // No-op in minimal WebSocket shim.
  }

  public send(payload: string | ArrayBuffer): void {
    if (typeof payload === "string") {
      this.sentPayloads.push(payload);
    } else {
      this.sentBinaryPayloads.push(payload);
    }
  }

  public emitMessage(data: unknown): void {
    for (const listener of this.#listeners.get("message") ?? []) {
      listener({ data });
    }
  }

  public emitClose(code: number): void {
    this.readyState = 3;
    for (const listener of this.#listeners.get("close") ?? []) {
      listener({ code });
    }
  }
}

Object.defineProperty(FakeWebSocket, "OPEN", { value: WEB_SOCKET_OPEN });

export function findBuiltAssetUrl(prefix: string, extension: string): URL {
  const matches = readdirSync(ASSETS_DIR_URL).filter(
    name => name.startsWith(prefix) && name.endsWith(extension),
  );
  assert.equal(
    matches.length,
    1,
    `Expected 1 built asset matching ${prefix}*${extension}, found ${matches.length.toString()}`,
  );
  const match = matches[0];
  assert.ok(match);
  return new URL(match, ASSETS_DIR_URL);
}

export function createSampleServerInit(): ServerInit {
  return {
    type: SERVER_INIT,
    threads: { maxThreads: 8, threadCount: 4 },
    fractal: { fractal: FRACTAL_MANDELBROT },
    maxIterations: 25_000,
    strategy: RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST,
    passMask: 511,
    palette: [{ r: 0, g: 7, b: 100, steps: 32 }],
  };
}

export function buildMinimalDom(): {
  readonly documentRoot: FakeElement;
  readonly byId: ReadonlyMap<string, FakeElement>;
} {
  const documentRoot = new FakeElement("main");
  const byId = new Map<string, FakeElement>();

  const register = (tag: string, id: string): FakeElement => {
    const element = new FakeElement(tag);
    element.id = id;
    byId.set(id, element);
    return element;
  };

  documentRoot.append(
    register("canvas", "fractal-canvas"),
    register("canvas", "overlay-canvas"),
    register("button", "settings-button"),
    register("button", "reset-view-button"),
  );

  const settingsPane = register("div", "settings-pane");
  const tabTargets = ["#general-tab", "#fractal-tab", "#render-tab", "#overlay-tab", "#colors-tab"];
  for (const target of tabTargets) {
    const tabButton = new FakeElement("button");
    tabButton.classList.add("tab-button");
    tabButton.dataset["tabTarget"] = target;
    settingsPane.append(tabButton);
  }

  const groups: readonly (readonly [string, readonly string[]])[] = [
    ["general-tab", ["panel-theme-settings", "display-settings"]],
    ["fractal-tab", ["fractal-settings"]],
    ["render-tab", ["render-settings"]],
    ["overlay-tab", ["overlay-settings"]],
    ["colors-tab", ["palette-overview", "color-editor", "color-editor-controls"]],
  ];
  for (const [tabId, childIds] of groups) {
    const tabContent = register("div", tabId);
    for (const childId of childIds) {
      tabContent.append(register("fieldset", childId));
    }
    settingsPane.append(tabContent);
  }
  documentRoot.append(settingsPane);

  return { documentRoot, byId };
}

export function withPatchedGlobals<T>(
  overrides: readonly (readonly [string, unknown])[],
  run: () => Promise<T>,
): Promise<T> {
  const target = globalThis as Record<string, unknown>;
  const saved = new Map<string, PropertyDescriptor | undefined>();
  for (const [key, value] of overrides) {
    saved.set(key, Object.getOwnPropertyDescriptor(target, key));
    Object.defineProperty(target, key, { value, configurable: true, writable: true });
  }

  return run().finally(() => {
    for (const [key, descriptor] of saved) {
      if (descriptor) {
        Object.defineProperty(target, key, descriptor);
      } else {
        Reflect.deleteProperty(target, key);
      }
    }
  });
}

class FakeClassList {
  readonly #classes = new Set<string>();

  public has(token: string): boolean {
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

interface WorkerListenerEntry {
  readonly listener: Listener;
  readonly once: boolean;
}
