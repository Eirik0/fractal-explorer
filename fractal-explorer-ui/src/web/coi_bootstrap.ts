import {
  WEB_MODE_SINGLE,
  WEB_MODE_THREADED,
  type WebWorkerMode,
} from "./runtime/web_worker_api.ts";

export const COI_RELOAD_STORAGE_KEY = "fractal-explorer:coi-reloaded";
export const COI_SERVICE_WORKER_URL = "./sw.js";
const SERVICE_WORKER_READY_TIMEOUT_MS = 4_000;

export const FALLBACK_REASON_NO_SHARED_ARRAY_BUFFER =
  "Single-threaded mode: SharedArrayBuffer is unavailable in this browser.";
export const FALLBACK_REASON_NO_SERVICE_WORKER =
  "Single-threaded mode: Service Workers are unavailable (private browsing or restricted context).";
export const FALLBACK_REASON_BYPASSED =
  "Single-threaded mode: cross-origin isolation was bypassed (reload normally to enable multi-threading).";
export const FALLBACK_REASON_SERVICE_WORKER_FAILED =
  "Single-threaded mode: cross-origin isolation did not activate (reload to retry, or exit private/restricted mode).";

export interface CoiStorageLike {
  getItem(key: string): unknown;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

export interface CoiServiceWorkerLike {
  readonly state: string;
  addEventListener(type: "statechange", listener: () => void): void;
  removeEventListener(type: "statechange", listener: () => void): void;
}

export interface CoiServiceWorkerRegistrationLike {
  readonly active?: unknown;
  readonly installing?: unknown;
  readonly waiting?: unknown;
}

export interface CoiServiceWorkerContainerLike {
  readonly controller: unknown;
  register(scriptUrl: string): Promise<CoiServiceWorkerRegistrationLike>;
}

export interface CoiBootstrapEnv {
  readonly crossOriginIsolated: boolean;
  readonly hasSharedArrayBuffer: boolean;
  readonly navigationType: string | undefined;
  readonly serviceWorker: CoiServiceWorkerContainerLike | undefined;
  readonly storage: CoiStorageLike | undefined;
  readonly reload: () => void;
  readonly timeoutMs?: number | undefined;
}

export interface CoiBootstrapResult {
  readonly mode: WebWorkerMode;
  readonly reloading: boolean;
  readonly fallbackReason?: string | undefined;
}

export async function bootstrapCrossOriginIsolation(
  env: CoiBootstrapEnv = createBrowserCoiEnv(),
): Promise<CoiBootstrapResult> {
  if (env.crossOriginIsolated) {
    clearReloadMarker(env.storage);
    if (!env.hasSharedArrayBuffer) {
      return {
        mode: WEB_MODE_SINGLE,
        reloading: false,
        fallbackReason: FALLBACK_REASON_NO_SHARED_ARRAY_BUFFER,
      };
    }
    return { mode: WEB_MODE_THREADED, reloading: false };
  }

  // Modern browsers hide SharedArrayBuffer until crossOriginIsolated becomes true, so check
  // Service Worker availability before giving up on cross-origin isolation.
  if (!env.serviceWorker) {
    return {
      mode: WEB_MODE_SINGLE,
      reloading: false,
      fallbackReason: FALLBACK_REASON_NO_SERVICE_WORKER,
    };
  }

  return registerAndReloadOnce(env, env.serviceWorker);
}

async function registerAndReloadOnce(
  env: CoiBootstrapEnv,
  serviceWorker: CoiServiceWorkerContainerLike,
): Promise<CoiBootstrapResult> {
  let registration: CoiServiceWorkerRegistrationLike;
  try {
    registration = await serviceWorker.register(COI_SERVICE_WORKER_URL);
  } catch {
    return {
      mode: WEB_MODE_SINGLE,
      reloading: false,
      fallbackReason: FALLBACK_REASON_SERVICE_WORKER_FAILED,
    };
  }

  // On Shift+Reload, an already-active SW is intentionally bypassed (no controller).
  if (
    env.navigationType === "reload"
    && Boolean(registration.active)
    && !serviceWorker.controller
  ) {
    clearReloadMarker(env.storage);
    return {
      mode: WEB_MODE_SINGLE,
      reloading: false,
      fallbackReason: FALLBACK_REASON_BYPASSED,
    };
  }

  const markerState = readReloadMarker(env.storage);
  if (markerState !== "unset") {
    if (markerState === "set") {
      // Clear after refusing a second auto-reload so a later manual reload can retry cleanly.
      clearReloadMarker(env.storage);
    }
    return {
      mode: WEB_MODE_SINGLE,
      reloading: false,
      fallbackReason: FALLBACK_REASON_SERVICE_WORKER_FAILED,
    };
  }

  const activated = await waitForActivation(
    registration,
    env.timeoutMs ?? SERVICE_WORKER_READY_TIMEOUT_MS,
  );
  if (!activated || !writeReloadMarker(env.storage)) {
    return {
      mode: WEB_MODE_SINGLE,
      reloading: false,
      fallbackReason: FALLBACK_REASON_SERVICE_WORKER_FAILED,
    };
  }

  env.reload();
  return { mode: WEB_MODE_SINGLE, reloading: true };
}

function waitForActivation(
  registration: CoiServiceWorkerRegistrationLike,
  timeoutMs: number,
): Promise<boolean> {
  if (isServiceWorkerLike(registration.active) && registration.active.state === "activated") {
    return Promise.resolve(true);
  }
  const pending = isServiceWorkerLike(registration.active)
    ? registration.active
    : isServiceWorkerLike(registration.installing)
      ? registration.installing
      : isServiceWorkerLike(registration.waiting)
        ? registration.waiting
        : undefined;
  if (pending === undefined) {
    return Promise.resolve(false);
  }
  if (pending.state === "activated") {
    return Promise.resolve(true);
  }
  if (pending.state === "redundant") {
    return Promise.resolve(false);
  }
  return new Promise(resolve => {
    let settled = false;

    const finish = (ok: boolean): void => {
      if (settled) return;
      settled = true;
      globalThis.clearTimeout(timer);
      pending.removeEventListener("statechange", onStateChange);
      resolve(ok);
    };

    const onStateChange = (): void => {
      if (pending.state === "activated") {
        finish(true);
      } else if (pending.state === "redundant") {
        finish(false);
      }
    };

    const timer = globalThis.setTimeout(() => {
      finish(false);
    }, timeoutMs);
    pending.addEventListener("statechange", onStateChange);
  });
}

function isServiceWorkerLike(value: unknown): value is CoiServiceWorkerLike {
  if (typeof value !== "object" || !value) {
    return false;
  }
  return (
    "state" in value
    && typeof value.state === "string"
    && "addEventListener" in value
    && typeof value.addEventListener === "function"
    && "removeEventListener" in value
    && typeof value.removeEventListener === "function"
  );
}

function createBrowserCoiEnv(): CoiBootstrapEnv {
  let storage: CoiStorageLike | undefined = undefined;
  try {
    storage = globalThis.sessionStorage;
  } catch {
    storage = undefined;
  }
  return {
    crossOriginIsolated: globalThis.crossOriginIsolated,
    hasSharedArrayBuffer: typeof SharedArrayBuffer === "function" && typeof Atomics === "object",
    navigationType: readNavigationType(),
    serviceWorker: "serviceWorker" in navigator ? navigator.serviceWorker : undefined,
    storage,
    reload: (): void => {
      globalThis.location.reload();
    },
  };
}

function readNavigationType(): string | undefined {
  const entries = globalThis.performance.getEntriesByType("navigation");
  const first = entries[0];
  if (first !== undefined && "type" in first && typeof first.type === "string") {
    return first.type;
  }
  return undefined;
}

type ReloadMarkerState = "unset" | "set" | "unavailable";

function readReloadMarker(storage: CoiStorageLike | undefined): ReloadMarkerState {
  if (!storage) return "unavailable";
  try {
    return storage.getItem(COI_RELOAD_STORAGE_KEY) === "1" ? "set" : "unset";
  } catch {
    return "unavailable";
  }
}

function writeReloadMarker(storage: CoiStorageLike | undefined): boolean {
  if (!storage) return false;
  try {
    storage.setItem(COI_RELOAD_STORAGE_KEY, "1");
    return true;
  } catch {
    return false;
  }
}

function clearReloadMarker(storage: CoiStorageLike | undefined): void {
  if (!storage) return;
  try {
    storage.removeItem(COI_RELOAD_STORAGE_KEY);
  } catch {
    // Ignore storage access errors in restricted browsing contexts.
  }
}
