import { extractThreadedExports, initSecondaryWorkerTls } from "../runtime/wasm_memory.ts";
import { WEB_AUX_BOOT, type WebAuxBootMessage } from "../runtime/web_worker_api.ts";

function isAuxBootMessage(data: unknown): data is WebAuxBootMessage {
  if (typeof data !== "object" || !data) {
    return false;
  }
  return "type" in data && data.type === WEB_AUX_BOOT;
}

async function runComputeWorker(message: WebAuxBootMessage): Promise<void> {
  const instance = await WebAssembly.instantiate(message.module, {
    env: { memory: message.memory },
  });
  const exports = extractThreadedExports(instance.exports);
  initSecondaryWorkerTls(exports, message.stackTop, message.tlsPtr);
  exports.runWorkerLoop(message.workerId);
}

globalThis.addEventListener("message", (event: MessageEvent<unknown>) => {
  if (isAuxBootMessage(event.data)) {
    void runComputeWorker(event.data);
  }
});
