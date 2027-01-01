import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  CLIENT_RESIZE,
  FRACTAL_MANDELBROT,
  RENDER_STRATEGY_SCANLINE,
  SERVER_INIT,
  type ServerInit,
  WEBSOCKET_CLOSE_SUPERSEDED,
} from "../../core_protocol/protocol_api.ts";
import {
  FRAME_HEADER_WORDS,
  FRAME_PASS_PROGRESS_OFFSET_WORDS,
  FRAME_POSE_OFFSET_WORDS,
  FRAME_SURFACE_EPOCH_WORD,
} from "../../core_worker/frame_api.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INIT,
  WORKER_RENDER_STATUS,
  type WorkerRenderStatus,
} from "../../core_worker/worker_api.ts";
import { type ClientWebSocket, FractalClientSession } from "./client.ts";
import {
  CONNECTION_DISCONNECTED,
  CONNECTION_RECONNECTING,
  CONNECTION_SUPERSEDED,
  SERVER_CONNECTION_STATUS,
  SERVER_WORKER_RECONNECT,
  SERVER_WORKER_VISIBILITY,
  type ServerWorkerOutgoingMessage,
} from "./client_api.ts";

class FakeContext2d {
  public createImageData(width: number, height: number): ImageData {
    return {
      data: new Uint8ClampedArray(width * height * 4),
      width,
      height,
    } as unknown as ImageData;
  }

  public putImageData(): void {}

  public clearRect(): void {}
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

class FakeSocket implements ClientWebSocket {
  public readonly url: string;
  public readonly sent: (string | ArrayBuffer)[] = [];
  readonly #messageListeners = new Set<(event: MessageEvent<unknown>) => void>();
  readonly #closeListeners = new Set<(event: CloseEvent) => void>();
  public binaryType = "";
  public readyState = 1;
  public closed = false;

  constructor(url: string) {
    this.url = url;
  }

  public addEventListener(
    type: "message",
    listener: (event: MessageEvent<unknown>) => void,
    options?: AddEventListenerOptions,
  ): void;
  public addEventListener(
    type: "close",
    listener: (event: CloseEvent) => void,
    options?: AddEventListenerOptions,
  ): void;
  public addEventListener(
    type: "message" | "close",
    listener: ((event: MessageEvent<unknown>) => void) | ((event: CloseEvent) => void),
    options?: AddEventListenerOptions,
  ): void {
    if (type === "message") {
      const fn = listener as (event: MessageEvent<unknown>) => void;
      this.#messageListeners.add(fn);
      options?.signal?.addEventListener("abort", () => {
        this.#messageListeners.delete(fn);
      });
      return;
    }
    const fn = listener as (event: CloseEvent) => void;
    this.#closeListeners.add(fn);
    options?.signal?.addEventListener("abort", () => {
      this.#closeListeners.delete(fn);
    });
  }

  public close(): void {
    this.closed = true;
    this.readyState = 3;
  }

  public send(data: string | ArrayBuffer): void {
    this.sent.push(data);
  }

  public emitText(text: string): void {
    for (const listener of this.#messageListeners) {
      listener({ data: text } as MessageEvent<unknown>);
    }
  }

  public emitBinary(buffer: ArrayBuffer): void {
    for (const listener of this.#messageListeners) {
      listener({ data: buffer } as MessageEvent<unknown>);
    }
  }

  public emitClose(code: number): void {
    this.readyState = 3;
    for (const listener of this.#closeListeners) {
      listener({ code } as CloseEvent);
    }
  }
}

const SAMPLE_INIT: ServerInit = {
  type: SERVER_INIT,
  threads: { maxThreads: 4, threadCount: 3 },
  fractal: { fractal: FRACTAL_MANDELBROT },
  maxIterations: 1_000,
  strategy: RENDER_STRATEGY_SCANLINE,
  passMask: 32,
  palette: [{ r: 0, g: 0, b: 0, steps: 16 }],
  presets: [],
};

interface ScheduledTimer {
  readonly id: number;
  readonly delayMs: number;
  readonly callback: () => void;
  canceled: boolean;
}

function tickRaf(rafQueue: ((now: number) => void)[], now: number): void {
  const callback = rafQueue.shift();
  assert.ok(callback);
  callback(now);
}

function createHarness() {
  const posted: ServerWorkerOutgoingMessage[] = [];
  const sockets: FakeSocket[] = [];
  const timers: ScheduledTimer[] = [];
  const rafQueue: ((now: number) => void)[] = [];
  let nextTimerId = 1;

  const session = new FractalClientSession({
    postMessage: message => {
      posted.push(message);
    },
    createWebSocket: url => {
      const socket = new FakeSocket(url);
      sockets.push(socket);
      return socket;
    },
    scheduleRaf: callback => {
      rafQueue.push(callback);
    },
    scheduleTimeout: (callback, delayMs) => {
      const id = nextTimerId;
      nextTimerId += 1;
      timers.push({ id, delayMs, callback, canceled: false });
      return id;
    },
    cancelTimeout: id => {
      const entry = timers.find(t => t.id === id);
      if (entry) {
        entry.canceled = true;
      }
    },
    buildSocketUrl: () => "ws://127.0.0.1:3000/ws/stream_fractal",
  });

  session.handleMessage({
    type: WORKER_INIT,
    fractalCanvas: new FakeCanvas(8, 8) as unknown as OffscreenCanvas,
    overlayCanvas: new FakeCanvas(8, 8) as unknown as OffscreenCanvas,
    pixelRatio: 1,
  });

  return { session, posted, sockets, timers, rafQueue };
}

void describe("FractalClientSession reconnect and preemption", () => {
  void it("stops auto-retry on close code 4000, reclaims on focus or hidden-to-visible, and replays cached CLIENT_RESIZE", () => {
    const { session, posted, sockets, timers } = createHarness();
    assert.equal(sockets.length, 1);
    const first = sockets[0];
    assert.ok(first);
    first.emitText(JSON.stringify(SAMPLE_INIT));
    assert.deepEqual(posted, [SAMPLE_INIT]);

    const resizeEnvelope = {
      seq: 1,
      command: { type: CLIENT_RESIZE, width: 8, height: 8 },
    } as const;
    session.handleMessage({ type: WORKER_CLIENT_MESSAGE, payload: resizeEnvelope });
    assert.equal(first.sent.length, 1);

    // Preemption (4000) while still visible must NOT schedule a retry timer (prevents dual-monitor loops).
    first.emitClose(WEBSOCKET_CLOSE_SUPERSEDED);
    assert.equal(timers.length, 0);
    assert.deepEqual(posted.at(-1), {
      type: SERVER_CONNECTION_STATUS,
      status: CONNECTION_SUPERSEDED,
    });

    // Non-forced reconnect or redundant visible event while already visible does not steal focus back.
    session.handleMessage({ type: SERVER_WORKER_RECONNECT, force: false });
    session.handleMessage({ type: SERVER_WORKER_VISIBILITY, visible: true });
    assert.equal(sockets.length, 1);

    // Explicit focus / manual click (force: true) opens a fresh socket and replays cached viewport
    // dimensions with seq 0 on ServerInit (matching FrameState::begin_session's baseline).
    session.handleMessage({ type: SERVER_WORKER_RECONNECT, force: true });
    assert.equal(sockets.length, 2);
    const second = sockets[1];
    assert.ok(second);
    second.emitText(JSON.stringify(SAMPLE_INIT));
    assert.deepEqual(second.sent, [
      JSON.stringify({ seq: 0, command: { type: CLIENT_RESIZE, width: 8, height: 8 } }),
    ]);

    // Tab hidden -> superseded -> tab visible reclaims automatically.
    session.handleMessage({ type: SERVER_WORKER_VISIBILITY, visible: false });
    second.emitClose(WEBSOCKET_CLOSE_SUPERSEDED);
    assert.equal(sockets.length, 2);
    session.handleMessage({ type: SERVER_WORKER_VISIBILITY, visible: true });
    assert.equal(sockets.length, 3);
  });

  void it("runs bounded visible-only exponential backoff on unexpected disconnects and pauses while hidden", () => {
    const { session, posted, sockets, timers } = createHarness();
    const first = sockets[0];
    assert.ok(first);
    first.emitText(JSON.stringify(SAMPLE_INIT));

    const expectedDelays = [500, 1_000, 2_000, 4_000, 8_000];
    for (const [i, expectedDelay] of expectedDelays.entries()) {
      const current = sockets[i];
      assert.ok(current);
      current.emitClose(1006);
      assert.deepEqual(posted.at(-1), {
        type: SERVER_CONNECTION_STATUS,
        status: CONNECTION_RECONNECTING,
      });
      const timer = timers.at(-1);
      assert.ok(timer);
      assert.equal(timer.delayMs, expectedDelay);
      timer.callback();
    }

    // 6th consecutive close exhausts MAX_AUTO_RETRIES and settles into CONNECTION_DISCONNECTED.
    const exhausted = sockets.at(-1);
    assert.ok(exhausted);
    exhausted.emitClose(1006);
    assert.deepEqual(posted.at(-1), {
      type: SERVER_CONNECTION_STATUS,
      status: CONNECTION_DISCONNECTED,
    });
    assert.equal(timers.length, expectedDelays.length);

    // Hiding the tab cancels pending backoff and returning visible retries immediately.
    session.handleMessage({ type: SERVER_WORKER_RECONNECT, force: true });
    const afterManual = sockets.at(-1);
    assert.ok(afterManual);
    afterManual.emitClose(1006);
    const pendingTimer = timers.at(-1);
    assert.ok(pendingTimer && !pendingTimer.canceled);

    session.handleMessage({ type: SERVER_WORKER_VISIBILITY, visible: false });
    assert.equal(pendingTimer.canceled, true);

    // Non-forced reconnect (e.g. window "online") while hidden must NOT reconnect or steal focus.
    const socketsBeforeOnline = sockets.length;
    session.handleMessage({ type: SERVER_WORKER_RECONNECT, force: false });
    assert.equal(sockets.length, socketsBeforeOnline);

    const socketsBeforeVisible = sockets.length;
    session.handleMessage({ type: SERVER_WORKER_VISIBILITY, visible: true });
    assert.equal(sockets.length, socketsBeforeVisible + 1);
  });

  void it("does not leak an un-flushed FrameAck from a closed socket onto a reconnected socket", () => {
    const { session, sockets, rafQueue } = createHarness();
    const first = sockets[0];
    assert.ok(first);
    first.emitText(JSON.stringify(SAMPLE_INIT));
    session.handleMessage({
      type: WORKER_CLIENT_MESSAGE,
      payload: { seq: 1, command: { type: CLIENT_RESIZE, width: 1, height: 1 } },
    });

    // Deliver binary frame seq=1 on socket 1 without firing rAF yet.
    const frameWords = new Uint32Array(FRAME_HEADER_WORDS + 5);
    frameWords.set([1, 1, 1, 5, 32, 32, 1, 1, 0, 0, 0, 1], 0);
    const poseView = new DataView(frameWords.buffer, FRAME_POSE_OFFSET_WORDS * 4, 32);
    poseView.setFloat64(0, 0, true);
    poseView.setFloat64(8, 0, true);
    poseView.setFloat64(16, 1, true);
    poseView.setFloat64(24, 0, true);
    frameWords.set([0, 255 << 8, 0, 0], FRAME_PASS_PROGRESS_OFFSET_WORDS);
    frameWords[FRAME_SURFACE_EPOCH_WORD] = 1;
    frameWords.set([0, 0, 1, 1, 0xff11_2233], FRAME_HEADER_WORDS);
    first.emitBinary(frameWords.buffer);

    // Close socket 1 and reconnect socket 2 before the queued rAF tick fires.
    first.emitClose(WEBSOCKET_CLOSE_SUPERSEDED);
    session.handleMessage({ type: SERVER_WORKER_RECONNECT, force: true });
    const second = sockets[1];
    assert.ok(second);
    second.emitText(JSON.stringify(SAMPLE_INIT));
    const sentBeforeRaf = second.sent.length;

    while (rafQueue.length > 0) {
      rafQueue.shift()?.(16);
    }
    assert.equal(second.sent.length, sentBeforeRaf);
  });

  void it("coalesces frame render status updates onto rAF across commands, progress, completion, and disconnect", () => {
    const { session, posted, sockets, rafQueue } = createHarness();
    const socket = sockets[0];
    assert.ok(socket);
    socket.emitText(JSON.stringify(SAMPLE_INIT));

    session.handleMessage({
      type: WORKER_CLIENT_MESSAGE,
      payload: { seq: 1, command: { type: CLIENT_RESIZE, width: 1, height: 1 } },
    });
    const statusMessages = (): readonly WorkerRenderStatus[] =>
      posted.filter(
        (message): message is WorkerRenderStatus => message.type === WORKER_RENDER_STATUS,
      );
    assert.equal(statusMessages().length, 1);
    const initialStatus = statusMessages()[0];
    assert.ok(initialStatus?.progress.phase === "empty");
    assert.equal(initialStatus.progress.active, true);
    assert.equal(initialStatus.viewport, undefined);

    // Sub-millisecond progressive bursts before rAF coalesce into a single rAF status post
    // (preventing main-thread DOM churn on fast coarse-pass transitions).
    const earlyFrame = new Uint32Array(FRAME_HEADER_WORDS + 5);
    earlyFrame.set([1, 1, 1, 4, 16, 48, 1, 1, 0, 0, 0, 1], 0);
    new DataView(earlyFrame.buffer, FRAME_POSE_OFFSET_WORDS * 4, 32).setFloat64(16, 1, true);
    earlyFrame.set([0, (64 << 8) | 255, 0, 0], FRAME_PASS_PROGRESS_OFFSET_WORDS);
    earlyFrame[FRAME_SURFACE_EPOCH_WORD] = 1;
    earlyFrame.set([0, 0, 1, 1, 0xff11_2233], FRAME_HEADER_WORDS);
    socket.emitBinary(earlyFrame.buffer);

    const partialFrame = new Uint32Array(FRAME_HEADER_WORDS + 5);
    partialFrame.set([2, 1, 1, 4, 16, 48, 1, 1, 0, 0, 0, 1], 0);
    new DataView(partialFrame.buffer, FRAME_POSE_OFFSET_WORDS * 4, 32).setFloat64(16, 1, true);
    partialFrame.set([0, (128 << 8) | 255, 0, 0], FRAME_PASS_PROGRESS_OFFSET_WORDS);
    partialFrame[FRAME_SURFACE_EPOCH_WORD] = 1;
    partialFrame.set([0, 0, 1, 1, 0xff11_2233], FRAME_HEADER_WORDS);
    socket.emitBinary(partialFrame.buffer);
    assert.equal(statusMessages().length, 1);

    tickRaf(rafQueue, 16);
    assert.equal(statusMessages().length, 2);
    const partialStatus = statusMessages()[1];
    assert.ok(partialStatus?.progress.phase === "progress");
    assert.equal(partialStatus.progress.active, true);
    assert.equal(partialStatus.progress.passProgress[5], 128);

    // Identical repeat frame on the next rAF is throttled.
    socket.emitBinary(partialFrame.buffer);
    tickRaf(rafQueue, 32);
    assert.equal(statusMessages().length, 2);

    // Interrupting mid-pass with a resize preserves live active progress without resetting to
    // phase="restarting", and any in-flight stale-size frame dropped by FramePresenter must not
    // overwrite the cached status dimensions.
    session.handleMessage({
      type: WORKER_CLIENT_MESSAGE,
      payload: { seq: 2, command: { type: CLIENT_RESIZE, width: 2, height: 2 } },
    });
    assert.equal(statusMessages().length, 2);

    const staleSizeFrame = new Uint32Array(FRAME_HEADER_WORDS + 5);
    staleSizeFrame.set([3, 1, 1, 5, 48, 48, 1, 1, 0, 0, 0, 1], 0);
    new DataView(staleSizeFrame.buffer, FRAME_POSE_OFFSET_WORDS * 4, 32).setFloat64(16, 2, true);
    staleSizeFrame.set([0, (255 << 8) | 255, 0, 0], FRAME_PASS_PROGRESS_OFFSET_WORDS);
    staleSizeFrame[FRAME_SURFACE_EPOCH_WORD] = 1;
    staleSizeFrame.set([0, 0, 1, 1, 0xff11_2233], FRAME_HEADER_WORDS);
    socket.emitBinary(staleSizeFrame.buffer);
    tickRaf(rafQueue, 48);
    assert.equal(statusMessages().length, 2);

    // Final completed frame matching seq=2 and size=2x2 clears render activity on rAF.
    const completeFrame = new Uint32Array(FRAME_HEADER_WORDS + 8);
    completeFrame.set([4, 2, 2, 5, 48, 48, 2, 2, 0, 0, 0, 1], 0);
    new DataView(completeFrame.buffer, FRAME_POSE_OFFSET_WORDS * 4, 32).setFloat64(16, 1, true);
    completeFrame.set([0, (255 << 8) | 255, 0, 0], FRAME_PASS_PROGRESS_OFFSET_WORDS);
    completeFrame[FRAME_SURFACE_EPOCH_WORD] = 2;
    completeFrame.set(
      [0, 0, 2, 2, 0xff11_2233, 0xff11_2233, 0xff11_2233, 0xff11_2233],
      FRAME_HEADER_WORDS,
    );
    socket.emitBinary(completeFrame.buffer);
    assert.equal(statusMessages().length, 2);
    tickRaf(rafQueue, 64);
    assert.equal(statusMessages().length, 3);
    const completeStatus = statusMessages()[2];
    assert.ok(completeStatus?.progress.phase === "progress");
    assert.equal(completeStatus.progress.active, false);
    assert.equal(completeStatus.progress.passProgress[5], 255);
    assert.equal(completeStatus.viewport?.width, 2);

    // Starting a new command from settled drops stale settled progress (phase="restarting"), and
    // disconnecting before a new frame arrives pauses the restarting state rather than resurrecting
    // the stale settled seq=2 header.
    session.handleMessage({
      type: WORKER_CLIENT_MESSAGE,
      payload: { seq: 3, command: { type: CLIENT_RESIZE, width: 3, height: 3 } },
    });
    const restartingStatus = statusMessages().at(-1);
    assert.ok(restartingStatus?.progress.phase === "restarting");
    assert.equal(restartingStatus.progress.active, true);
    socket.emitClose(WEBSOCKET_CLOSE_SUPERSEDED);
    const [lastStatus, lastConnection] = posted.slice(-2);
    assert.ok(
      lastStatus?.type === WORKER_RENDER_STATUS && lastStatus.progress.phase === "restarting",
    );
    assert.equal(lastStatus.progress.active, false);
    assert.equal(lastStatus.progress.enabledPasses, 48);
    assert.deepEqual(lastConnection, {
      type: SERVER_CONNECTION_STATUS,
      status: CONNECTION_SUPERSEDED,
    });
  });

  void it("keeps render active when a stale-size settled frame arrives after offline resize and reconnect", () => {
    const { session, posted, sockets } = createHarness();
    const first = sockets[0];
    assert.ok(first);
    first.emitText(JSON.stringify(SAMPLE_INIT));
    session.handleMessage({
      type: WORKER_CLIENT_MESSAGE,
      payload: { seq: 1, command: { type: CLIENT_RESIZE, width: 1, height: 1 } },
    });

    // Drop the socket, resize offline to 2x2, and reconnect (which replays CLIENT_RESIZE 2x2 seq=0).
    first.emitClose(WEBSOCKET_CLOSE_SUPERSEDED);
    session.handleMessage({
      type: WORKER_CLIENT_MESSAGE,
      payload: { seq: 2, command: { type: CLIENT_RESIZE, width: 2, height: 2 } },
    });
    session.handleMessage({ type: SERVER_WORKER_RECONNECT, force: true });
    const second = sockets[1];
    assert.ok(second);
    second.emitText(JSON.stringify(SAMPLE_INIT));

    const statusCountBeforeStale = posted.filter(
      (message): message is WorkerRenderStatus => message.type === WORKER_RENDER_STATUS,
    ).length;

    // A stale settled 1x1 frame with ackSeq=0 arriving before the replayed 2x2 resize finishes
    // must be discarded by FramePresenter without flipping renderActive to false/Idle.
    const staleReconnectFrame = new Uint32Array(FRAME_HEADER_WORDS + 5);
    staleReconnectFrame.set([1, 1, 0, 5, 48, 48, 1, 1, 0, 0, 0, 1], 0);
    new DataView(staleReconnectFrame.buffer, FRAME_POSE_OFFSET_WORDS * 4, 32).setFloat64(
      16,
      1,
      true,
    );
    staleReconnectFrame.set([0, (255 << 8) | 255, 0, 0], FRAME_PASS_PROGRESS_OFFSET_WORDS);
    staleReconnectFrame[FRAME_SURFACE_EPOCH_WORD] = 1;
    staleReconnectFrame.set([0, 0, 1, 1, 0xff11_2233], FRAME_HEADER_WORDS);
    second.emitBinary(staleReconnectFrame.buffer);

    const statusMessages = posted.filter(
      (message): message is WorkerRenderStatus => message.type === WORKER_RENDER_STATUS,
    );
    assert.equal(statusMessages.length, statusCountBeforeStale);
    const lastReconnectStatus = statusMessages.at(-1);
    assert.ok(lastReconnectStatus?.progress.phase === "empty");
    assert.equal(lastReconnectStatus.progress.active, true);
  });
});
