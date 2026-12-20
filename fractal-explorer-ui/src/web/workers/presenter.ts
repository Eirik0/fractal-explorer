import { assert } from "../../core_protocol/assert.ts";
import { CLIENT_RESIZE, type ClientEnvelope } from "../../core_protocol/protocol_api.ts";
import {
  ACTIVE_WORKER_WORDS,
  OVERLAY_RECT_WORDS,
  TILE_HEADER_WORDS,
} from "../../core_worker/frame_api.ts";
import { EMPTY_WORDS } from "../../core_worker/frame_decoder.ts";
import { FramePresenter } from "../../core_worker/frame_presenter.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  WORKER_OVERLAY_RESIZE,
} from "../../core_worker/worker_api.ts";
import {
  COOP_STEP_PUBLISHED_BIT,
  COOP_STEP_RUNNING_BIT,
  FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD,
  FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX,
  FRAME_SLOT_CONTROL_STATE_INDEX,
  FRAME_SLOT_EMPTY,
  FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD,
  FRAME_SLOT_READY,
  FRAME_SLOT_READING,
  FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD,
  FRAME_SLOT_STRIDE_PIXELS_WORD,
  FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD,
} from "../runtime/wasm_abi_api.ts";
import {
  LinearMemoryViews,
  WasmCommandRing,
  type WasmCommonExports,
  type WasmMemoryFactory,
  type WasmSingleExports,
  type WasmThreadedExports,
  allocateWorkerSlab,
  extractSingleExports,
  extractThreadedExports,
  initPrimaryWorkerTls,
  negotiateWasmMemory,
  readServerInitJson,
} from "../runtime/wasm_memory.ts";
import {
  COOP_SLICE_BUDGET_MICROS,
  type PresenterIncomingMessage,
  WEB_HOST_READY,
  WEB_MODE_THREADED,
  WEB_WORKER_BOOT,
  WEB_WORKER_SHUTDOWN,
  type WebHostReadyMessage,
  type WebWorkerBootMessage,
  type WorkerMemorySlab,
} from "../runtime/web_worker_api.ts";

interface FrameSlotPointers {
  readonly controlWord: number;
  readonly headerWord: number;
  readonly tilesWord: number;
}

interface PresenterRuntime {
  readonly presenter: FramePresenter;
  readonly views: LinearMemoryViews;
  readonly commandRing: WasmCommandRing;
  readonly commonExports: WasmCommonExports;
  readonly singleExports: WasmSingleExports | undefined;
  readonly slotPointers: FrameSlotPointers;
  readonly isThreaded: boolean;
}

interface BoundWasmExports {
  readonly commonExports: WasmCommonExports;
  readonly singleExports: WasmSingleExports | undefined;
  readonly threadedExports: WasmThreadedExports | undefined;
}

interface BootContext {
  readonly memory: WebAssembly.Memory;
  readonly maxPages: number;
  readonly maxThreads: number;
  readonly isThreaded: boolean;
}

export class WebPresenterSession {
  readonly #postMessage: (message: WebHostReadyMessage) => void;
  readonly #scheduleRaf: (callback: (now: number) => void) => void;
  readonly #createSingleMemory: WasmMemoryFactory | undefined;
  readonly #pendingCommands: ClientEnvelope[] = [];

  readonly #tickHandler = (now: number): void => {
    this.#onAnimationFrame(now);
  };

  #runtime: PresenterRuntime | undefined = undefined;
  #rafScheduled = false;
  #renderActive = false;
  #lastSubmittedSeq = 0;
  #shutdown = false;

  constructor(
    postMessage: (message: WebHostReadyMessage) => void,
    scheduleRaf: (callback: (now: number) => void) => void = cb => {
      globalThis.requestAnimationFrame(cb);
    },
    createSingleMemory?: WasmMemoryFactory,
  ) {
    this.#postMessage = postMessage;
    this.#scheduleRaf = scheduleRaf;
    this.#createSingleMemory = createSingleMemory;
  }

  public handleMessage(message: PresenterIncomingMessage): void {
    switch (message.type) {
      case WEB_WORKER_BOOT: {
        void this.#boot(message);
        break;
      }
      case WEB_WORKER_SHUTDOWN: {
        this.#shutdown = true;
        this.#renderActive = false;
        this.#runtime?.commonExports.requestShutdown();
        break;
      }
      case WORKER_OVERLAY_RESIZE: {
        assert(this.#runtime, "OVERLAY_RESIZE called before initialization");
        if (
          this.#runtime.presenter.resizeOverlay(message.width, message.height, message.pixelRatio)
        ) {
          this.#ensureRaf();
        }
        break;
      }
      case WORKER_INDICATOR_SETTINGS: {
        assert(this.#runtime, "INDICATOR_SETTINGS called before initialization");
        this.#runtime.presenter.setIndicators(message);
        this.#ensureRaf();
        break;
      }
      case WORKER_CLIENT_MESSAGE: {
        assert(this.#runtime, "CLIENT_MESSAGE called before initialization");
        this.#handleClientEnvelope(this.#runtime, message.payload);
        break;
      }
    }
  }

  async #boot(message: WebWorkerBootMessage): Promise<void> {
    const bootContext = this.#resolveBootContext(message);
    const imports: WebAssembly.Imports = bootContext.isThreaded
      ? { env: { memory: bootContext.memory } }
      : {
          env: {
            memory: bootContext.memory,
            nowMicros: (): number => globalThis.performance.now() * 1_000,
          },
        };
    const instance = await WebAssembly.instantiate(message.module, imports);
    if (this.#shutdown) {
      return;
    }
    const bound = bindWasmExports(instance.exports, bootContext.isThreaded);
    this.#initializeRuntime(message, bound, bootContext);
  }

  #resolveBootContext(message: WebWorkerBootMessage): BootContext {
    if (message.mode === WEB_MODE_THREADED) {
      return {
        memory: message.memory,
        maxPages: message.maxPages,
        maxThreads: message.maxThreads,
        isThreaded: true,
      };
    }
    const negotiated = negotiateWasmMemory(false, this.#createSingleMemory);
    return {
      memory: negotiated.memory,
      maxPages: negotiated.maxPages,
      maxThreads: 1,
      isThreaded: false,
    };
  }

  #initializeRuntime(
    message: WebWorkerBootMessage,
    bound: BoundWasmExports,
    boot: BootContext,
  ): void {
    const { commonExports, singleExports, threadedExports } = bound;
    if (threadedExports) {
      initPrimaryWorkerTls(threadedExports);
    }
    const initialized = commonExports.initRuntime(boot.maxThreads, boot.maxPages);
    assert(initialized === 1, "Wasm initRuntime failed");

    const views = new LinearMemoryViews(boot.memory);
    const commandRing = new WasmCommandRing(views, {
      headerPtr: commonExports.commandRingHeaderPtr(),
      lengthsPtr: commonExports.commandRingLengthsPtr(),
      bytesPtr: commonExports.commandRingBytesPtr(),
      doorbellPtr: commonExports.doorbellPtr(),
      capacity: commonExports.commandRingCapacity(),
      slotMaxBytes: commonExports.commandSlotMaxBytes(),
      shared: boot.isThreaded,
    });
    const slotPointers: FrameSlotPointers = {
      controlWord: commonExports.frameSlotControlPtr() >>> 2,
      headerWord: commonExports.frameSlotHeaderPtr() >>> 2,
      tilesWord: commonExports.frameSlotTilesPtr() >>> 2,
    };

    const serverInit = readServerInitJson(views, commonExports);
    const maxPixels = commonExports.governedMaxPixels(boot.maxPages);
    const coordinatorSlab = threadedExports ? allocateWorkerSlab(threadedExports) : undefined;
    const computeSlabs: WorkerMemorySlab[] = [];
    if (threadedExports) {
      for (let idx = 0; idx < serverInit.threads.maxThreads; idx += 1) {
        computeSlabs.push(allocateWorkerSlab(threadedExports));
      }
    }

    const presenter = new FramePresenter({
      fractalCanvas: message.fractalCanvas,
      overlayCanvas: message.overlayCanvas,
      pixelRatio: message.pixelRatio,
      onFramePainted: frameSeq => {
        this.#acknowledgeFrame(frameSeq);
      },
    });
    this.#runtime = {
      presenter,
      views,
      commandRing,
      commonExports,
      singleExports,
      slotPointers,
      isThreaded: boot.isThreaded,
    };

    const ready: WebHostReadyMessage = {
      type: WEB_HOST_READY,
      init: serverInit,
      maxPixels,
      coordinatorSlab,
      computeSlabs,
    };
    this.#postMessage(ready);
  }

  #handleClientEnvelope(runtime: PresenterRuntime, envelope: ClientEnvelope): void {
    if (this.#shutdown) {
      return;
    }
    if (envelope.command.type === CLIENT_RESIZE) {
      runtime.presenter.resizeFractal(envelope.command.width, envelope.command.height);
    }
    this.#lastSubmittedSeq = envelope.seq;
    this.#pendingCommands.push(envelope);
    this.#flushCommandQueue(runtime);
    this.#renderActive = true;
    this.#ensureRaf();
  }

  #onAnimationFrame(now: number): void {
    this.#rafScheduled = false;
    const runtime = this.#runtime;
    if (this.#shutdown || !runtime) {
      return;
    }
    this.#flushCommandQueue(runtime);

    if (runtime.isThreaded) {
      this.#consumeSharedFrameSlot(runtime);
    } else {
      this.#stepCooperative(runtime);
    }

    const keepAnimating = runtime.presenter.paint(now);

    if (this.#shouldKeepPolling(runtime, keepAnimating)) {
      this.#ensureRaf();
    }
  }

  #flushCommandQueue(runtime: PresenterRuntime): void {
    while (this.#pendingCommands.length > 0) {
      const next = this.#pendingCommands[0];
      if (!next || !runtime.commandRing.tryEnqueue(next)) {
        break;
      }
      this.#pendingCommands.shift();
    }
  }

  #stepCooperative(runtime: PresenterRuntime): void {
    const single = runtime.singleExports;
    assert(single, "Single-threaded runtime must bind cooperative exports");
    // Consume any frame flushed earlier by ackCooperativeFrame before running more compute.
    this.#consumeSharedFrameSlot(runtime);
    const outcome = single.stepCooperativeSlice(COOP_SLICE_BUDGET_MICROS);
    if ((outcome & COOP_STEP_PUBLISHED_BIT) !== 0) {
      this.#consumeSharedFrameSlot(runtime);
    }
    this.#renderActive =
      (outcome & COOP_STEP_RUNNING_BIT) !== 0 || this.#pendingCommands.length > 0;
  }

  #consumeSharedFrameSlot(runtime: PresenterRuntime): void {
    const { views, slotPointers, commandRing } = runtime;
    const control = views.u32();
    const stateIndex = slotPointers.controlWord + FRAME_SLOT_CONTROL_STATE_INDEX;
    if (
      Atomics.compareExchange(control, stateIndex, FRAME_SLOT_READY, FRAME_SLOT_READING)
      !== FRAME_SLOT_READY
    ) {
      return;
    }
    try {
      this.#blitActiveSlot(runtime);
    } finally {
      Atomics.store(views.u32(), stateIndex, FRAME_SLOT_EMPTY);
      commandRing.notifyDoorbell();
    }
  }

  #blitActiveSlot(runtime: PresenterRuntime): void {
    const { views, slotPointers, presenter, commandRing, isThreaded } = runtime;
    const u32 = views.u32();
    const h = slotPointers.headerWord;
    const frameSeq = readWord(u32, h);
    const renderId = readWord(u32, h + 1);
    const acknowledgedSeq = readWord(u32, h + 2);
    const completedPasses = readWord(u32, h + 4);
    const enabledPasses = readWord(u32, h + 5);
    const width = readWord(u32, h + 6);
    const height = readWord(u32, h + 7);
    const workerCount = readWord(u32, h + 8);
    const splitCount = readWord(u32, h + 9);
    const completedCount = readWord(u32, h + 10);
    const tileCount = readWord(u32, h + 11);
    const pixelsByteOffset = readWord(u32, h + FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD);
    const stridePixels = readWord(u32, h + FRAME_SLOT_STRIDE_PIXELS_WORD);
    const workersByteOffset = readWord(u32, h + FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD);
    const splitsByteOffset = readWord(u32, h + FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD);
    const completedByteOffset = readWord(u32, h + FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD);

    const workers = copyOptionalSlice(
      u32,
      workersByteOffset >>> 2,
      workerCount * ACTIVE_WORKER_WORDS,
    );
    const splits = copyOptionalSlice(u32, splitsByteOffset >>> 2, splitCount * OVERLAY_RECT_WORDS);
    const completed = copyOptionalSlice(
      u32,
      completedByteOffset >>> 2,
      completedCount * OVERLAY_RECT_WORDS,
    );
    const tiles = u32.subarray(
      slotPointers.tilesWord,
      slotPointers.tilesWord + tileCount * TILE_HEADER_WORDS,
    );

    presenter.applyStridedFrame({
      frameSeq,
      renderId,
      width,
      height,
      pixels: u32,
      pixelsWordOffset: pixelsByteOffset >>> 2,
      stridePixels,
      tiles,
      tileCount,
      workers,
      splits,
      completed,
    });

    if (isThreaded) {
      this.#renderActive =
        acknowledgedSeq !== this.#lastSubmittedSeq
        || completedPasses !== enabledPasses
        || this.#pendingCommands.length > 0
        || commandRing.hasPending();
    }
  }

  #acknowledgeFrame(frameSeq: number): void {
    const runtime = this.#runtime;
    assert(runtime, "acknowledgeFrame called before initialization");
    if (runtime.isThreaded) {
      Atomics.store(
        runtime.views.u32(),
        runtime.slotPointers.controlWord + FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX,
        frameSeq,
      );
      runtime.commandRing.notifyDoorbell();
      return;
    }
    const single = runtime.singleExports;
    assert(single, "Single-threaded runtime must bind cooperative exports");
    if (single.ackCooperativeFrame(frameSeq) === 1) {
      this.#renderActive = true;
    }
  }

  #shouldKeepPolling(runtime: PresenterRuntime, keepAnimating: boolean): boolean {
    return (
      keepAnimating
      || this.#pendingCommands.length > 0
      || this.#renderActive
      || (runtime.isThreaded && runtime.commandRing.hasPending())
    );
  }

  #ensureRaf(): void {
    if (this.#rafScheduled || this.#shutdown) {
      return;
    }
    this.#rafScheduled = true;
    this.#scheduleRaf(this.#tickHandler);
  }
}

function bindWasmExports(exports: WebAssembly.Exports, isThreaded: boolean): BoundWasmExports {
  if (isThreaded) {
    const threaded = extractThreadedExports(exports);
    return { commonExports: threaded, singleExports: undefined, threadedExports: threaded };
  }
  const single = extractSingleExports(exports);
  return { commonExports: single, singleExports: single, threadedExports: undefined };
}

function readWord(words: Uint32Array, index: number): number {
  const value = words[index];
  assert(value !== undefined, "Shared frame slot word index out of bounds");
  return value;
}

function copyOptionalSlice(words: Uint32Array, start: number, count: number): Uint32Array {
  if (count === 0) {
    return EMPTY_WORDS;
  }
  assert(
    start > 0 && start + count <= words.length,
    "SharedFrameSlot telemetry slice offset exceeds linear memory",
  );
  return words.slice(start, start + count);
}

function isPresenterMessage(data: unknown): data is PresenterIncomingMessage {
  if (typeof data !== "object" || !data || !("type" in data) || typeof data.type !== "number") {
    return false;
  }
  return (
    data.type === WEB_WORKER_BOOT
    || data.type === WEB_WORKER_SHUTDOWN
    || data.type === WORKER_OVERLAY_RESIZE
    || data.type === WORKER_INDICATOR_SETTINGS
    || data.type === WORKER_CLIENT_MESSAGE
  );
}

function isDedicatedWorkerScope(
  scope: typeof globalThis,
): scope is DedicatedWorkerGlobalScope & typeof globalThis {
  return "postMessage" in scope && !("window" in scope) && !("skipWaiting" in scope);
}

if (isDedicatedWorkerScope(globalThis)) {
  const scope = globalThis;
  const session = new WebPresenterSession(message => {
    scope.postMessage(message);
  });
  scope.addEventListener("message", (event: MessageEvent<unknown>) => {
    if (isPresenterMessage(event.data)) {
      session.handleMessage(event.data);
    }
  });
}
