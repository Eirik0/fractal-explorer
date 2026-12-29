import { type ExplorerHudShell, createExplorerHudShell } from "../core_dom/hud_shell.ts";
import { getDevicePixelRatio } from "../core_dom/viewport.ts";
import { AppStateStore, createInitialAppState } from "../core_protocol/app_state.ts";
import { assert } from "../core_protocol/assert.ts";
import { createWorkerRenderTransport } from "../core_worker/worker_render_transport.ts";
import { isWorkerRenderStatus } from "../core_worker/worker_transport.ts";
import { bootstrapCrossOriginIsolation } from "./coi_bootstrap.ts";
import { negotiateWasmMemory } from "./runtime/wasm_memory.ts";
import {
  WASM_SINGLE_URL,
  WASM_THREADED_URL,
  WEB_AUX_BOOT,
  WEB_HOST_READY,
  WEB_MODE_SINGLE,
  WEB_MODE_THREADED,
  WEB_SPAWN_COMPUTE_WORKERS,
  WEB_WORKER_BOOT,
  WEB_WORKER_SHUTDOWN,
  type WebAuxBootMessage,
  type WebHostReadyMessage,
  type WebSpawnComputeWorkersMessage,
  type WebWorkerBootMessage,
  type WebWorkerShutdownMessage,
  type WorkerMemorySlab,
} from "./runtime/web_worker_api.ts";

void bootWebApp();

async function bootWebApp(): Promise<void> {
  const coi = await bootstrapCrossOriginIsolation();
  if (coi.reloading) {
    return;
  }

  const viewportStage = document.querySelector<HTMLDivElement>("#viewport-stage");
  const fractalCanvas = document.querySelector<HTMLCanvasElement>("#fractal-canvas");
  const overlayCanvas = document.querySelector<HTMLCanvasElement>("#overlay-canvas");
  assert(viewportStage && fractalCanvas && overlayCanvas, "Required canvas elements not found");

  const hudShell = createExplorerHudShell();
  if (coi.fallbackReason) {
    hudShell.showDismissibleNotice(coi.fallbackReason);
  }

  const isThreaded = coi.mode === WEB_MODE_THREADED;
  // Only SharedArrayBuffer-backed WebAssembly.Memory can cross Worker postMessage; single-threaded
  // fallback negotiates its unshared linear memory directly inside the Presenter Worker.
  const negotiated = isThreaded ? negotiateWasmMemory(true) : undefined;
  const module = await compileWasmModule(isThreaded ? WASM_THREADED_URL : WASM_SINGLE_URL);

  const initialPixelRatio = getDevicePixelRatio();
  // Transfer minimal 1x1 placeholders so Viewport(transport, ready.maxPixels) performs the single
  // authoritative backing-store allocation governed by fractal_wasm::governedMaxPixels.
  fractalCanvas.width = 1;
  fractalCanvas.height = 1;
  overlayCanvas.width = 1;
  overlayCanvas.height = 1;

  const offscreenFractal = fractalCanvas.transferControlToOffscreen();
  const offscreenOverlay = overlayCanvas.transferControlToOffscreen();
  const presenter = new Worker(new URL("workers/presenter.ts", import.meta.url), {
    type: "module",
  });

  bindPresenterLifecycle({
    presenter,
    viewportStage,
    hudShell,
    module,
    memory: negotiated?.memory,
    fallbackReason: coi.fallbackReason,
  });

  const bootMessage = createWebBootMessage({
    negotiated,
    module,
    fractalCanvas: offscreenFractal,
    overlayCanvas: offscreenOverlay,
    pixelRatio: initialPixelRatio,
  });
  presenter.postMessage(bootMessage, [offscreenFractal, offscreenOverlay]);
}

function createWebBootMessage(options: {
  readonly negotiated:
    | { readonly memory: WebAssembly.Memory; readonly maxPages: number }
    | undefined;
  readonly module: WebAssembly.Module;
  readonly fractalCanvas: OffscreenCanvas;
  readonly overlayCanvas: OffscreenCanvas;
  readonly pixelRatio: number;
}): WebWorkerBootMessage {
  if (options.negotiated) {
    return {
      type: WEB_WORKER_BOOT,
      mode: WEB_MODE_THREADED,
      module: options.module,
      memory: options.negotiated.memory,
      maxPages: options.negotiated.maxPages,
      maxThreads: Math.max(1, Math.floor(navigator.hardwareConcurrency || 4)),
      fractalCanvas: options.fractalCanvas,
      overlayCanvas: options.overlayCanvas,
      pixelRatio: options.pixelRatio,
    };
  }
  return {
    type: WEB_WORKER_BOOT,
    mode: WEB_MODE_SINGLE,
    module: options.module,
    fractalCanvas: options.fractalCanvas,
    overlayCanvas: options.overlayCanvas,
    pixelRatio: options.pixelRatio,
  };
}

async function compileWasmModule(relativePath: string): Promise<WebAssembly.Module> {
  const wasmUrl = new URL(relativePath, globalThis.location.href);
  const response = await globalThis.fetch(wasmUrl);
  if (!response.ok) {
    throw new Error(`Failed to fetch Wasm binary (${response.status.toString()})`);
  }
  if (typeof WebAssembly.compileStreaming === "function") {
    try {
      return await WebAssembly.compileStreaming(response.clone());
    } catch {
      // Fallback when server omits application/wasm MIME type.
    }
  }
  const bytes = await response.arrayBuffer();
  return WebAssembly.compile(bytes);
}

function bindPresenterLifecycle(options: {
  readonly presenter: Worker;
  readonly viewportStage: HTMLElement;
  readonly hudShell: ExplorerHudShell;
  readonly module: WebAssembly.Module;
  readonly memory: WebAssembly.Memory | undefined;
  readonly fallbackReason: string | undefined;
}): void {
  const transport = createWorkerRenderTransport(options.presenter);
  let mounted = false;

  options.presenter.addEventListener("message", (event: MessageEvent<unknown>) => {
    if (isWorkerRenderStatus(event.data)) {
      options.hudShell.setRenderStatus(event.data);
      return;
    }
    if (isWebSpawnComputeWorkersMessage(event.data)) {
      if (options.memory) {
        spawnComputeWorkers(
          options.module,
          options.memory,
          event.data.startWorkerId,
          event.data.slabs,
        );
      }
      return;
    }
    if (mounted || !isWebHostReadyMessage(event.data)) {
      return;
    }
    mounted = true;
    const ready = event.data;
    if (options.memory && ready.coordinatorSlab) {
      spawnCoordinatorWorker(options.module, options.memory, ready.coordinatorSlab);
      spawnComputeWorkers(options.module, options.memory, 0, ready.computeSlabs);
    }
    const store = new AppStateStore(createInitialAppState(ready.init));
    options.hudShell.mountExplorer({
      store,
      transport,
      viewportStage: options.viewportStage,
      presets: ready.init.presets,
      maxPixels: ready.maxPixels,
      threadsNotice: options.fallbackReason,
    });
  });

  globalThis.addEventListener("pagehide", (event: PageTransitionEvent) => {
    if (event.persisted) {
      return;
    }
    const shutdown: WebWorkerShutdownMessage = { type: WEB_WORKER_SHUTDOWN };
    options.presenter.postMessage(shutdown);
  });
}

function spawnCoordinatorWorker(
  module: WebAssembly.Module,
  memory: WebAssembly.Memory,
  coordinatorSlab: WorkerMemorySlab,
): void {
  const coordinator = new Worker(new URL("workers/coordinator.ts", import.meta.url), {
    type: "module",
  });
  const coordinatorBoot: WebAuxBootMessage = {
    type: WEB_AUX_BOOT,
    module,
    memory,
    stackTop: coordinatorSlab.stackTop,
    tlsPtr: coordinatorSlab.tlsPtr,
    workerId: 0,
  };
  coordinator.postMessage(coordinatorBoot);
}

function spawnComputeWorkers(
  module: WebAssembly.Module,
  memory: WebAssembly.Memory,
  startWorkerId: number,
  computeSlabs: readonly WorkerMemorySlab[],
): void {
  for (let offset = 0; offset < computeSlabs.length; offset += 1) {
    const slab = computeSlabs[offset];
    if (!slab) continue;
    const worker = new Worker(new URL("workers/compute.ts", import.meta.url), {
      type: "module",
    });
    const computeBoot: WebAuxBootMessage = {
      type: WEB_AUX_BOOT,
      module,
      memory,
      stackTop: slab.stackTop,
      tlsPtr: slab.tlsPtr,
      workerId: startWorkerId + offset,
    };
    worker.postMessage(computeBoot);
  }
}

function isWebHostReadyMessage(data: unknown): data is WebHostReadyMessage {
  if (typeof data !== "object" || !data) {
    return false;
  }
  return "type" in data && data.type === WEB_HOST_READY;
}

function isWebSpawnComputeWorkersMessage(data: unknown): data is WebSpawnComputeWorkersMessage {
  if (typeof data !== "object" || !data) {
    return false;
  }
  return "type" in data && data.type === WEB_SPAWN_COMPUTE_WORKERS;
}
