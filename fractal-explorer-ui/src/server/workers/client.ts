import { assert } from "../../core_protocol/assert.ts";
import {
  CLIENT_COLOR_SETTINGS,
  CLIENT_FRACTAL_SETTINGS,
  CLIENT_RENDER_SETTINGS,
  CLIENT_RESET_VIEW,
  CLIENT_RESIZE,
  CLIENT_SET_VIEW,
  CLIENT_TRANSFORM_VIEW,
  type ClientEnvelope,
  type ClientMessage,
  type ServerInit,
  WEBSOCKET_CLOSE_SUPERSEDED,
} from "../../core_protocol/protocol_api.ts";
import { hasReachedSeq } from "../../core_protocol/render_transport.ts";
import { type DecodedFrame, decodeFrame, encodeFrameAck } from "../../core_worker/frame_decoder.ts";
import { PresentationPipeline } from "../../core_worker/presentation_pipeline.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  WORKER_INIT,
  WORKER_OVERLAY_RESIZE,
} from "../../core_worker/worker_api.ts";
import { parseServerMessage, readWorkerMessage } from "../../core_worker/worker_transport.ts";
import {
  CONNECTION_DISCONNECTED,
  CONNECTION_RECONNECTING,
  CONNECTION_SUPERSEDED,
  SERVER_CONNECTION_STATUS,
  SERVER_WORKER_RECONNECT,
  SERVER_WORKER_VISIBILITY,
  type ServerConnectionState,
  type ServerWorkerIncomingMessage,
  type ServerWorkerOutgoingMessage,
  type ServerWorkerReconnect,
  type ServerWorkerVisibility,
} from "./client_api.ts";

interface ViewportDimensions {
  readonly width: number;
  readonly height: number;
}

const RECONNECT_BASE_DELAY_MS = 500;
const RECONNECT_MAX_DELAY_MS = 8_000;
const MAX_AUTO_RETRIES = 5;
// Matches `FrameAckGate`'s `MAX_IN_FLIGHT_FRAMES = 2` so pre-barrier fast-ACKs stay strictly O(1).
const MAX_PRE_EPOCH_FAST_ACKS = 2;

export interface ClientWebSocket {
  binaryType: string;
  readonly readyState: number;
  addEventListener(
    type: "message",
    listener: (event: MessageEvent<unknown>) => void,
    options?: AddEventListenerOptions,
  ): void;
  addEventListener(
    type: "close",
    listener: (event: CloseEvent) => void,
    options?: AddEventListenerOptions,
  ): void;
  close(): void;
  send(data: string | ArrayBuffer): void;
}

export interface FractalClientDeps {
  readonly postMessage: (message: ServerWorkerOutgoingMessage) => void;
  readonly createWebSocket: (url: string) => ClientWebSocket;
  readonly scheduleRaf: (callback: (now: number) => void) => void;
  readonly scheduleTimeout: (callback: () => void, delayMs: number) => number;
  readonly cancelTimeout: (id: number) => void;
  readonly buildSocketUrl: () => string;
  readonly now?: () => number;
}

export class FractalClientSession {
  readonly #deps: FractalClientDeps;
  readonly #now: () => number;

  readonly #renderFrame = (now: number): void => {
    this.#onAnimationFrame(now);
  };

  readonly #heldPreEpochFrames: DecodedFrame[] = [];
  #pipeline: PresentationPipeline | undefined = undefined;
  #socket: ClientWebSocket | undefined = undefined;
  #socketAbort: AbortController | undefined = undefined;
  #pendingAckSocket: ClientWebSocket | undefined = undefined;
  #minLiveEpochSeq: number | undefined = undefined;
  #lastViewportSize: ViewportDimensions | undefined = undefined;
  #retryTimer: number | undefined = undefined;
  #rafScheduled = false;
  #renderActive = false;
  #visible = true;
  #superseded = false;
  #retryAttempt = 0;
  #preEpochFastAcksRemaining = 0;

  constructor(deps: FractalClientDeps) {
    this.#deps = deps;
    this.#now = deps.now ?? ((): number => globalThis.performance.now());
  }

  public handleEvent(event: MessageEvent<unknown>): void {
    this.#handleWorkerMessage(event);
  }

  public handleMessage(message: ServerWorkerIncomingMessage): void {
    switch (message.type) {
      case WORKER_INIT: {
        this.#init(message.fractalCanvas, message.overlayCanvas, message.pixelRatio);
        break;
      }
      case WORKER_OVERLAY_RESIZE: {
        assert(this.#pipeline, "OVERLAY_RESIZE called before initialization");
        if (this.#pipeline.resizeOverlay(message.width, message.height, message.pixelRatio)) {
          this.#ensureRaf();
        }
        break;
      }
      case WORKER_INDICATOR_SETTINGS: {
        assert(this.#pipeline, "INDICATOR_SETTINGS called before initialization");
        this.#pipeline.setIndicators(message);
        this.#ensureRaf();
        break;
      }
      case WORKER_CLIENT_MESSAGE: {
        this.#handleClientCommand(message.command);
        break;
      }
      case SERVER_WORKER_RECONNECT: {
        this.#handleReconnectRequest(message.force);
        break;
      }
      case SERVER_WORKER_VISIBILITY: {
        this.#handleVisibilityChange(message.visible);
        break;
      }
    }
  }

  #handleWorkerMessage(event: MessageEvent<unknown>): void {
    const control = parseControlMessage(event.data);
    if (control) {
      this.handleMessage(control);
      return;
    }
    this.handleMessage(readWorkerMessage(event));
  }

  #init(fractalCanvas: OffscreenCanvas, overlayCanvas: OffscreenCanvas, pixelRatio: number): void {
    this.#clearRetryTimer();
    this.#teardownSocket();
    this.#pipeline = new PresentationPipeline({
      fractalCanvas,
      overlayCanvas,
      pixelRatio,
      onFramePainted: (frameSeq: number): void => {
        this.#sendFrameAck(frameSeq);
      },
    });
    this.#lastViewportSize = undefined;
    this.#renderActive = false;
    this.#superseded = false;
    this.#retryAttempt = 0;
    this.#connect();
  }

  #handleClientCommand(command: ClientMessage): void {
    const pipeline = this.#pipeline;
    assert(pipeline, "CLIENT_MESSAGE called before initialization");
    if (command.type === CLIENT_RESIZE) {
      this.#lastViewportSize = { width: command.width, height: command.height };
    }
    if (this.#socket?.readyState !== WebSocket.OPEN) {
      if (command.type === CLIENT_RESIZE && pipeline.resizeFractal(command.width, command.height)) {
        this.#ensureRaf();
      }
      return;
    }
    const result = pipeline.submitCommand(command, this.#now());
    if (result.envelopes.length > 0) {
      const barrierMode = command.type === CLIENT_TRANSFORM_VIEW ? "arm-if-idle" : "overwrite";
      this.#sendClientEnvelopes(result.envelopes, barrierMode);
    }
    if (result.needsRaf) {
      this.#ensureRaf();
    }
  }

  #handleVisibilityChange(visible: boolean): void {
    const wasHidden = !this.#visible;
    this.#visible = visible;
    if (!visible) {
      this.#clearRetryTimer();
      return;
    }
    this.#handleReconnectRequest(wasHidden);
  }

  #handleReconnectRequest(force: boolean): void {
    if (!this.#pipeline || this.#socket) {
      return;
    }
    if (!force && (this.#superseded || !this.#visible)) {
      return;
    }
    this.#superseded = false;
    this.#retryAttempt = 0;
    this.#clearRetryTimer();
    this.#postStatus(CONNECTION_RECONNECTING);
    this.#connect();
  }

  #connect(): void {
    if (this.#socket || !this.#pipeline) {
      return;
    }
    this.#clearRetryTimer();
    const socketAbort = new AbortController();
    this.#socketAbort = socketAbort;

    const webSocket = this.#deps.createWebSocket(this.#deps.buildSocketUrl());
    webSocket.binaryType = "arraybuffer";
    webSocket.addEventListener(
      "message",
      event => {
        this.#handleSocketMessage(webSocket, event);
      },
      { signal: socketAbort.signal },
    );
    webSocket.addEventListener(
      "close",
      event => {
        this.#handleSocketClose(webSocket, event);
      },
      { signal: socketAbort.signal },
    );
    this.#socket = webSocket;
  }

  #handleSocketMessage(socket: ClientWebSocket, event: MessageEvent<unknown>): void {
    if (socket !== this.#socket) {
      return;
    }
    if (typeof event.data === "string") {
      this.#handleServerInit(parseServerMessage(event.data));
      return;
    }
    if (!(event.data instanceof ArrayBuffer)) {
      throw new TypeError("Expected binary ArrayBuffer frame on WebSocket");
    }
    assert(this.#pipeline, "handleSocketMessage called before initialization");
    const frame = decodeFrame(event.data);
    if (this.#tryHoldPreEpochFrame(socket, frame)) {
      return;
    }
    this.#pendingAckSocket = socket;
    this.#pipeline.queueDecodedFrame(frame);
    this.#ensureRaf();
  }

  #tryHoldPreEpochFrame(socket: ClientWebSocket, frame: DecodedFrame): boolean {
    if (this.#minLiveEpochSeq === undefined) {
      return false;
    }
    if (hasReachedSeq(frame.acknowledgedSeq, this.#minLiveEpochSeq)) {
      this.#minLiveEpochSeq = undefined;
      this.#preEpochFastAcksRemaining = 0;
      this.#flushMatchingHeldFrames(frame.surfaceEpoch);
      return false;
    }
    if (this.#preEpochFastAcksRemaining <= 0) {
      // Budget exhausted: flush any matching held frames in FIFO order and fall through to
      // normal rAF-paced backpressure so FrameAckGate stays deadlock-free and memory stays O(1).
      this.#flushMatchingHeldFrames(frame.surfaceEpoch);
      return false;
    }
    this.#preEpochFastAcksRemaining -= 1;
    // Release FrameAckGate immediately (bounded to <= 2 fast-ACKs per barrier) while holding
    // the decoded frame unapplied until the server confirms whether surfaceEpoch changed.
    if (socket.readyState === WebSocket.OPEN) {
      socket.send(encodeFrameAck(frame.frameSeq));
    }
    this.#holdPreEpochFrame(frame);
    return true;
  }

  #holdPreEpochFrame(frame: DecodedFrame): void {
    const firstHeld = this.#heldPreEpochFrames[0];
    if (firstHeld !== undefined && firstHeld.surfaceEpoch !== frame.surfaceEpoch) {
      this.#heldPreEpochFrames.length = 0;
    }
    this.#heldPreEpochFrames.push(frame);
  }

  #flushMatchingHeldFrames(liveSurfaceEpoch: number): void {
    const pipeline = this.#pipeline;
    if (pipeline !== undefined && this.#heldPreEpochFrames[0]?.surfaceEpoch === liveSurfaceEpoch) {
      for (const held of this.#heldPreEpochFrames) {
        pipeline.queueDecodedFrame(held);
      }
    }
    this.#heldPreEpochFrames.length = 0;
  }

  #handleServerInit(message: ServerInit): void {
    this.#superseded = false;
    this.#retryAttempt = 0;
    this.#minLiveEpochSeq = undefined;
    this.#preEpochFastAcksRemaining = 0;
    this.#heldPreEpochFrames.length = 0;
    this.#pipeline?.resetSession();
    this.#clearRetryTimer();
    this.#deps.postMessage(message);
    // On reconnect, immediately replay cached viewport dimensions with seq 0 (aligning with
    // FrameState::begin_session's acknowledged_seq = 0 baseline) without a main-thread round-trip.
    if (this.#lastViewportSize) {
      const replay: ClientEnvelope = {
        seq: 0,
        command: {
          type: CLIENT_RESIZE,
          width: this.#lastViewportSize.width,
          height: this.#lastViewportSize.height,
        },
      };
      this.#sendClientEnvelopes([replay], "overwrite");
    }
  }

  #handleSocketClose(socket: ClientWebSocket, event: CloseEvent): void {
    if (socket !== this.#socket) {
      return;
    }
    assert(this.#pipeline, "handleSocketClose called before initialization");
    this.#teardownSocket();
    this.#pipeline.resetForDisconnect();
    this.#renderActive = false;
    this.#syncRenderStatus();
    this.#ensureRaf();

    if (event.code === WEBSOCKET_CLOSE_SUPERSEDED) {
      this.#superseded = true;
      this.#retryAttempt = 0;
      this.#clearRetryTimer();
      this.#postStatus(CONNECTION_SUPERSEDED);
      return;
    }

    this.#superseded = false;
    if (this.#retryAttempt >= MAX_AUTO_RETRIES) {
      this.#postStatus(CONNECTION_DISCONNECTED);
      return;
    }
    if (!this.#visible) {
      this.#postStatus(CONNECTION_DISCONNECTED);
      return;
    }

    const delayMs = Math.min(
      RECONNECT_MAX_DELAY_MS,
      RECONNECT_BASE_DELAY_MS * 2 ** this.#retryAttempt,
    );
    this.#retryAttempt += 1;
    this.#postStatus(CONNECTION_RECONNECTING);
    this.#retryTimer = this.#deps.scheduleTimeout(() => {
      this.#retryTimer = undefined;
      if (this.#visible && !this.#socket && !this.#superseded) {
        this.#connect();
      }
    }, delayMs);
  }

  #teardownSocket(): void {
    this.#socketAbort?.abort();
    this.#socketAbort = undefined;
    this.#pendingAckSocket = undefined;
    this.#minLiveEpochSeq = undefined;
    this.#preEpochFastAcksRemaining = 0;
    this.#heldPreEpochFrames.length = 0;
    const active = this.#socket;
    this.#socket = undefined;
    active?.close();
  }

  #clearRetryTimer(): void {
    if (this.#retryTimer !== undefined) {
      this.#deps.cancelTimeout(this.#retryTimer);
      this.#retryTimer = undefined;
    }
  }

  #postStatus(status: ServerConnectionState): void {
    const message: ServerWorkerOutgoingMessage = { type: SERVER_CONNECTION_STATUS, status };
    this.#deps.postMessage(message);
  }

  #onAnimationFrame(now: number): void {
    this.#rafScheduled = false;
    const pipeline = this.#pipeline;
    if (!pipeline) {
      return;
    }
    const ingestion = pipeline.flushDecodedFrames();
    if (ingestion.applied) {
      this.#renderActive = !ingestion.settled;
    }
    if (this.#socket?.readyState === WebSocket.OPEN) {
      const coalesced = pipeline.flushTransformForRaf(now);
      if (coalesced !== undefined) {
        this.#recordEpochBarrier(coalesced, "arm-if-idle");
        this.#socket.send(JSON.stringify(coalesced));
        this.#renderActive = true;
      }
    }
    const keepAnimating = pipeline.paint(now);
    this.#syncRenderStatus();
    if (keepAnimating || pipeline.hasPendingTransform) {
      this.#ensureRaf();
    }
  }

  #ensureRaf(): void {
    if (this.#rafScheduled) {
      return;
    }
    this.#rafScheduled = true;
    this.#deps.scheduleRaf(this.#renderFrame);
  }

  #sendFrameAck(frameSeq: number): void {
    const socket = this.#socket;
    if (socket && socket === this.#pendingAckSocket && socket.readyState === WebSocket.OPEN) {
      this.#pendingAckSocket = undefined;
      socket.send(encodeFrameAck(frameSeq));
    }
  }

  #sendClientEnvelopes(
    envelopes: readonly ClientEnvelope[],
    barrierMode: "overwrite" | "arm-if-idle",
  ): void {
    const socket = this.#socket;
    if (socket?.readyState !== WebSocket.OPEN || envelopes.length === 0) {
      return;
    }
    for (const envelope of envelopes) {
      this.#recordEpochBarrier(envelope, barrierMode);
      socket.send(JSON.stringify(envelope));
    }
    this.#renderActive = true;
    this.#syncRenderStatus();
  }

  #recordEpochBarrier(envelope: ClientEnvelope, mode: "overwrite" | "arm-if-idle"): void {
    if (envelope.seq === 0 || !startsNewSurfaceEpoch(envelope.command)) {
      return;
    }
    if (this.#minLiveEpochSeq === undefined) {
      this.#minLiveEpochSeq = envelope.seq;
      this.#preEpochFastAcksRemaining = MAX_PRE_EPOCH_FAST_ACKS;
      return;
    }
    if (mode === "overwrite") {
      this.#minLiveEpochSeq = envelope.seq;
    }
  }

  #syncRenderStatus(): void {
    const next = this.#pipeline?.nextStatusUpdate(this.#renderActive);
    if (next) {
      this.#deps.postMessage(next);
    }
  }
}

function startsNewSurfaceEpoch(command: ClientMessage): boolean {
  return (
    command.type === CLIENT_SET_VIEW
    || command.type === CLIENT_RESET_VIEW
    || command.type === CLIENT_RESIZE
    || command.type === CLIENT_FRACTAL_SETTINGS
    || command.type === CLIENT_RENDER_SETTINGS
    || command.type === CLIENT_COLOR_SETTINGS
  );
}

function parseControlMessage(
  data: unknown,
): ServerWorkerReconnect | ServerWorkerVisibility | undefined {
  if (typeof data !== "object" || !data || !("type" in data)) {
    return undefined;
  }
  if (data.type === SERVER_WORKER_RECONNECT) {
    const force = readBooleanField(data, "force");
    return force === undefined ? undefined : { type: SERVER_WORKER_RECONNECT, force };
  }
  if (data.type === SERVER_WORKER_VISIBILITY) {
    const visible = readBooleanField(data, "visible");
    return visible === undefined ? undefined : { type: SERVER_WORKER_VISIBILITY, visible };
  }
  return undefined;
}

function readBooleanField(record: object, key: string): boolean | undefined {
  const value: unknown = Reflect.get(record, key);
  return typeof value === "boolean" ? value : undefined;
}

function isDedicatedWorkerScope(
  scope: typeof globalThis,
): scope is DedicatedWorkerGlobalScope & typeof globalThis {
  return "postMessage" in scope && !("window" in scope) && !("skipWaiting" in scope);
}

if (isDedicatedWorkerScope(globalThis)) {
  const scope = globalThis;
  const session = new FractalClientSession({
    postMessage: message => {
      scope.postMessage(message);
    },
    createWebSocket: url => new WebSocket(url),
    scheduleRaf: callback => {
      scope.requestAnimationFrame(callback);
    },
    scheduleTimeout: (callback, delayMs) => scope.setTimeout(callback, delayMs),
    cancelTimeout: id => {
      scope.clearTimeout(id);
    },
    buildSocketUrl: () => {
      const websocketScheme = scope.location.protocol === "https:" ? "wss" : "ws";
      return `${websocketScheme}://${scope.location.host}/ws/stream_fractal`;
    },
  });
  scope.addEventListener("message", (event: MessageEvent<unknown>) => {
    session.handleEvent(event);
  });
}
