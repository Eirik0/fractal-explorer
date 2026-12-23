import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  COI_RELOAD_STORAGE_KEY,
  COI_SERVICE_WORKER_URL,
  type CoiBootstrapEnv,
  type CoiServiceWorkerLike,
  type CoiStorageLike,
  FALLBACK_REASON_BYPASSED,
  FALLBACK_REASON_NO_SERVICE_WORKER,
  FALLBACK_REASON_NO_SHARED_ARRAY_BUFFER,
  FALLBACK_REASON_SERVICE_WORKER_FAILED,
  bootstrapCrossOriginIsolation,
} from "./coi_bootstrap.ts";
import { WEB_MODE_SINGLE, WEB_MODE_THREADED } from "./runtime/web_worker_api.ts";

class FakeStorage implements CoiStorageLike {
  readonly #values = new Map<string, string>();

  public getItem(key: string): unknown {
    return this.#values.get(key);
  }

  public setItem(key: string, value: string): void {
    this.#values.set(key, value);
  }

  public removeItem(key: string): void {
    this.#values.delete(key);
  }
}

class FakeServiceWorker implements CoiServiceWorkerLike {
  readonly #listeners = new Set<() => void>();
  public state: string;

  constructor(initialState: string) {
    this.state = initialState;
  }

  public addEventListener(_type: "statechange", listener: () => void): void {
    this.#listeners.add(listener);
  }

  public removeEventListener(_type: "statechange", listener: () => void): void {
    this.#listeners.delete(listener);
  }

  public transition(nextState: string): void {
    this.state = nextState;
    for (const listener of this.#listeners) {
      listener();
    }
  }
}

void describe("bootstrapCrossOriginIsolation", () => {
  void it("returns threaded mode immediately and clears reload marker when already isolated", async () => {
    const storage = new FakeStorage();
    storage.setItem(COI_RELOAD_STORAGE_KEY, "1");
    let reloaded = false;
    const result = await bootstrapCrossOriginIsolation({
      crossOriginIsolated: true,
      hasSharedArrayBuffer: true,
      navigationType: "navigate",
      serviceWorker: undefined,
      storage,
      reload: () => {
        reloaded = true;
      },
    });
    assert.equal(result.mode, WEB_MODE_THREADED);
    assert.equal(result.reloading, false);
    assert.equal(result.fallbackReason, undefined);
    assert.equal(storage.getItem(COI_RELOAD_STORAGE_KEY), undefined);
    assert.equal(reloaded, false);
  });

  void it("registers ./sw.js and performs at most one guarded reload on cold first visit", async () => {
    const storage = new FakeStorage();
    const installing = new FakeServiceWorker("installing");
    let reloadCount = 0;
    const registeredUrls: string[] = [];
    const env: CoiBootstrapEnv = {
      crossOriginIsolated: false,
      // Real browsers hide SharedArrayBuffer until crossOriginIsolated becomes true.
      hasSharedArrayBuffer: false,
      navigationType: "navigate",
      serviceWorker: {
        controller: undefined,
        register: scriptUrl => {
          registeredUrls.push(scriptUrl);
          queueMicrotask(() => {
            installing.transition("activated");
          });
          return Promise.resolve({ installing });
        },
      },
      storage,
      reload: () => {
        reloadCount += 1;
      },
      timeoutMs: 1_000,
    };

    const first = await bootstrapCrossOriginIsolation(env);
    assert.equal(first.reloading, true);
    assert.equal(reloadCount, 1);
    assert.deepEqual(registeredUrls, [COI_SERVICE_WORKER_URL]);
    assert.equal(storage.getItem(COI_RELOAD_STORAGE_KEY), "1");

    // Second attempt in the same session does not reload again; reports activation failure and
    // clears the marker so a later manual reload can retry cleanly.
    const second = await bootstrapCrossOriginIsolation(env);
    assert.equal(second.reloading, false);
    assert.equal(second.mode, WEB_MODE_SINGLE);
    assert.equal(second.fallbackReason, FALLBACK_REASON_SERVICE_WORKER_FAILED);
    assert.equal(storage.getItem(COI_RELOAD_STORAGE_KEY), undefined);
    assert.equal(reloadCount, 1);
  });

  void it("waits for an activating Service Worker to reach activated before reloading", async () => {
    const storage = new FakeStorage();
    const active = new FakeServiceWorker("activating");
    let reloadCount = 0;
    const promise = bootstrapCrossOriginIsolation({
      crossOriginIsolated: false,
      hasSharedArrayBuffer: false,
      navigationType: "navigate",
      serviceWorker: {
        controller: undefined,
        register: () => Promise.resolve({ active }),
      },
      storage,
      reload: () => {
        reloadCount += 1;
      },
      timeoutMs: 1_000,
    });
    await Promise.resolve();
    assert.equal(reloadCount, 0);

    active.transition("activated");
    const result = await promise;
    assert.equal(result.reloading, true);
    assert.equal(reloadCount, 1);
  });

  void it("falls back immediately without reloading on Shift+Reload SW bypass", async () => {
    const storage = new FakeStorage();
    let reloadCount = 0;
    const result = await bootstrapCrossOriginIsolation({
      crossOriginIsolated: false,
      hasSharedArrayBuffer: true,
      navigationType: "reload",
      serviceWorker: {
        controller: undefined,
        register: () => Promise.resolve({ active: { state: "activated" } }),
      },
      storage,
      reload: () => {
        reloadCount += 1;
      },
    });
    assert.equal(result.mode, WEB_MODE_SINGLE);
    assert.equal(result.reloading, false);
    assert.equal(result.fallbackReason, FALLBACK_REASON_BYPASSED);
    assert.equal(reloadCount, 0);
  });

  void it("falls back cleanly when SharedArrayBuffer, Service Workers, or registration fail", async () => {
    const noSharedArrayBuffer = await bootstrapCrossOriginIsolation({
      crossOriginIsolated: true,
      hasSharedArrayBuffer: false,
      navigationType: "navigate",
      serviceWorker: undefined,
      storage: new FakeStorage(),
      reload: () => {},
    });
    assert.equal(noSharedArrayBuffer.fallbackReason, FALLBACK_REASON_NO_SHARED_ARRAY_BUFFER);

    const noServiceWorker = await bootstrapCrossOriginIsolation({
      crossOriginIsolated: false,
      hasSharedArrayBuffer: true,
      navigationType: "navigate",
      serviceWorker: undefined,
      storage: new FakeStorage(),
      reload: () => {},
    });
    assert.equal(noServiceWorker.fallbackReason, FALLBACK_REASON_NO_SERVICE_WORKER);

    const rejected = await bootstrapCrossOriginIsolation({
      crossOriginIsolated: false,
      hasSharedArrayBuffer: true,
      navigationType: "navigate",
      serviceWorker: {
        controller: undefined,
        register: () => Promise.reject(new Error("blocked")),
      },
      storage: new FakeStorage(),
      reload: () => {},
    });
    assert.equal(rejected.fallbackReason, FALLBACK_REASON_SERVICE_WORKER_FAILED);

    let blockedStorageReloads = 0;
    const blockedStorage = await bootstrapCrossOriginIsolation({
      crossOriginIsolated: false,
      hasSharedArrayBuffer: false,
      navigationType: "navigate",
      serviceWorker: {
        controller: undefined,
        register: () => Promise.resolve({ active: new FakeServiceWorker("activated") }),
      },
      storage: undefined,
      reload: () => {
        blockedStorageReloads += 1;
      },
    });
    assert.equal(blockedStorage.fallbackReason, FALLBACK_REASON_SERVICE_WORKER_FAILED);
    assert.equal(blockedStorageReloads, 0);
  });
});
