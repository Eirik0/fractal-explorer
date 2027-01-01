import {
  CLIENT_RESIZE,
  type ClientEnvelope,
  type ClientMessage,
} from "../core_protocol/protocol_api.ts";
import { type IndicatorSettings } from "../core_protocol/transport_api.ts";
import { WorkerCommandGate } from "./compositor/command_gate.ts";
import {
  type DecodedFrame,
  type DecodedFrameHeader,
  type FrameStatusHeader,
  isFrameSettled,
} from "./frame_decoder.ts";
import { FramePresenter, type FramePresenterOptions } from "./frame_presenter.ts";
import { WorkerRenderStatusTracker } from "./render_status_tracker.ts";
import { type WorkerRenderStatus } from "./worker_api.ts";

type AcceptedFrameHeader = FrameStatusHeader & { readonly renderId: number };

export interface PipelineCommandResult {
  readonly envelopes: readonly ClientEnvelope[];
  readonly needsRaf: boolean;
}

export interface FrameIngestionResult {
  readonly applied: boolean;
  readonly settled: boolean;
}

/**
 * Shared transport-agnostic worker presentation pipeline owning `WorkerCommandGate`,
 * `FramePresenter`, and `WorkerRenderStatusTracker` so desktop WebSocket and Wasm worker shells
 * execute identical single-owner `seq`, causal `rAF` frame ingestion, and status semantics.
 */
export class PresentationPipeline {
  readonly #commandGate = new WorkerCommandGate();
  readonly #statusTracker = new WorkerRenderStatusTracker();
  readonly #presenter: FramePresenter;
  readonly #pendingDecodedFrames: DecodedFrame[] = [];

  constructor(options: FramePresenterOptions) {
    this.#presenter = new FramePresenter(options);
  }

  public get hasPendingTransform(): boolean {
    return this.#commandGate.hasPendingTransform;
  }

  public submitCommand(command: ClientMessage, nowMs?: number): PipelineCommandResult {
    const resized =
      command.type === CLIENT_RESIZE ? this.resizeFractal(command.width, command.height) : false;
    const result = this.#commandGate.enqueue(command, nowMs);
    if (result.contentTransition !== undefined) {
      this.#presenter.markContentTransition(
        result.contentTransition.minSeq,
        result.contentTransition.kind,
      );
    }
    const targetPoseDirty = this.#presenter.setTargetPose(this.#commandGate.targetPose());
    return {
      envelopes: result.envelopes,
      needsRaf:
        resized
        || targetPoseDirty
        || result.contentTransition !== undefined
        || this.#commandGate.hasPendingTransform,
    };
  }

  public flushTransformForRaf(now: number): ClientEnvelope | undefined {
    return this.#commandGate.flushForRaf(now);
  }

  public queueDecodedFrame(frame: DecodedFrame): void {
    this.#pendingDecodedFrames.push(frame);
  }

  public flushDecodedFrames(): FrameIngestionResult {
    if (this.#pendingDecodedFrames.length === 0) {
      return { applied: false, settled: false };
    }
    const startIndex = findLatestCompletedEpochStart(this.#pendingDecodedFrames);
    let applied = false;
    let settled = false;
    for (let index = startIndex; index < this.#pendingDecodedFrames.length; index += 1) {
      const frame = this.#pendingDecodedFrames[index];
      if (frame !== undefined && this.#presenter.applyFrame(frame)) {
        const ingestion = this.#recordAcceptedHeader(frame);
        applied = ingestion.applied;
        settled = ingestion.settled;
      }
    }
    this.#pendingDecodedFrames.length = 0;
    return { applied, settled };
  }

  public consumeStridedFrame(
    consume: (presenter: FramePresenter) => DecodedFrameHeader | undefined,
  ): FrameIngestionResult {
    const header = consume(this.#presenter);
    if (header === undefined) {
      return { applied: false, settled: false };
    }
    return this.#recordAcceptedHeader(header);
  }

  public paint(now: number): boolean {
    return this.#presenter.paint(now);
  }

  public nextStatusUpdate(renderActive: boolean): WorkerRenderStatus | undefined {
    return this.#statusTracker.nextUpdate(renderActive, this.#commandGate.lastSeq);
  }

  public resizeFractal(width: number, height: number): boolean {
    const resized = this.#presenter.resizeFractal(width, height);
    if (resized) {
      const latestSkipped = this.#pendingDecodedFrames.at(-1);
      if (latestSkipped !== undefined) {
        this.#presenter.acknowledgeSkippedFrame(latestSkipped.frameSeq);
      }
      this.#pendingDecodedFrames.length = 0;
    }
    return resized;
  }

  public resizeOverlay(width: number, height: number, pixelRatio: number): boolean {
    return this.#presenter.resizeOverlay(width, height, pixelRatio);
  }

  public setIndicators(indicators: IndicatorSettings): void {
    this.#presenter.setIndicators(indicators);
  }

  public resetSession(): void {
    this.#pendingDecodedFrames.length = 0;
    this.#commandGate.resetSession();
    this.#presenter.resetSession();
    this.#statusTracker.clearHeader();
  }

  public resetForDisconnect(): void {
    this.#pendingDecodedFrames.length = 0;
    this.#commandGate.resetSession();
    this.#presenter.resetForDisconnect();
  }

  #recordAcceptedHeader(header: AcceptedFrameHeader): FrameIngestionResult {
    this.#commandGate.recordAuthoritativeFrame(
      header.acknowledgedSeq,
      header.viewportPose,
      {
        width: header.width,
        height: header.height,
      },
      {
        pass0Completed: header.completedPasses !== 0,
      },
    );
    this.#presenter.setTargetPose(this.#commandGate.targetPose());
    this.#statusTracker.recordHeader(header);
    return {
      applied: true,
      settled:
        isFrameSettled(header, this.#commandGate.lastSeq) && !this.#commandGate.hasPendingTransform,
    };
  }
}

function findLatestCompletedEpochStart(frames: readonly DecodedFrame[]): number {
  const latest = frames.at(-1);
  if (latest === undefined || latest.completedPasses === 0) {
    return 0;
  }
  const latestEpoch = latest.surfaceEpoch;
  let start = frames.length - 1;
  while (start > 0 && frames[start - 1]?.surfaceEpoch === latestEpoch) {
    start -= 1;
  }
  return start;
}
