import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  ACTIVE_WORKER_WORDS,
  FRAME_PAN_X_WORD,
  FRAME_PAN_Y_WORD,
  FRAME_PASS_PROGRESS_OFFSET_WORDS,
  FRAME_POSE_OFFSET_WORDS,
  FRAME_SURFACE_EPOCH_WORD,
  OVERLAY_RECT_WORDS,
} from "../../core_worker/frame_api.ts";
import { type FramePresenter, type StridedFrameUpdate } from "../../core_worker/frame_presenter.ts";
import {
  FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD,
  FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX,
  FRAME_SLOT_CONTROL_STATE_INDEX,
  FRAME_SLOT_EMPTY,
  FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD,
  FRAME_SLOT_READY,
  FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD,
  FRAME_SLOT_STRIDE_PIXELS_WORD,
  FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD,
} from "./wasm_abi_api.ts";
import { WasmFrameSlot } from "./wasm_frame_slot.ts";
import { LinearMemoryViews } from "./wasm_memory.ts";

void describe("WasmFrameSlot", () => {
  void it("copies non-empty dynamic worker, split, and completed slices from shared linear memory", () => {
    const memory = new WebAssembly.Memory({ initial: 1, maximum: 2, shared: true });
    const views = new LinearMemoryViews(memory);
    const controlPtr = 64;
    const headerPtr = 128;
    const tilesPtr = 256;
    const workersPtr = 512;
    const splitsPtr = 640;
    const completedPtr = 768;
    const pixelsPtr = 1_024;

    const u32 = new Uint32Array(memory.buffer);
    const workerWords = [((5 << 16) | 2) >>> 0, 11, 3, 2, 0, 0, 4, 4];
    const splitWords = [((5 << 16) | 2) >>> 0, 0, 0, 2, 4];
    const completedWords = [((5 << 16) | 1) >>> 0, 2, 0, 2, 4];
    assert.equal(workerWords.length, ACTIVE_WORKER_WORDS);
    assert.equal(splitWords.length, OVERLAY_RECT_WORDS);
    assert.equal(completedWords.length, OVERLAY_RECT_WORDS);

    u32.set(workerWords, workersPtr >>> 2);
    u32.set(splitWords, splitsPtr >>> 2);
    u32.set(completedWords, completedPtr >>> 2);
    u32.set([0, 0, 4, 4], tilesPtr >>> 2);
    u32.fill(0xff11_2233, pixelsPtr >>> 2, (pixelsPtr >>> 2) + 16);

    const headerWord = headerPtr >>> 2;
    u32.set([9, 3, 4, 5, 0b11111, 0b111111, 4, 4, 1, 1, 1, 1], headerWord);
    const poseView = new DataView(memory.buffer, headerPtr + FRAME_POSE_OFFSET_WORDS * 4, 32);
    poseView.setFloat64(0, -0.5, true);
    poseView.setFloat64(8, 0.25, true);
    poseView.setFloat64(16, 0.0125, true);
    poseView.setFloat64(24, 0.5, true);
    u32.set([0xffff_ffff, (128 << 8) | 0xff, 0, 0], headerWord + FRAME_PASS_PROGRESS_OFFSET_WORDS);
    u32[headerWord + FRAME_SURFACE_EPOCH_WORD] = 2;
    u32[headerWord + FRAME_PAN_X_WORD] = -16 >>> 0;
    u32[headerWord + FRAME_PAN_Y_WORD] = 8 >>> 0;
    u32[headerWord + FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD] = pixelsPtr;
    u32[headerWord + FRAME_SLOT_STRIDE_PIXELS_WORD] = 4;
    u32[headerWord + FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD] = workersPtr;
    u32[headerWord + FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD] = splitsPtr;
    u32[headerWord + FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD] = completedPtr;
    Atomics.store(u32, (controlPtr >>> 2) + FRAME_SLOT_CONTROL_STATE_INDEX, FRAME_SLOT_READY);

    let doorbellCount = 0;
    const slot = new WasmFrameSlot(views, { controlPtr, headerPtr, tilesPtr }, () => {
      doorbellCount += 1;
    });

    const applied: StridedFrameUpdate[] = [];
    const fakePresenter = {
      applyStridedFrame: (input: StridedFrameUpdate): boolean => {
        applied.push(input);
        return true;
      },
    } as unknown as FramePresenter;

    const metadata = slot.consumeInto(fakePresenter);
    assert.deepEqual(metadata, {
      frameSeq: 9,
      renderId: 3,
      acknowledgedSeq: 4,
      passIndex: 5,
      completedPasses: 0b11111,
      enabledPasses: 0b111111,
      passProgress: [255, 255, 255, 255, 255, 128, 0, 0, 0, 0, 0, 0, 0],
      width: 4,
      height: 4,
      surfaceEpoch: 2,
      panX: -16,
      panY: 8,
      workerCount: 1,
      splitCount: 1,
      completedCount: 1,
      tileCount: 1,
      viewportPose: { centerX: -0.5, centerY: 0.25, scaleInv: 0.0125, rotation: 0.5 },
    });
    assert.equal(doorbellCount, 1);
    assert.equal(
      Atomics.load(u32, (controlPtr >>> 2) + FRAME_SLOT_CONTROL_STATE_INDEX),
      FRAME_SLOT_EMPTY,
    );
    assert.equal(applied.length, 1);
    const frame = applied[0];
    assert.ok(frame);
    assert.equal(frame.frameSeq, 9);
    assert.equal(frame.renderId, 3);
    assert.equal(frame.acknowledgedSeq, 4);
    assert.equal(frame.passIndex, 5);
    assert.equal(frame.completedPasses, 0b11111);
    assert.equal(frame.enabledPasses, 0b111111);
    assert.deepEqual(frame.viewportPose, {
      centerX: -0.5,
      centerY: 0.25,
      scaleInv: 0.0125,
      rotation: 0.5,
    });
    assert.equal(frame.surfaceEpoch, 2);
    assert.equal(frame.panX, -16);
    assert.equal(frame.panY, 8);
    assert.equal(frame.width, 4);
    assert.equal(frame.height, 4);
    assert.equal(frame.tileCount, 1);
    assert.deepEqual([...frame.workers], workerWords);
    assert.deepEqual([...frame.splits], splitWords);
    assert.deepEqual([...frame.completed], completedWords);

    // Copied telemetry slices must be detached from SharedArrayBuffer mutations after EMPTY.
    u32.fill(0, workersPtr >>> 2, (workersPtr >>> 2) + ACTIVE_WORKER_WORDS);
    assert.deepEqual([...frame.workers], workerWords);

    slot.acknowledge(9);
    assert.equal(Atomics.load(u32, (controlPtr >>> 2) + FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX), 9);
    assert.equal(doorbellCount, 2);

    // When FramePresenter rejects a stale-size frame, consumeInto returns undefined while still
    // releasing the slot back to EMPTY and notifying the doorbell.
    Atomics.store(u32, (controlPtr >>> 2) + FRAME_SLOT_CONTROL_STATE_INDEX, FRAME_SLOT_READY);
    const rejectingPresenter = {
      applyStridedFrame: (): boolean => false,
    } as unknown as FramePresenter;
    assert.equal(slot.consumeInto(rejectingPresenter), undefined);
    assert.equal(
      Atomics.load(u32, (controlPtr >>> 2) + FRAME_SLOT_CONTROL_STATE_INDEX),
      FRAME_SLOT_EMPTY,
    );
    assert.equal(doorbellCount, 3);
  });

  void it("rejects out-of-bounds dynamic telemetry offsets and restores EMPTY state on failure", () => {
    const memory = new WebAssembly.Memory({ initial: 1, maximum: 1, shared: true });
    const views = new LinearMemoryViews(memory);
    const controlPtr = 64;
    const headerPtr = 128;
    const tilesPtr = 256;
    const u32 = new Uint32Array(memory.buffer);
    const headerWord = headerPtr >>> 2;
    u32.set([1, 1, 1, 5, 32, 32, 4, 4, 1, 0, 0, 0], headerWord);
    new DataView(memory.buffer, headerPtr + FRAME_POSE_OFFSET_WORDS * 4, 32).setFloat64(
      16,
      1,
      true,
    );
    u32.set([0, 255 << 8, 0, 0], headerWord + FRAME_PASS_PROGRESS_OFFSET_WORDS);
    u32[headerWord + FRAME_SURFACE_EPOCH_WORD] = 1;
    u32[headerWord + FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD] = 1_024;
    u32[headerWord + FRAME_SLOT_STRIDE_PIXELS_WORD] = 4;
    // Out-of-bounds byte offset past the 64 KiB single page.
    u32[headerWord + FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD] = memory.buffer.byteLength;
    Atomics.store(u32, (controlPtr >>> 2) + FRAME_SLOT_CONTROL_STATE_INDEX, FRAME_SLOT_READY);

    let doorbellCount = 0;
    const slot = new WasmFrameSlot(views, { controlPtr, headerPtr, tilesPtr }, () => {
      doorbellCount += 1;
    });
    const fakePresenter = {
      applyStridedFrame: (): boolean => true,
    } as unknown as FramePresenter;

    assert.throws(() => slot.consumeInto(fakePresenter), /telemetry slice offset exceeds/u);
    assert.equal(
      Atomics.load(u32, (controlPtr >>> 2) + FRAME_SLOT_CONTROL_STATE_INDEX),
      FRAME_SLOT_EMPTY,
    );
    assert.equal(doorbellCount, 1);
  });
});
