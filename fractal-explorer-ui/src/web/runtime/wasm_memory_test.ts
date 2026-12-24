import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { CLIENT_RESET_VIEW } from "../../core_protocol/protocol_api.ts";
import { FRAME_HEADER_WORDS } from "../../core_worker/frame_api.ts";
import {
  COMMAND_RING_HEADER_WORDS,
  COMMAND_RING_INVALID_COUNT_INDEX,
  COMMAND_RING_READ_INDEX,
  COMMAND_RING_WRITE_INDEX,
  COOP_STEP_IDLE,
  COOP_STEP_PUBLISHED_BIT,
  COOP_STEP_PUBLISHED_RUNNING,
  COOP_STEP_RUNNING_BIT,
  FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD,
  FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX,
  FRAME_SLOT_CONTROL_SENT_SEQ_INDEX,
  FRAME_SLOT_CONTROL_STATE_INDEX,
  FRAME_SLOT_CONTROL_WORDS,
  FRAME_SLOT_HEADER_WORDS,
  FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD,
  FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD,
  FRAME_SLOT_STRIDE_PIXELS_WORD,
  FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD,
  WASM_INITIAL_MEMORY_BYTES,
  WASM_MAX_MEMORY_BYTES,
  WASM_PAGE_BYTES,
  WASM_STACK_BYTES,
} from "./wasm_abi_api.ts";
import {
  LinearMemoryViews,
  MEMORY_MAX_PAGES_LADDER,
  WasmCommandRing,
  allocateWorkerSlab,
  extractSingleExports,
  extractThreadedExports,
  initPrimaryWorkerTls,
  initSecondaryWorkerTls,
  negotiateWasmMemory,
} from "./wasm_memory.ts";

void describe("wasm_memory", () => {
  void it("negotiates WebAssembly.Memory down the 2 GiB -> 1 GiB -> 512 MiB -> 256 MiB ladder", () => {
    const attempted: number[] = [];
    const result = negotiateWasmMemory(true, descriptor => {
      assert.equal(descriptor.initial, WASM_INITIAL_MEMORY_BYTES / WASM_PAGE_BYTES);
      assert.equal(descriptor.shared, true);
      const maxPages = descriptor.maximum ?? 0;
      attempted.push(maxPages);
      if (maxPages > 4_096) {
        throw new RangeError("OOM");
      }
      return new WebAssembly.Memory({ initial: 1, maximum: 2 });
    });

    assert.deepEqual(attempted, [...MEMORY_MAX_PAGES_LADDER]);
    assert.equal(result.maxPages, 4_096);
    assert.equal(result.shared, true);

    assert.throws(() => {
      negotiateWasmMemory(false, () => {
        throw new RangeError("always OOM");
      });
    }, /Failed to allocate WebAssembly\.Memory/u);
  });

  void it("refreshes u8/u32/i32 typed-array views transparently after memory.grow", () => {
    const memory = new WebAssembly.Memory({ initial: 1, maximum: 4 });
    const views = new LinearMemoryViews(memory);
    const beforeU32 = views.u32();
    const beforeI32 = views.i32();
    beforeU32[0] = 0x1234_5678;
    beforeI32[1] = -42;

    memory.grow(1);

    const afterU32 = views.u32();
    const afterI32 = views.i32();
    assert.notEqual(afterU32.buffer, beforeU32.buffer);
    assert.equal(afterU32.byteLength, 2 * WASM_PAGE_BYTES);
    assert.equal(afterU32[0], 0x1234_5678);
    assert.equal(afterI32[1], -42);
  });

  void it("enqueues commands with u32 wraparound, capacity back-pressure, and doorbell bumps", () => {
    const memory = new WebAssembly.Memory({ initial: 1, maximum: 2, shared: true });
    const views = new LinearMemoryViews(memory);
    const headerPtr = 64;
    const lengthsPtr = 128;
    const bytesPtr = 512;
    const doorbellPtr = 32;
    const ring = new WasmCommandRing(views, {
      headerPtr,
      lengthsPtr,
      bytesPtr,
      doorbellPtr,
      capacity: 4,
      slotMaxBytes: 128,
      shared: true,
    });

    // Seed write/read indices right across the u32::MAX -> 0 wraparound boundary.
    const headerWord = headerPtr >>> 2;
    const u32 = views.u32();
    u32[headerWord + COMMAND_RING_WRITE_INDEX] = 0xffff_fffe;
    u32[headerWord + COMMAND_RING_READ_INDEX] = 0xffff_fffe;
    assert.equal(ring.hasPending(), false);

    for (let seq = 1; seq <= 4; seq += 1) {
      assert.equal(ring.tryEnqueue({ seq, command: { type: CLIENT_RESET_VIEW } }), true);
    }
    assert.equal(ring.hasPending(), true);
    // 5th command hits capacity == 4 back-pressure.
    assert.equal(ring.tryEnqueue({ seq: 5, command: { type: CLIENT_RESET_VIEW } }), false);
    assert.equal(u32[headerWord + COMMAND_RING_WRITE_INDEX], 2);
    assert.equal(views.i32()[doorbellPtr >>> 2], 4);

    // Advance consumer by 1 slot and confirm the 5th command succeeds at slot 2.
    u32[headerWord + COMMAND_RING_READ_INDEX] = 0xffff_ffff;
    assert.equal(ring.tryEnqueue({ seq: 5, command: { type: CLIENT_RESET_VIEW } }), true);
    const slot2Len = u32[(lengthsPtr >>> 2) + 2] ?? 0;
    const decoded = new TextDecoder().decode(
      views.u8().slice(bytesPtr + 2 * 128, bytesPtr + 2 * 128 + slot2Len),
    );
    assert.equal(decoded, JSON.stringify({ seq: 5, command: { type: CLIENT_RESET_VIEW } }));
  });

  void it("narrows threaded/single exports strictly and initializes stack pointer before TLS", () => {
    const events: string[] = [];
    const stackPointer = new WebAssembly.Global({ value: "i32", mutable: true }, 0);
    const tlsSize = new WebAssembly.Global({ value: "i32", mutable: false }, 128);
    const tlsAlign = new WebAssembly.Global({ value: "i32", mutable: false }, 16);
    const tlsBase = new WebAssembly.Global({ value: "i32", mutable: true }, 0);
    let nextAlloc = 4_096;

    const common: Record<string, WebAssembly.ExportValue> = {
      governedMaxPixels: () => 8_388_608,
      commandRingCapacity: () => 64,
      commandSlotMaxBytes: () => 16_384,
      initRuntime: () => 1,
      serverInitJsonPtr: () => 0,
      serverInitJsonLen: () => 0,
      doorbellPtr: () => 0,
      commandRingHeaderPtr: () => 0,
      commandRingLengthsPtr: () => 0,
      commandRingBytesPtr: () => 0,
      frameSlotControlPtr: () => 0,
      frameSlotHeaderPtr: () => 0,
      frameSlotTilesPtr: () => 0,
      requestShutdown: () => {},
    };

    const rawThreadedExports: Record<string, WebAssembly.ExportValue> = {
      ...common,
      allocAligned: (size: number, _align: number) => {
        const ptr = nextAlloc;
        nextAlloc += size;
        return ptr;
      },
      runCoordinatorLoop: () => {},
      runWorkerLoop: () => {},
    };
    rawThreadedExports["__wasm_init_tls"] = (ptr: number) => {
      tlsBase.value = ptr;
      events.push(`tls:${ptr.toString()}@sp=${stackPointer.value.toString()}`);
    };
    rawThreadedExports["__tls_size"] = tlsSize;
    rawThreadedExports["__tls_align"] = tlsAlign;
    rawThreadedExports["__tls_base"] = tlsBase;
    rawThreadedExports["__stack_pointer"] = stackPointer;

    const threaded = extractThreadedExports(rawThreadedExports);

    initPrimaryWorkerTls(threaded);
    initPrimaryWorkerTls(threaded);
    assert.equal(tlsBase.value, 4_096);
    assert.deepEqual(events, ["tls:4096@sp=0"]);
    events.length = 0;

    const slab = allocateWorkerSlab(threaded);
    assert.equal(slab.stackTop, 4_096 + 128 + WASM_STACK_BYTES);
    assert.equal(slab.tlsPtr, 4_096 + 128 + WASM_STACK_BYTES);
    initSecondaryWorkerTls(threaded, slab.stackTop, slab.tlsPtr);
    assert.equal(stackPointer.value, slab.stackTop);
    assert.deepEqual(events, [`tls:${slab.tlsPtr.toString()}@sp=${slab.stackTop.toString()}`]);

    const single = extractSingleExports({
      ...common,
      stepCooperativeSlice: () => 0,
      ackCooperativeFrame: () => 0,
    });
    assert.equal(single.stepCooperativeSlice(8_000), 0);

    assert.throws(() => extractSingleExports(common), /Missing Wasm function export/u);
  });

  void it("preserves generated Rust-to-TS Wasm ABI layout invariants", () => {
    assert.deepEqual(
      [COMMAND_RING_WRITE_INDEX, COMMAND_RING_READ_INDEX, COMMAND_RING_INVALID_COUNT_INDEX],
      [0, 1, 2],
    );
    assert.equal(COMMAND_RING_HEADER_WORDS, 3);
    assert.deepEqual(
      [
        FRAME_SLOT_CONTROL_STATE_INDEX,
        FRAME_SLOT_CONTROL_SENT_SEQ_INDEX,
        FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX,
      ],
      [0, 1, 2],
    );
    assert.equal(FRAME_SLOT_CONTROL_WORDS, 3);
    assert.equal(FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD, FRAME_HEADER_WORDS);
    assert.equal(FRAME_SLOT_STRIDE_PIXELS_WORD, FRAME_HEADER_WORDS + 1);
    assert.equal(FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD, FRAME_HEADER_WORDS + 2);
    assert.equal(FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD, FRAME_HEADER_WORDS + 3);
    assert.equal(FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD, FRAME_HEADER_WORDS + 4);
    assert.equal(FRAME_SLOT_HEADER_WORDS, FRAME_HEADER_WORDS + 5);
    assert.equal(COOP_STEP_IDLE, 0);
    assert.equal(COOP_STEP_PUBLISHED_BIT | COOP_STEP_RUNNING_BIT, COOP_STEP_PUBLISHED_RUNNING);
    assert.equal(WASM_INITIAL_MEMORY_BYTES % WASM_PAGE_BYTES, 0);
    assert.equal(WASM_MAX_MEMORY_BYTES % WASM_PAGE_BYTES, 0);
    assert.equal(WASM_INITIAL_MEMORY_BYTES / WASM_PAGE_BYTES, 256);
    assert.deepEqual([...MEMORY_MAX_PAGES_LADDER], [32_768, 16_384, 8_192, 4_096]);
    assert.equal(WASM_STACK_BYTES % 16, 0);
  });
});
