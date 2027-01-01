import assert from "node:assert/strict";
import { after, before, describe, it } from "node:test";
import { MessageChannel } from "node:worker_threads";

import {
  CLIENT_RESIZE,
  CLIENT_THREAD_SETTINGS,
  CLIENT_TRANSFORM_VIEW,
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_MARIANI_SILVER,
  SERVER_INIT,
  type ServerInit,
} from "../../core_protocol/protocol_api.ts";
import {
  DEFAULT_OVERLAY_FADE_MS,
  OVERLAY_COLOR_MONOCHROME,
} from "../../core_protocol/transport_api.ts";
import {
  FRAME_PAN_X_WORD,
  FRAME_PAN_Y_WORD,
  FRAME_PASS_PROGRESS_OFFSET_WORDS,
  FRAME_POSE_OFFSET_WORDS,
  FRAME_SURFACE_EPOCH_WORD,
} from "../../core_worker/frame_api.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  WORKER_RENDER_STATUS,
  type WorkerRenderStatus,
} from "../../core_worker/worker_api.ts";
import {
  COMMAND_RING_READ_INDEX,
  COMMAND_RING_WRITE_INDEX,
  COOP_STEP_PUBLISHED_BIT,
  COOP_STEP_RUNNING_BIT,
  FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD,
  FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX,
  FRAME_SLOT_CONTROL_STATE_INDEX,
  FRAME_SLOT_EMPTY,
  FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD,
  FRAME_SLOT_READY,
  FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD,
  FRAME_SLOT_STRIDE_PIXELS_WORD,
  FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD,
} from "../runtime/wasm_abi_api.ts";
import {
  type PresenterOutgoingMessage,
  WEB_HOST_READY,
  WEB_MODE_SINGLE,
  WEB_MODE_THREADED,
  WEB_SPAWN_COMPUTE_WORKERS,
  WEB_WORKER_BOOT,
  WEB_WORKER_SHUTDOWN,
} from "../runtime/web_worker_api.ts";
import { WebPresenterSession } from "./presenter.ts";

interface RecordedPut {
  readonly dirtyX: number;
  readonly dirtyY: number;
  readonly dirtyWidth: number;
  readonly dirtyHeight: number;
  readonly pixel0: number;
}

class FakeContext2d {
  public readonly puts: RecordedPut[] = [];
  public readonly draws: FakeCanvas[] = [];
  public readonly transforms: (readonly [number, number, number, number, number, number])[] = [];
  public strokes = 0;
  public fills = 0;
  public globalAlpha = 1;
  public lineWidth = 1;
  public strokeStyle = "";
  public fillStyle = "";
  public font = "";
  public textBaseline = "";
  public imageSmoothingEnabled = true;
  public imageSmoothingQuality: ImageSmoothingQuality = "medium";

  public setTransform(...matrix: readonly [number, number, number, number, number, number]): void {
    this.transforms.push(matrix);
  }

  public drawImage(source: FakeCanvas): void {
    this.draws.push(source);
  }

  public createImageData(width: number, height: number): ImageData {
    return {
      data: new Uint8ClampedArray(width * height * 4),
      width,
      height,
    } as unknown as ImageData;
  }

  public putImageData(imageData: ImageData, ...coords: readonly number[]): void {
    const [, , dirtyX = 0, dirtyY = 0, dirtyWidth = 0, dirtyHeight = 0] = coords;
    this.puts.push({
      dirtyX,
      dirtyY,
      dirtyWidth,
      dirtyHeight,
      pixel0: new Uint32Array(imageData.data.buffer)[0] ?? 0,
    });
  }

  public clearRect(): void {}

  public save(): void {}

  public restore(): void {}

  public beginPath(): void {}

  public moveTo(): void {}

  public lineTo(): void {}

  public rect(): void {}

  public arc(): void {}

  public fillRect(): void {
    this.fills += 1;
  }

  public fillText(): void {}

  public fill(): void {
    this.fills += 1;
  }

  public stroke(): void {
    this.strokes += 1;
  }
}

class FakeCanvas {
  public readonly context = new FakeContext2d();
  public width: number;
  public height: number;

  constructor(width: number, height: number) {
    this.width = width;
    this.height = height;
  }

  public getContext(kind: string): FakeContext2d | undefined {
    return kind === "2d" ? this.context : undefined;
  }
}

const SAMPLE_SERVER_INIT: ServerInit = {
  type: SERVER_INIT,
  threads: { maxThreads: 8, threadCount: 6 },
  fractal: { fractal: FRACTAL_MANDELBROT },
  maxIterations: 1_000,
  strategy: RENDER_STRATEGY_MARIANI_SILVER,
  passMask: 0b111111,
  palette: [{ r: 0, g: 0, b: 0, steps: 16 }],
  presets: [],
};

function writeSlotFrame(
  memory: WebAssembly.Memory,
  offsets: {
    readonly controlPtr: number;
    readonly headerPtr: number;
    readonly tilesPtr: number;
    readonly pixelsPtr: number;
    readonly workersPtr?: number;
    readonly splitsPtr?: number;
    readonly completedPtr?: number;
  },
  frameSeq: number,
  color: number,
  {
    renderId = 1,
    acknowledgedSeq = 1,
    width = 4,
    height = 4,
  }: {
    readonly renderId?: number;
    readonly acknowledgedSeq?: number;
    readonly width?: number;
    readonly height?: number;
  } = {},
): void {
  const u32 = new Uint32Array(memory.buffer);
  const h = offsets.headerPtr >>> 2;
  const hasTelemetry =
    offsets.workersPtr !== undefined
    && offsets.splitsPtr !== undefined
    && offsets.completedPtr !== undefined;
  const telemetryCount = hasTelemetry ? 1 : 0;
  u32[h] = frameSeq;
  u32[h + 1] = renderId;
  u32[h + 2] = acknowledgedSeq;
  u32[h + 3] = 5;
  u32[h + 4] = 0b111111;
  u32[h + 5] = 0b111111;
  u32[h + 6] = width;
  u32[h + 7] = height;
  u32[h + 8] = telemetryCount;
  u32[h + 9] = telemetryCount;
  u32[h + 10] = telemetryCount;
  u32[h + 11] = 1;
  new DataView(memory.buffer, (h + FRAME_POSE_OFFSET_WORDS) * 4, 32).setFloat64(16, 1, true);
  u32.set([0xffff_ffff, 0x0000_ffff, 0, 0], h + FRAME_PASS_PROGRESS_OFFSET_WORDS);
  u32[h + FRAME_SURFACE_EPOCH_WORD] = 1;
  u32[h + FRAME_PAN_X_WORD] = 0;
  u32[h + FRAME_PAN_Y_WORD] = 0;
  u32[h + FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD] = offsets.pixelsPtr;
  u32[h + FRAME_SLOT_STRIDE_PIXELS_WORD] = width;
  if (hasTelemetry) {
    u32.set([((5 << 16) | 0) >>> 0, 1, 2, 2, 0, 0, width, height], offsets.workersPtr >>> 2);
    u32.set([((5 << 16) | 0) >>> 0, 0, 0, 2, height], offsets.splitsPtr >>> 2);
    u32.set([((5 << 16) | 1) >>> 0, 2, 0, 2, height], offsets.completedPtr >>> 2);
    u32[h + FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD] = offsets.workersPtr;
    u32[h + FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD] = offsets.splitsPtr;
    u32[h + FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD] = offsets.completedPtr;
  } else {
    u32[h + FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD] = 0;
    u32[h + FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD] = 0;
    u32[h + FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD] = 0;
  }
  const t = offsets.tilesPtr >>> 2;
  u32[t] = 0;
  u32[t + 1] = 0;
  u32[t + 2] = width;
  u32[t + 3] = height;
  const p = offsets.pixelsPtr >>> 2;
  u32.fill(color, p, p + width * height);
  Atomics.store(u32, (offsets.controlPtr >>> 2) + FRAME_SLOT_CONTROL_STATE_INDEX, FRAME_SLOT_READY);
}

void describe("WebPresenterSession", () => {
  const originalOffscreenCanvas = globalThis.OffscreenCanvas;

  before(() => {
    globalThis.OffscreenCanvas = FakeCanvas as unknown as typeof OffscreenCanvas;
  });

  after(() => {
    globalThis.OffscreenCanvas = originalOffscreenCanvas;
  });

  void it("boots threaded mode, blits shared-memory frames, records rAF ack, and shuts down cleanly", async () => {
    const memory = new WebAssembly.Memory({ initial: 2, maximum: 4, shared: true });
    const jsonBytes = new TextEncoder().encode(JSON.stringify(SAMPLE_SERVER_INIT));
    new Uint8Array(memory.buffer).set(jsonBytes, 1_024);

    const offsets = {
      controlPtr: 2_048,
      headerPtr: 2_112,
      tilesPtr: 2_304,
      workersPtr: 2_560,
      splitsPtr: 2_688,
      completedPtr: 2_816,
      pixelsPtr: 4_096,
      doorbellPtr: 2_000,
    };
    let shutdownCalls = 0;
    let nextAlloc = 8_192;
    const threadedExports: Record<string, WebAssembly.ExportValue> = {
      governedMaxPixels: () => 8_388_608,
      commandRingCapacity: () => 64,
      commandSlotMaxBytes: () => 256,
      initRuntime: () => 1,
      serverInitJsonPtr: () => 1_024,
      serverInitJsonLen: () => jsonBytes.byteLength,
      doorbellPtr: () => offsets.doorbellPtr,
      commandRingHeaderPtr: () => 64,
      commandRingLengthsPtr: () => 128,
      commandRingBytesPtr: () => 512,
      frameSlotControlPtr: () => offsets.controlPtr,
      frameSlotHeaderPtr: () => offsets.headerPtr,
      frameSlotTilesPtr: () => offsets.tilesPtr,
      allocAligned: (size: number) => {
        const ptr = nextAlloc;
        nextAlloc += size;
        return ptr;
      },
      runCoordinatorLoop: () => {},
      runWorkerLoop: () => {},
      requestShutdown: () => {
        shutdownCalls += 1;
      },
    };
    let primaryTlsInitPtr = 0;
    const tlsBaseGlobal = new WebAssembly.Global({ value: "i32", mutable: true }, 0);
    threadedExports["__wasm_init_tls"] = (ptr: number) => {
      primaryTlsInitPtr = ptr;
      tlsBaseGlobal.value = ptr;
    };
    threadedExports["__tls_size"] = new WebAssembly.Global({ value: "i32", mutable: false }, 64);
    threadedExports["__tls_align"] = new WebAssembly.Global({ value: "i32", mutable: false }, 16);
    threadedExports["__tls_base"] = tlsBaseGlobal;
    threadedExports["__stack_pointer"] = new WebAssembly.Global({ value: "i32", mutable: true }, 0);

    const originalInstantiate = WebAssembly.instantiate;
    WebAssembly.instantiate = (() =>
      Promise.resolve({ exports: threadedExports })) as unknown as typeof WebAssembly.instantiate;

    try {
      const posted: PresenterOutgoingMessage[] = [];
      const rafQueue: ((now: number) => void)[] = [];
      const fractalCanvas = new FakeCanvas(4, 4);
      const overlayCanvas = new FakeCanvas(4, 4);
      const session = new WebPresenterSession(
        message => {
          posted.push(message);
        },
        callback => {
          rafQueue.push(callback);
        },
      );

      session.handleMessage({
        type: WEB_WORKER_BOOT,
        mode: WEB_MODE_THREADED,
        module: {},
        memory,
        maxPages: 4_096,
        maxThreads: 8,
        fractalCanvas: fractalCanvas as unknown as OffscreenCanvas,
        overlayCanvas: overlayCanvas as unknown as OffscreenCanvas,
        pixelRatio: 1,
      });
      await new Promise(resolve => {
        setTimeout(resolve, 0);
      });

      assert.equal(posted.length, 1);
      assert.ok(primaryTlsInitPtr > 0);
      const ready = posted[0];
      assert.ok(ready);
      assert.equal(ready.type, WEB_HOST_READY);
      assert.equal(ready.maxPixels, 8_388_608);
      assert.ok(ready.coordinatorSlab);
      assert.equal(ready.computeSlabs.length, 6);

      // Lowering or re-requesting within the initial high-water mark spawns zero extra workers
      // while emitting a single active-render notification.
      session.handleMessage({
        type: WORKER_CLIENT_MESSAGE,
        command: { type: CLIENT_THREAD_SETTINGS, threadCount: 4 },
      });
      session.handleMessage({
        type: WORKER_CLIENT_MESSAGE,
        command: { type: CLIENT_THREAD_SETTINGS, threadCount: 6 },
      });
      assert.deepEqual(
        posted.filter(message => message.type === WEB_SPAWN_COMPUTE_WORKERS),
        [],
      );
      assert.deepEqual(
        posted
          .filter((message): message is WorkerRenderStatus => message.type === WORKER_RENDER_STATUS)
          .map(message => message.progress),
        [{ phase: "empty", active: true }],
      );

      // Raising above the high-water mark clamps to maxThreads and spawns only the delta slots.
      session.handleMessage({
        type: WORKER_CLIENT_MESSAGE,
        command: { type: CLIENT_THREAD_SETTINGS, threadCount: 12 },
      });
      const spawnMessages = posted.filter(message => message.type === WEB_SPAWN_COMPUTE_WORKERS);
      assert.equal(spawnMessages.length, 1);
      const spawn = spawnMessages[0];
      assert.ok(spawn);
      assert.equal(spawn.startWorkerId, 6);
      assert.equal(spawn.slabs.length, 2);

      // Further requests at maxThreads never double-spawn.
      session.handleMessage({
        type: WORKER_CLIENT_MESSAGE,
        command: { type: CLIENT_THREAD_SETTINGS, threadCount: 8 },
      });
      assert.equal(posted.filter(message => message.type === WEB_SPAWN_COMPUTE_WORKERS).length, 1);

      // Enable split indicator so threaded frame telemetry draws and fades on the overlay canvas.
      session.handleMessage({
        type: WORKER_INDICATOR_SETTINGS,
        highContrast: false,
        renderIndicator: false,
        cursorTrails: false,
        activeRegions: false,
        splitIndicator: true,
        completionIndicator: false,
        colorMode: OVERLAY_COLOR_MONOCHROME,
        fadeDurationMs: DEFAULT_OVERLAY_FADE_MS,
      });

      // Simulate a command followed by Coordinator publishing a stale-size 2x2 frame (dropped by
      // FramePresenter without overwriting status) and a matching-size stale ackSeq=0 frame,
      // verifying polling stays active and restarting stays true until ackSeq 5 arrives.
      session.handleMessage({
        type: WORKER_CLIENT_MESSAGE,
        command: { type: CLIENT_RESIZE, width: 4, height: 4 },
      });
      writeSlotFrame(memory, offsets, 5, 0xff00_00ff, {
        acknowledgedSeq: 0,
        width: 2,
        height: 2,
      });
      rafQueue.shift()?.(4);
      assert.equal(fractalCanvas.context.draws.length, 0);
      assert.equal(
        posted.filter(
          (message): message is WorkerRenderStatus => message.type === WORKER_RENDER_STATUS,
        ).length,
        1,
      );
      writeSlotFrame(memory, offsets, 6, 0xff00_0001, { renderId: 2, acknowledgedSeq: 0 });
      rafQueue.shift()?.(8);
      assert.equal(rafQueue.length, 1);

      // Simulate Coordinator consuming command seq 5 and publishing the final completed frame
      // (with zero telemetry so overlay fades expire cleanly on the next check).
      const u32 = new Uint32Array(memory.buffer);
      Atomics.store(u32, (64 >>> 2) + COMMAND_RING_READ_INDEX, 5);
      writeSlotFrame(
        memory,
        {
          controlPtr: offsets.controlPtr,
          headerPtr: offsets.headerPtr,
          tilesPtr: offsets.tilesPtr,
          pixelsPtr: offsets.pixelsPtr,
        },
        7,
        0xffaa_bbcc,
        { renderId: 3, acknowledgedSeq: 5 },
      );
      rafQueue.shift()?.(16);
      assert.ok(overlayCanvas.context.strokes > 0);
      assert.deepEqual(
        posted
          .filter((message): message is WorkerRenderStatus => message.type === WORKER_RENDER_STATUS)
          .map(message =>
            message.progress.phase === "progress"
              ? {
                  phase: message.progress.phase,
                  active: message.progress.active,
                  passProgress5: message.progress.passProgress[5],
                }
              : { phase: message.progress.phase },
          ),
        [
          { phase: "empty" },
          { phase: "restarting" },
          { phase: "progress", active: false, passProgress5: 255 },
        ],
      );
      // Advance past default 550 ms fade so OverlayRenderer stops requesting animation frames.
      rafQueue.shift()?.(1_000);

      assert.equal(rafQueue.length, 0);
      assert.equal(
        Atomics.load(u32, (offsets.controlPtr >>> 2) + FRAME_SLOT_CONTROL_STATE_INDEX),
        FRAME_SLOT_EMPTY,
      );
      assert.equal(
        Atomics.load(u32, (offsets.controlPtr >>> 2) + FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX),
        7,
      );
      assert.equal(fractalCanvas.context.draws.length, 2);
      assert.equal(fractalCanvas.context.draws[1]?.context.puts.at(-1)?.pixel0, 0xffaa_bbcc);

      // Leading-edge zoom-in dispatches immediately into the command ring (writeIndex 5 -> 6),
      // second same-frame zoom coalesces while paced, and covered #base reprojects at 0 ms on rAF.
      const ringWriteBefore = Atomics.load(u32, (64 >>> 2) + COMMAND_RING_WRITE_INDEX);
      fractalCanvas.context.transforms.length = 0;
      session.handleMessage({
        type: WORKER_CLIENT_MESSAGE,
        command: {
          type: CLIENT_TRANSFORM_VIEW,
          anchored: { anchorX: 1, anchorY: 1, logScale: 0.25 },
        },
      });
      assert.equal(Atomics.load(u32, (64 >>> 2) + COMMAND_RING_WRITE_INDEX), ringWriteBefore + 1);
      session.handleMessage({
        type: WORKER_CLIENT_MESSAGE,
        command: {
          type: CLIENT_TRANSFORM_VIEW,
          anchored: { anchorX: 1, anchorY: 1, logScale: 0.25 },
        },
      });
      assert.equal(Atomics.load(u32, (64 >>> 2) + COMMAND_RING_WRITE_INDEX), ringWriteBefore + 1);
      rafQueue.shift()?.(1_016);
      assert.ok(
        fractalCanvas.context.transforms.some(
          matrix =>
            Math.abs(matrix[0] - Math.exp(0.5)) < 1e-6
            && Math.abs(matrix[3] - Math.exp(0.5)) < 1e-6,
        ),
      );

      session.handleMessage({ type: WEB_WORKER_SHUTDOWN });
      assert.equal(shutdownCalls, 1);
    } finally {
      WebAssembly.instantiate = originalInstantiate;
    }
  });

  void it("drives single-threaded cooperative slices and flushes held frames via ackCooperativeFrame", async () => {
    const memory = new WebAssembly.Memory({ initial: 2, maximum: 4 });
    const singleInit: ServerInit = {
      ...SAMPLE_SERVER_INIT,
      threads: { maxThreads: 1, threadCount: 1 },
    };
    const jsonBytes = new TextEncoder().encode(JSON.stringify(singleInit));
    new Uint8Array(memory.buffer).set(jsonBytes, 1_024);

    const offsets = {
      controlPtr: 2_048,
      headerPtr: 2_112,
      tilesPtr: 2_304,
      pixelsPtr: 4_096,
    };
    let stepCalls = 0;
    const acknowledgedFrames: number[] = [];
    const originalInstantiate = WebAssembly.instantiate;
    WebAssembly.instantiate = (() =>
      Promise.resolve({
        exports: {
          governedMaxPixels: () => 8_388_608,
          commandRingCapacity: () => 64,
          commandSlotMaxBytes: () => 256,
          initRuntime: () => 1,
          serverInitJsonPtr: () => 1_024,
          serverInitJsonLen: () => jsonBytes.byteLength,
          doorbellPtr: () => 2_000,
          commandRingHeaderPtr: () => 64,
          commandRingLengthsPtr: () => 128,
          commandRingBytesPtr: () => 512,
          frameSlotControlPtr: () => offsets.controlPtr,
          frameSlotHeaderPtr: () => offsets.headerPtr,
          frameSlotTilesPtr: () => offsets.tilesPtr,
          stepCooperativeSlice: () => {
            stepCalls += 1;
            if (stepCalls === 1) {
              return COOP_STEP_RUNNING_BIT;
            }
            if (stepCalls === 2) {
              writeSlotFrame(memory, offsets, 1, 0xff11_1111);
              return COOP_STEP_PUBLISHED_BIT;
            }
            return 0;
          },
          ackCooperativeFrame: (seq: number) => {
            acknowledgedFrames.push(seq);
            if (seq === 1) {
              // Flush a held final frame on ack of frame 1.
              writeSlotFrame(memory, offsets, 2, 0xff22_2222);
              return 1;
            }
            return 0;
          },
          requestShutdown: () => {},
        },
      })) as unknown as typeof WebAssembly.instantiate;

    try {
      const posted: PresenterOutgoingMessage[] = [];
      const rafQueue: ((now: number) => void)[] = [];
      const fractalCanvas = new FakeCanvas(4, 4);
      const overlayCanvas = new FakeCanvas(4, 4);
      const session = new WebPresenterSession(
        message => {
          posted.push(message);
        },
        callback => {
          rafQueue.push(callback);
        },
        () => memory,
      );

      // Verify single-threaded boot metadata is structured-cloneable over Worker postMessage
      // (non-shared WebAssembly.Memory cannot be cloned and must stay inside the Presenter Worker).
      const singleClonePayload = {
        type: WEB_WORKER_BOOT,
        mode: WEB_MODE_SINGLE,
        pixelRatio: 1,
      };
      const channel = new MessageChannel();
      try {
        channel.port1.postMessage(singleClonePayload);
      } finally {
        channel.port1.close();
        channel.port2.close();
      }

      session.handleMessage({
        type: WEB_WORKER_BOOT,
        mode: WEB_MODE_SINGLE,
        module: {},
        fractalCanvas: fractalCanvas as unknown as OffscreenCanvas,
        overlayCanvas: overlayCanvas as unknown as OffscreenCanvas,
        pixelRatio: 1,
      });
      await new Promise(resolve => {
        setTimeout(resolve, 0);
      });

      const singleReady = posted[0];
      assert.ok(singleReady);
      assert.equal(singleReady.type, WEB_HOST_READY);
      assert.equal(singleReady.coordinatorSlab, undefined);
      assert.deepEqual(singleReady.computeSlabs, []);

      session.handleMessage({
        type: WORKER_CLIENT_MESSAGE,
        command: { type: CLIENT_RESIZE, width: 4, height: 4 },
      });

      // Tick 1: slice yields while still running without publishing a frame.
      rafQueue.shift()?.(8);
      assert.deepEqual(acknowledgedFrames, []);
      assert.deepEqual(
        posted
          .filter((message): message is WorkerRenderStatus => message.type === WORKER_RENDER_STATUS)
          .map(message => message.progress),
        [{ phase: "empty", active: true }],
      );

      // Tick 2: final slice publishes frame 1 (RUNNING_BIT === 0) while ackCooperativeFrame(1)
      // flushes held frame 2; syncing once after paint() avoids a spurious false -> true bounce.
      rafQueue.shift()?.(16);
      assert.deepEqual(acknowledgedFrames, [1]);
      assert.equal(fractalCanvas.context.draws[0]?.context.puts[0]?.pixel0, 0xff11_1111);
      assert.deepEqual(
        posted
          .filter((message): message is WorkerRenderStatus => message.type === WORKER_RENDER_STATUS)
          .map(message =>
            message.progress.phase === "progress"
              ? { phase: message.progress.phase, active: message.progress.active }
              : { phase: message.progress.phase },
          ),
        [{ phase: "empty" }, { phase: "progress", active: true }],
      );

      // Tick 3: consumes frame 2 flushed by ackCooperativeFrame(1), acknowledges frame 2, and goes idle.
      rafQueue.shift()?.(32);
      assert.deepEqual(acknowledgedFrames, [1, 2]);
      assert.equal(fractalCanvas.context.draws[1]?.context.puts.at(-1)?.pixel0, 0xff22_2222);
      assert.equal(rafQueue.length, 0);
      assert.deepEqual(
        posted
          .filter((message): message is WorkerRenderStatus => message.type === WORKER_RENDER_STATUS)
          .map(message =>
            message.progress.phase === "progress"
              ? { phase: message.progress.phase, active: message.progress.active }
              : { phase: message.progress.phase },
          ),
        [
          { phase: "empty" },
          { phase: "progress", active: true },
          { phase: "progress", active: false },
        ],
      );
    } finally {
      WebAssembly.instantiate = originalInstantiate;
    }
  });

  void it("aborts async boot cleanly when WEB_WORKER_SHUTDOWN arrives before instantiate resolves", async () => {
    const memory = new WebAssembly.Memory({ initial: 1, maximum: 2 });
    const deferred = Promise.withResolvers<unknown>();
    let initCalls = 0;
    const originalInstantiate = WebAssembly.instantiate;
    WebAssembly.instantiate = (() => deferred.promise) as unknown as typeof WebAssembly.instantiate;

    try {
      const posted: PresenterOutgoingMessage[] = [];
      const session = new WebPresenterSession(
        message => {
          posted.push(message);
        },
        undefined,
        () => memory,
      );
      session.handleMessage({
        type: WEB_WORKER_BOOT,
        mode: WEB_MODE_SINGLE,
        module: {},
        fractalCanvas: new FakeCanvas(1, 1) as unknown as OffscreenCanvas,
        overlayCanvas: new FakeCanvas(1, 1) as unknown as OffscreenCanvas,
        pixelRatio: 1,
      });
      session.handleMessage({ type: WEB_WORKER_SHUTDOWN });

      deferred.resolve({
        exports: {
          initRuntime: () => {
            initCalls += 1;
            return 1;
          },
        },
      });
      await new Promise(resolve => {
        setTimeout(resolve, 0);
      });

      assert.equal(initCalls, 0);
      assert.equal(posted.length, 0);
    } finally {
      WebAssembly.instantiate = originalInstantiate;
    }
  });
});
