import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { describe, it } from "node:test";

import {
  CLIENT_RESET_VIEW,
  CLIENT_RESIZE,
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_FLOOD_FILL_BREADTH_FIRST,
  SERVER_INIT,
  type ServerInit,
  WS_CLOSE_SUPERSEDED,
} from "./src/core_protocol/protocol_api.ts";
import {
  DEFAULT_OVERLAY_FADE_MS,
  OVERLAY_COLOR_MONOCHROME,
} from "./src/core_protocol/transport_api.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  WORKER_INIT,
  WORKER_OVERLAY_RESIZE,
  type WorkerIndicatorSettings,
  type WorkerMessage,
} from "./src/core_worker/worker_api.ts";
import {
  CONNECTION_SUPERSEDED,
  SERVER_CONNECTION_STATUS,
  SERVER_WORKER_RECONNECT,
  SERVER_WORKER_VISIBILITY,
} from "./src/server/workers/client_api.ts";

const DIST_DIR_URL = new URL("../target/ui-dist/", import.meta.url);
const ASSETS_DIR_URL = new URL("../target/ui-dist/assets/", import.meta.url);
const WEB_DIST_DIR_URL = new URL("../target/web-dist/", import.meta.url);
const WEB_ASSETS_DIR_URL = new URL("../target/web-dist/assets/", import.meta.url);
const GOLDEN_CLIENT_MESSAGES_URL = new URL(
  "../crates/fractal_state/src/client-messages.golden.json",
  import.meta.url,
);

type Listener = (event: unknown) => void;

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

class FakeElement {
  public readonly tagName: string;
  public readonly classList = new FakeClassList();
  public readonly children: FakeElement[] = [];
  public readonly dataset: Record<string, string> = {};
  public readonly style = new FakeStyle();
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

class FakeOffscreenCanvas {
  public readonly context = new FakeContext2d();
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

interface WorkerListenerEntry {
  readonly listener: Listener;
  readonly once: boolean;
}

class FakeWorker {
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

const WEB_SOCKET_OPEN = 1;
const createdSockets: FakeWebSocket[] = [];

class FakeWebSocket {
  public readonly url: string;
  public readonly sentPayloads: string[] = [];
  public readonly sentBinaryPayloads: ArrayBuffer[] = [];
  readonly #listeners = new Map<string, Listener[]>();
  public binaryType = "";
  public readyState = WEB_SOCKET_OPEN;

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

function findBuiltAssetUrl(prefix: string, extension: string): URL {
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

function createSampleServerInit(): ServerInit {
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

function buildMinimalDom(): {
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

function withPatchedGlobals<T>(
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

void describe("Oxc production bundle smoke tests", () => {
  void it("preserves mobile viewport metadata, mobile input font-size rule, and strips assert calls", () => {
    const indexHtml = readFileSync(new URL("index.html", DIST_DIR_URL), "utf8");
    assert.match(indexHtml, /viewport-fit=cover/);
    assert.match(indexHtml, /interactive-widget=resizes-visual/);
    assert.match(indexHtml, /name="theme-color"/);
    assert.equal(/<style\b/i.test(indexHtml), false);
    assert.equal(/\sstyle\s*=/i.test(indexHtml), false);

    const cssText = readFileSync(findBuiltAssetUrl("index-", ".css"), "utf8");
    assert.match(cssText, /100dvh/);
    assert.match(cssText, /overscroll-behavior:\s*none/);
    assert.match(cssText, /safe-area-inset-top/);
    assert.match(cssText, /pointer:\s*coarse/);
    assert.match(cssText, /--thumb-size:\s*24px/);
    assert.match(cssText, /font-size:\s*16px/);
    assert.match(cssText, /color-scheme:\s*dark/);
    assert.match(cssText, /--z-chrome:\s*10/);
    assert.match(cssText, /prefers-reduced-transparency:\s*reduce/);
    assert.match(cssText, /forced-colors:\s*active/);
    assert.match(cssText, /forced-color-adjust:\s*none/);
    assert.equal(cssText.includes("!important"), false);

    const mainJs = readFileSync(findBuiltAssetUrl("index-", ".js"), "utf8");
    const workerJs = readFileSync(findBuiltAssetUrl("client-", ".js"), "utf8");
    assert.equal(mainJs.includes("Required canvas elements not found"), false);
    assert.equal(workerJs.includes("OVERLAY_RESIZE called before initialization"), false);
    assert.match(mainJs, /#[A-Za-z_$]/u);
    assert.match(workerJs, /#[A-Za-z_$]/u);
    assert.equal(mainJs.includes("#reconcileSwatches"), false);
    assert.equal(mainJs.includes("#watchDevicePixelRatio"), false);
    assert.equal(workerJs.includes("#renderFrame"), false);
    assert.equal(workerJs.includes("#handleWorkerMessage"), false);
    assert.equal(workerJs.includes("#splitBatches"), false);
    assert.equal(workerJs.includes("#completionBatches"), false);
    assert.equal(workerJs.trimEnd().includes("\n"), false);
  });

  void it("executes the Oxc-minified worker bundle cleanly and preserves unmangled ClientMessage JSON", async () => {
    createdSockets.length = 0;
    const goldenRaw = JSON.parse(readFileSync(GOLDEN_CLIENT_MESSAGES_URL, "utf8")) as unknown[];
    const workerListeners: Listener[] = [];
    const postedToMain: unknown[] = [];
    const rafQueue: ((now: number) => void)[] = [];

    await withPatchedGlobals(
      [
        ["WebSocket", FakeWebSocket],
        ["location", { protocol: "http:", host: "127.0.0.1:3000" }],
        [
          "addEventListener",
          (type: string, listener: Listener): void => {
            if (type === "message") workerListeners.push(listener);
          },
        ],
        [
          "postMessage",
          (message: unknown): void => {
            postedToMain.push(message);
          },
        ],
        [
          "requestAnimationFrame",
          (callback: (now: number) => void): number => {
            rafQueue.push(callback);
            return rafQueue.length;
          },
        ],
      ],
      async () => {
        const workerHref = findBuiltAssetUrl("client-", ".js").href;
        await import(`${workerHref}?smoke=worker`);

        assert.equal(workerListeners.length, 1);
        const dispatchWorker = workerListeners[0];
        assert.ok(dispatchWorker);

        const fractalCanvas = new FakeOffscreenCanvas(1, 1);
        const overlayCanvas = new FakeOffscreenCanvas(1, 1);
        dispatchWorker({
          data: {
            type: WORKER_INIT,
            fractalCanvas,
            overlayCanvas,
            pixelRatio: 1,
          },
        });

        assert.equal(createdSockets.length, 1);
        const socket = createdSockets[0];
        assert.ok(socket);
        assert.equal(socket.url, "ws://127.0.0.1:3000/ws/stream_fractal");
        assert.equal(socket.binaryType, "arraybuffer");

        const sampleInit = createSampleServerInit();
        socket.emitMessage(JSON.stringify(sampleInit));
        assert.deepEqual(postedToMain, [sampleInit]);

        for (const payload of goldenRaw) {
          dispatchWorker({ data: { type: WORKER_CLIENT_MESSAGE, payload } });
        }
        assert.deepEqual(
          socket.sentPayloads.map(raw => JSON.parse(raw) as unknown),
          goldenRaw,
        );

        dispatchWorker({
          data: {
            type: WORKER_CLIENT_MESSAGE,
            payload: { seq: 10, command: { type: CLIENT_RESIZE, width: 1, height: 1 } },
          },
        });
        dispatchWorker({
          data: {
            type: WORKER_OVERLAY_RESIZE,
            width: 1,
            height: 1,
            pixelRatio: 1,
          },
        });
        dispatchWorker({
          data: {
            type: WORKER_INDICATOR_SETTINGS,
            renderIndicator: true,
            cursorTrails: false,
            activeRegions: false,
            splitIndicator: false,
            completionIndicator: true,
            colorMode: OVERLAY_COLOR_MONOCHROME,
            fadeDurationMs: DEFAULT_OVERLAY_FADE_MS,
          },
        });

        // Header: [frameSeq=7, renderId=1, ackSeq=10, passIndex=5, completed=32, enabled=32, w=1,
        // h=1, cursors=0, splits=0, completedRects=0, tiles=1, originX=-2.0, originY=2.0,
        // scaleInv=1.0] + tile [0, 0, 1, 1, pixel].
        const frameWords = new Uint32Array(23);
        frameWords.set([7, 1, 10, 5, 32, 32, 1, 1, 0, 0, 0, 1], 0);
        const poseView = new DataView(frameWords.buffer, 48, 24);
        poseView.setFloat64(0, -2, true);
        poseView.setFloat64(8, 2, true);
        poseView.setFloat64(16, 1, true);
        frameWords.set([0, 0, 1, 1, 0xff1e_140a], 18);
        socket.emitMessage(frameWords.buffer);
        while (rafQueue.length > 0) {
          const nextFrame = rafQueue.shift();
          nextFrame?.(16);
        }

        assert.ok(fractalCanvas.context.putImageDataCalls.length >= 1);
        const drawn = fractalCanvas.context.putImageDataCalls.at(-1);
        assert.ok(drawn);
        assert.deepEqual([...drawn.imageData.data], [10, 20, 30, 255]);
        assert.equal(drawn.dirtyX, 0);
        assert.equal(drawn.dirtyY, 0);
        assert.equal(drawn.dirtyWidth, 1);
        assert.equal(drawn.dirtyHeight, 1);
        assert.equal(socket.sentBinaryPayloads.length, 1);
        const ackBuf = socket.sentBinaryPayloads[0];
        assert.ok(ackBuf);
        assert.equal(new DataView(ackBuf).getUint32(0, true), 7);

        // Superseded close (4000) notifies main thread without auto-reconnect; forced reconnect
        // opens a fresh socket and replays cached CLIENT_RESIZE on ServerInit.
        socket.emitClose(WS_CLOSE_SUPERSEDED);
        assert.deepEqual(postedToMain.at(-1), {
          type: SERVER_CONNECTION_STATUS,
          status: CONNECTION_SUPERSEDED,
        });
        assert.equal(createdSockets.length, 1);

        dispatchWorker({ data: { type: SERVER_WORKER_RECONNECT, force: true } });
        assert.equal(createdSockets.length, 2);
        const reconnectedSocket = createdSockets[1];
        assert.ok(reconnectedSocket);
        reconnectedSocket.emitMessage(JSON.stringify(sampleInit));
        assert.deepEqual(
          reconnectedSocket.sentPayloads.map(raw => JSON.parse(raw) as unknown),
          [{ seq: 0, command: { type: CLIENT_RESIZE, width: 1, height: 1 } }],
        );
      },
    );
  });

  void it("executes the Oxc-minified main bundle with real booleans and idempotent SERVER_INIT reconciliation", async () => {
    const { documentRoot, byId } = buildMinimalDom();
    const documentElement = new FakeElement("html");
    const workers: FakeWorker[] = [];
    const fakeDocument = {
      documentElement,
      visibilityState: "visible",
      addEventListener: (): void => {},
      createElement: (tag: string): FakeElement => new FakeElement(tag),
      querySelector: (selector: string): FakeElement | undefined =>
        documentRoot.querySelector(selector),
      querySelectorAll: (selector: string): FakeElement[] =>
        documentRoot.querySelectorAll(selector),
    };

    class CapturingWorker extends FakeWorker {
      constructor() {
        super();
        workers.push(this);
      }
    }

    await withPatchedGlobals(
      [
        ["document", fakeDocument],
        ["Worker", CapturingWorker],
        ["devicePixelRatio", 2],
        ["innerWidth", 800],
        ["innerHeight", 600],
        [
          "addEventListener",
          (): void => {
            // No-op in minimal window shim.
          },
        ],
        [
          "matchMedia",
          (): { addEventListener: () => void } => ({
            addEventListener: (): void => {
              // No-op in minimal matchMedia shim.
            },
          }),
        ],
      ],
      async () => {
        const mainHref = findBuiltAssetUrl("index-", ".js").href;
        await import(`${mainHref}?smoke=main`);

        assert.equal(workers.length, 1);
        const worker = workers[0];
        assert.ok(worker);
        assert.equal(worker.postedMessages.length, 2);
        assert.equal(worker.postedMessages[0]?.type, SERVER_WORKER_VISIBILITY);
        assert.equal(worker.postedMessages[1]?.type, WORKER_INIT);

        const sampleInit = createSampleServerInit();
        worker.emitMessage(sampleInit);

        const fractalSettings = byId.get("fractal-settings");
        const overlaySettings = byId.get("overlay-settings");
        const resetButton = byId.get("reset-view-button");
        assert.ok(fractalSettings && overlaySettings && resetButton);

        const controlsAfterFirstInit = fractalSettings.children.length;
        const messagesAfterFirstInit = worker.postedMessages.length;
        assert.ok(controlsAfterFirstInit > 0);
        assert.equal(documentElement.style.getPropertyValue("--color-bg-opacity"), "40%");

        // A second SERVER_INIT must reconcile updated server state idempotently without duplicating DOM or echoing messages.
        const updatedInit: ServerInit = {
          ...sampleInit,
          fractal: { fractal: FRACTAL_JULIA, cx: -0.4, cy: 0.6 },
          palette: [
            { r: 10, g: 20, b: 30, steps: 16 },
            { r: 40, g: 50, b: 60, steps: 24 },
          ],
        };
        worker.emitMessage(updatedInit);
        assert.equal(fractalSettings.children.length, controlsAfterFirstInit);
        assert.equal(worker.postedMessages.length, messagesAfterFirstInit);
        const fractalSelect = fractalSettings.querySelector("select");
        assert.ok(fractalSelect);
        assert.equal(fractalSelect.value, FRACTAL_JULIA);

        // Toggle an overlay checkbox to verify Oxc did not rewrite booleans to integers (1/0).
        const checkboxes = overlaySettings.querySelectorAll("input");
        const firstCheckbox = checkboxes[0];
        assert.ok(firstCheckbox);
        firstCheckbox.checked = false;
        firstCheckbox.dispatch("change");

        const indicatorMessage = worker.postedMessages.find(
          (msg): msg is WorkerIndicatorSettings => msg.type === WORKER_INDICATOR_SETTINGS,
        );
        assert.ok(indicatorMessage);
        assert.equal(typeof indicatorMessage.renderIndicator, "boolean");
        assert.equal(typeof indicatorMessage.splitIndicator, "boolean");
        assert.equal(typeof indicatorMessage.completionIndicator, "boolean");
        assert.equal(indicatorMessage.renderIndicator, false);
        assert.equal(indicatorMessage.splitIndicator, true);
        assert.equal(indicatorMessage.completionIndicator, true);

        // A subsequent SERVER_INIT must preserve client-local overlay preferences.
        worker.emitMessage(sampleInit);
        assert.equal(firstCheckbox.checked, false);
        assert.equal(fractalSelect.value, FRACTAL_MANDELBROT);

        // Connection status pill reveals on tab takeover and hides cleanly on reconnect ServerInit.
        const statusPill = documentRoot.querySelector(".status-pill");
        assert.ok(statusPill);
        assert.equal(statusPill.classList.has("hidden"), true);
        worker.emitMessage({ type: SERVER_CONNECTION_STATUS, status: CONNECTION_SUPERSEDED });
        assert.equal(statusPill.classList.has("hidden"), false);
        worker.emitMessage(sampleInit);
        assert.equal(statusPill.classList.has("hidden"), true);

        resetButton.dispatch("click");
        assert.deepEqual(worker.postedMessages.at(-1), {
          type: WORKER_CLIENT_MESSAGE,
          payload: { seq: 2, command: { type: CLIENT_RESET_VIEW } },
        });
      },
    );
  });

  void it("emits root ./sw.js, relative assets, zero blob URLs, and Oxc-minified workers for src/web", () => {
    const webHtml = readFileSync(new URL("index.html", WEB_DIST_DIR_URL), "utf8");
    assert.match(webHtml, /viewport-fit=cover/);
    assert.match(webHtml, /interactive-widget=resizes-visual/);
    assert.match(webHtml, /name="theme-color"/);
    assert.equal(/<style\b/i.test(webHtml), false);
    assert.equal(/\sstyle\s*=/i.test(webHtml), false);
    assert.match(webHtml, /href="\.\/assets\/main-[^"]+\.css"/);
    assert.match(webHtml, /src="\.\/assets\/main-[^"]+\.js"/);

    const swJs = readFileSync(new URL("sw.js", WEB_DIST_DIR_URL), "utf8");
    assert.match(swJs, /Cross-Origin-Opener-Policy/);
    assert.match(swJs, /Cross-Origin-Embedder-Policy/);
    assert.match(swJs, /Cross-Origin-Resource-Policy/);
    assert.match(swJs, /only-if-cached/);
    assert.equal(swJs.includes("blob:"), false);

    const webAssets = readdirSync(WEB_ASSETS_DIR_URL);
    const mainFile = webAssets.find(name => name.startsWith("main-") && name.endsWith(".js"));
    const presenterFile = webAssets.find(
      name => name.startsWith("presenter-") && name.endsWith(".js"),
    );
    const coordinatorFile = webAssets.find(
      name => name.startsWith("coordinator-") && name.endsWith(".js"),
    );
    const computeFile = webAssets.find(name => name.startsWith("compute-") && name.endsWith(".js"));
    assert.ok(mainFile && presenterFile && coordinatorFile && computeFile);

    const webMainJs = readFileSync(new URL(mainFile, WEB_ASSETS_DIR_URL), "utf8");
    const presenterJs = readFileSync(new URL(presenterFile, WEB_ASSETS_DIR_URL), "utf8");
    assert.equal(webMainJs.includes("Required canvas elements not found"), false);
    assert.equal(webMainJs.includes("blob:"), false);
    assert.equal(webMainJs.includes(".terminate("), false);
    assert.equal(presenterJs.includes("Wasm initRuntime failed"), false);
    assert.equal(presenterJs.includes("#consumeSharedFrameSlot"), false);
    assert.match(presenterJs, /#[A-Za-z_$]/u);
    assert.equal(presenterJs.trimEnd().includes("\n"), false);
  });
});
