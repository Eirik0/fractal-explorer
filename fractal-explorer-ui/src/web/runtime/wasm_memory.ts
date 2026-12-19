import { assert } from "../../core_protocol/assert.ts";
import { type ClientEnvelope, type ServerInit } from "../../core_protocol/protocol_api.ts";
import { parseServerMessage } from "../../core_worker/worker_transport.ts";
import { COMMAND_RING_READ_INDEX, COMMAND_RING_WRITE_INDEX } from "./wasm_abi_api.ts";
import { INITIAL_WASM_PAGES, WASM_STACK_BYTES, type WorkerMemorySlab } from "./web_worker_api.ts";

export const MEMORY_MAX_PAGES_LADDER: readonly number[] = [32_768, 16_384, 8_192, 4_096];
const STACK_ALIGNMENT_BYTES = 16;

export interface NegotiatedWasmMemory {
  readonly memory: WebAssembly.Memory;
  readonly maxPages: number;
  readonly shared: boolean;
}

export interface WasmCommonExports {
  readonly governedMaxPixels: (maxPages: number) => number;
  readonly commandRingCapacity: () => number;
  readonly commandSlotMaxBytes: () => number;
  readonly initRuntime: (maxThreads: number, maxPages: number) => number;
  readonly serverInitJsonPtr: () => number;
  readonly serverInitJsonLen: () => number;
  readonly doorbellPtr: () => number;
  readonly commandRingHeaderPtr: () => number;
  readonly commandRingLengthsPtr: () => number;
  readonly commandRingBytesPtr: () => number;
  readonly frameSlotControlPtr: () => number;
  readonly frameSlotHeaderPtr: () => number;
  readonly frameSlotCursorsPtr: () => number;
  readonly frameSlotSplitsPtr: () => number;
  readonly frameSlotCompletedPtr: () => number;
  readonly frameSlotTilesPtr: () => number;
  readonly requestShutdown: () => void;
}

export interface WasmThreadedExports extends WasmCommonExports {
  readonly allocAligned: (size: number, align: number) => number;
  readonly runCoordinatorLoop: () => void;
  readonly runWorkerLoop: (workerId: number) => void;
  readonly wasmInitTls: (tlsPtr: number) => void;
  readonly tlsSize: WebAssembly.Global<"i32">;
  readonly tlsAlign: WebAssembly.Global<"i32">;
  readonly tlsBase: WebAssembly.Global<"i32">;
  readonly stackPointer: WebAssembly.Global<"i32">;
}

export interface WasmSingleExports extends WasmCommonExports {
  readonly stepCooperativeSlice: (budgetMicros: number) => number;
  readonly ackCooperativeFrame: (ackedSeq: number) => number;
}

export interface CommandRingPointers {
  readonly headerPtr: number;
  readonly lengthsPtr: number;
  readonly bytesPtr: number;
  readonly doorbellPtr: number;
  readonly capacity: number;
  readonly slotMaxBytes: number;
  readonly shared: boolean;
}

export type WasmMemoryFactory = (descriptor: WebAssembly.MemoryDescriptor) => WebAssembly.Memory;

export function negotiateWasmMemory(
  shared: boolean,
  createMemory: WasmMemoryFactory = descriptor => new WebAssembly.Memory(descriptor),
): NegotiatedWasmMemory {
  for (const maxPages of MEMORY_MAX_PAGES_LADDER) {
    try {
      const memory = createMemory({
        initial: INITIAL_WASM_PAGES,
        maximum: maxPages,
        shared,
      });
      return { memory, maxPages, shared };
    } catch {
      // Try the next smaller linear-memory ceiling tier.
    }
  }
  throw new Error("Failed to allocate WebAssembly.Memory at any supported tier");
}

export function extractThreadedExports(exports: WebAssembly.Exports): WasmThreadedExports {
  const common = extractCommonExports(exports);
  return {
    ...common,
    allocAligned: requireExport(exports, "allocAligned", "function", isFn2),
    runCoordinatorLoop: requireExport(exports, "runCoordinatorLoop", "function", isVoidFn0),
    runWorkerLoop: requireExport(exports, "runWorkerLoop", "function", isVoidFn1),
    wasmInitTls: requireExport(exports, "__wasm_init_tls", "function", isVoidFn1),
    tlsSize: requireExport(exports, "__tls_size", "global", isI32Global),
    tlsAlign: requireExport(exports, "__tls_align", "global", isI32Global),
    tlsBase: requireExport(exports, "__tls_base", "global", isI32Global),
    stackPointer: requireExport(exports, "__stack_pointer", "global", isI32Global),
  };
}

export function extractSingleExports(exports: WebAssembly.Exports): WasmSingleExports {
  const common = extractCommonExports(exports);
  return {
    ...common,
    stepCooperativeSlice: requireExport(exports, "stepCooperativeSlice", "function", isFn1),
    ackCooperativeFrame: requireExport(exports, "ackCooperativeFrame", "function", isFn1),
  };
}

export function initPrimaryWorkerTls(exports: WasmThreadedExports): void {
  const tlsSize = exports.tlsSize.value >>> 0;
  if (tlsSize === 0 || exports.tlsBase.value >>> 0 !== 0) {
    return;
  }
  const tlsAlign = Math.max(1, exports.tlsAlign.value >>> 0);
  const tlsPtr = exports.allocAligned(tlsSize, tlsAlign);
  assert(tlsPtr !== 0, "Failed to allocate primary Wasm TLS segment");
  exports.wasmInitTls(tlsPtr);
}

export function allocateWorkerSlab(exports: WasmThreadedExports): WorkerMemorySlab {
  const stackBase = exports.allocAligned(WASM_STACK_BYTES, STACK_ALIGNMENT_BYTES);
  assert(stackBase !== 0, "Failed to allocate worker Wasm stack");
  const stackTop = (stackBase + WASM_STACK_BYTES) & -STACK_ALIGNMENT_BYTES;

  const tlsSize = exports.tlsSize.value >>> 0;
  const tlsAlign = Math.max(1, exports.tlsAlign.value >>> 0);
  const tlsPtr = tlsSize > 0 ? exports.allocAligned(tlsSize, tlsAlign) : 0;
  assert(tlsSize === 0 || tlsPtr !== 0, "Failed to allocate worker Wasm TLS segment");
  return { stackTop, tlsPtr };
}

export function initSecondaryWorkerTls(
  exports: WasmThreadedExports,
  stackTop: number,
  tlsPtr: number,
): void {
  // Initialize per-worker stack pointer and TLS segment before entering any Rust extern "C" call.
  exports.stackPointer.value = stackTop;
  if (tlsPtr !== 0) {
    exports.wasmInitTls(tlsPtr);
  }
}

export function readServerInitJson(
  views: LinearMemoryViews,
  exports: WasmCommonExports,
): ServerInit {
  const ptr = exports.serverInitJsonPtr();
  const len = exports.serverInitJsonLen();
  assert(ptr !== 0 && len > 0, "Wasm runtime must expose non-empty ServerInit JSON");
  const bytes = views.u8().slice(ptr, ptr + len);
  const json = new TextDecoder().decode(bytes);
  return parseServerMessage(json);
}

export class LinearMemoryViews {
  readonly #memory: WebAssembly.Memory;
  #buffer: ArrayBufferLike;
  #u8: Uint8Array;
  #u32: Uint32Array;
  #i32: Int32Array;

  constructor(memory: WebAssembly.Memory) {
    this.#memory = memory;
    const buf = memory.buffer;
    this.#buffer = buf;
    this.#u8 = new Uint8Array(buf);
    this.#u32 = new Uint32Array(buf);
    this.#i32 = new Int32Array(buf);
  }

  public u8(): Uint8Array {
    this.#refreshIfGrown();
    return this.#u8;
  }

  public u32(): Uint32Array {
    this.#refreshIfGrown();
    return this.#u32;
  }

  public i32(): Int32Array {
    this.#refreshIfGrown();
    return this.#i32;
  }

  #refreshIfGrown(): void {
    const current = this.#memory.buffer;
    if (this.#buffer === current && this.#u8.byteLength === current.byteLength) {
      return;
    }
    this.#buffer = current;
    this.#u8 = new Uint8Array(current);
    this.#u32 = new Uint32Array(current);
    this.#i32 = new Int32Array(current);
  }
}

export class WasmCommandRing {
  readonly #views: LinearMemoryViews;
  readonly #headerWord: number;
  readonly #lengthsWord: number;
  readonly #bytesPtr: number;
  readonly #doorbellWord: number;
  readonly #capacity: number;
  readonly #capacityMask: number;
  readonly #slotMaxBytes: number;
  readonly #shared: boolean;
  readonly #encoder = new TextEncoder();

  constructor(views: LinearMemoryViews, pointers: CommandRingPointers) {
    assert(
      pointers.capacity > 0 && (pointers.capacity & (pointers.capacity - 1)) === 0,
      "Command ring capacity must be a positive power of two",
    );
    assert(pointers.slotMaxBytes > 0, "Command slot max bytes must be positive");
    this.#views = views;
    this.#headerWord = pointers.headerPtr >>> 2;
    this.#lengthsWord = pointers.lengthsPtr >>> 2;
    this.#bytesPtr = pointers.bytesPtr;
    this.#doorbellWord = pointers.doorbellPtr >>> 2;
    this.#capacity = pointers.capacity;
    this.#capacityMask = pointers.capacity - 1;
    this.#slotMaxBytes = pointers.slotMaxBytes;
    this.#shared = pointers.shared;
  }

  public tryEnqueue(envelope: ClientEnvelope): boolean {
    const encoded = this.#encoder.encode(JSON.stringify(envelope));
    assert(
      encoded.byteLength > 0 && encoded.byteLength <= this.#slotMaxBytes,
      "Encoded command envelope exceeds Wasm command ring slot capacity",
    );
    const u32 = this.#views.u32();
    const writeIdx = Atomics.load(u32, this.#headerWord + COMMAND_RING_WRITE_INDEX) >>> 0;
    const readIdx = Atomics.load(u32, this.#headerWord + COMMAND_RING_READ_INDEX) >>> 0;
    const inFlight = (writeIdx - readIdx) >>> 0;
    if (inFlight >= this.#capacity) {
      return false;
    }
    const slot = writeIdx & this.#capacityMask;
    this.#views.u8().set(encoded, this.#bytesPtr + slot * this.#slotMaxBytes);
    u32[this.#lengthsWord + slot] = encoded.byteLength;
    Atomics.store(u32, this.#headerWord + COMMAND_RING_WRITE_INDEX, (writeIdx + 1) >>> 0);
    this.notifyDoorbell();
    return true;
  }

  public hasPending(): boolean {
    const u32 = this.#views.u32();
    const writeIdx = Atomics.load(u32, this.#headerWord + COMMAND_RING_WRITE_INDEX) >>> 0;
    const readIdx = Atomics.load(u32, this.#headerWord + COMMAND_RING_READ_INDEX) >>> 0;
    return writeIdx !== readIdx;
  }

  public notifyDoorbell(): void {
    if (!this.#shared) {
      return;
    }
    const i32 = this.#views.i32();
    Atomics.add(i32, this.#doorbellWord, 1);
    Atomics.notify(i32, this.#doorbellWord, 1);
  }
}

function extractCommonExports(exports: WebAssembly.Exports): WasmCommonExports {
  return {
    governedMaxPixels: requireExport(exports, "governedMaxPixels", "function", isFn1),
    commandRingCapacity: requireExport(exports, "commandRingCapacity", "function", isFn0),
    commandSlotMaxBytes: requireExport(exports, "commandSlotMaxBytes", "function", isFn0),
    initRuntime: requireExport(exports, "initRuntime", "function", isFn2),
    serverInitJsonPtr: requireExport(exports, "serverInitJsonPtr", "function", isFn0),
    serverInitJsonLen: requireExport(exports, "serverInitJsonLen", "function", isFn0),
    doorbellPtr: requireExport(exports, "doorbellPtr", "function", isFn0),
    commandRingHeaderPtr: requireExport(exports, "commandRingHeaderPtr", "function", isFn0),
    commandRingLengthsPtr: requireExport(exports, "commandRingLengthsPtr", "function", isFn0),
    commandRingBytesPtr: requireExport(exports, "commandRingBytesPtr", "function", isFn0),
    frameSlotControlPtr: requireExport(exports, "frameSlotControlPtr", "function", isFn0),
    frameSlotHeaderPtr: requireExport(exports, "frameSlotHeaderPtr", "function", isFn0),
    frameSlotCursorsPtr: requireExport(exports, "frameSlotCursorsPtr", "function", isFn0),
    frameSlotSplitsPtr: requireExport(exports, "frameSlotSplitsPtr", "function", isFn0),
    frameSlotCompletedPtr: requireExport(exports, "frameSlotCompletedPtr", "function", isFn0),
    frameSlotTilesPtr: requireExport(exports, "frameSlotTilesPtr", "function", isFn0),
    requestShutdown: requireExport(exports, "requestShutdown", "function", isVoidFn0),
  };
}

function requireExport<T extends WebAssembly.ExportValue>(
  exports: WebAssembly.Exports,
  name: string,
  kind: "function" | "global",
  guard: (value: WebAssembly.ExportValue | undefined) => value is T,
): T {
  const value = exports[name];
  if (!guard(value)) {
    throw new TypeError(`Missing Wasm ${kind} export '${name}'`);
  }
  return value;
}

function isFn0(value: WebAssembly.ExportValue | undefined): value is () => number {
  return typeof value === "function";
}

function isFn1(value: WebAssembly.ExportValue | undefined): value is (a: number) => number {
  return typeof value === "function";
}

function isFn2(
  value: WebAssembly.ExportValue | undefined,
): value is (a: number, b: number) => number {
  return typeof value === "function";
}

function isVoidFn0(value: WebAssembly.ExportValue | undefined): value is () => void {
  return typeof value === "function";
}

function isVoidFn1(value: WebAssembly.ExportValue | undefined): value is (a: number) => void {
  return typeof value === "function";
}

function isI32Global(
  value: WebAssembly.ExportValue | undefined,
): value is WebAssembly.Global<"i32"> {
  return value instanceof WebAssembly.Global;
}
