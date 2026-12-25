import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  type PageTransitionEventLike,
  WAKE_LOCK_ARM_DELAY_MS,
  WakeLockController,
  type WakeLockSentinelLike,
} from "./wake_lock.ts";

class FakeSentinel implements WakeLockSentinelLike {
  readonly #releaseListeners = new Set<() => void>();
  public released = false;
  public releaseCalls = 0;

  public addEventListener(
    _type: "release",
    listener: () => void,
    options?: AddEventListenerOptions,
  ): void {
    this.#releaseListeners.add(listener);
    options?.signal?.addEventListener("abort", () => {
      this.#releaseListeners.delete(listener);
    });
  }

  public release(): Promise<void> {
    this.releaseCalls += 1;
    this.released = true;
    for (const listener of this.#releaseListeners) {
      listener();
    }
    return Promise.resolve();
  }

  public emitExternalRelease(): void {
    this.released = true;
    for (const listener of this.#releaseListeners) {
      listener();
    }
  }
}

interface DeferredRequest {
  readonly resolve: (sentinel: FakeSentinel) => void;
  readonly reject: (reason: unknown) => void;
}

interface ScheduledTimer {
  readonly id: number;
  readonly delayMs: number;
  readonly callback: () => void;
  canceled: boolean;
}

function createHarness(initialVisible = true) {
  let visible = initialVisible;
  let visibilityListener: (() => void) | undefined = undefined;
  let pageHideListener: ((event: PageTransitionEventLike) => void) | undefined = undefined;
  let pageShowListener: ((event: PageTransitionEventLike) => void) | undefined = undefined;
  let nextTimerId = 1;
  const timers: ScheduledTimer[] = [];
  const pendingRequests: DeferredRequest[] = [];

  const controller = new WakeLockController({
    requestLock: () =>
      new Promise<WakeLockSentinelLike>((resolve, reject) => {
        pendingRequests.push({ resolve, reject });
      }),
    isDocumentVisible: () => visible,
    addVisibilityListener: (listener, signal) => {
      visibilityListener = listener;
      signal.addEventListener("abort", () => {
        if (visibilityListener === listener) {
          visibilityListener = undefined;
        }
      });
    },
    addPageHideListener: (listener, signal) => {
      pageHideListener = listener;
      signal.addEventListener("abort", () => {
        if (pageHideListener === listener) {
          pageHideListener = undefined;
        }
      });
    },
    addPageShowListener: (listener, signal) => {
      pageShowListener = listener;
      signal.addEventListener("abort", () => {
        if (pageShowListener === listener) {
          pageShowListener = undefined;
        }
      });
    },
    scheduleTimeout: (callback, delayMs) => {
      const id = nextTimerId;
      nextTimerId += 1;
      timers.push({ id, delayMs, callback, canceled: false });
      return id;
    },
    cancelTimeout: id => {
      const timer = timers.find(entry => entry.id === id);
      if (timer) {
        timer.canceled = true;
      }
    },
  });

  return {
    controller,
    timers,
    pendingRequests,
    setVisible: (nextVisible: boolean): void => {
      visible = nextVisible;
      visibilityListener?.();
    },
    setVisibleSilently: (nextVisible: boolean): void => {
      visible = nextVisible;
    },
    emitPageHide: (persisted: boolean): void => {
      pageHideListener?.({ persisted });
    },
    emitPageShow: (persisted: boolean): void => {
      pageShowListener?.({ persisted });
    },
    hasLifecycleListeners: (): boolean =>
      visibilityListener !== undefined
      || pageHideListener !== undefined
      || pageShowListener !== undefined,
  };
}

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
}

void describe("WakeLockController", () => {
  void it("delay-arms after 2s of continuous active rendering, skips short bursts, and releases immediately on idle", async () => {
    const harness = createHarness(true);

    // Short render finishing before 2s cancels the arm timer with zero wake-lock requests.
    harness.controller.setActive(true);
    assert.equal(harness.timers.length, 1);
    const firstTimer = harness.timers.at(0);
    assert.ok(firstTimer);
    assert.equal(firstTimer.delayMs, WAKE_LOCK_ARM_DELAY_MS);
    harness.controller.setActive(false);
    assert.equal(firstTimer.canceled, true);
    assert.equal(harness.pendingRequests.length, 0);

    // Long render acquires after the 2s arm timer fires, then releases immediately when idle.
    harness.controller.setActive(true);
    harness.timers.at(-1)?.callback();
    assert.equal(harness.pendingRequests.length, 1);
    const sentinel = new FakeSentinel();
    harness.pendingRequests.shift()?.resolve(sentinel);
    await flushMicrotasks();
    assert.equal(sentinel.released, false);

    harness.controller.setActive(false);
    assert.equal(sentinel.releaseCalls, 1);
    assert.equal(sentinel.released, true);
  });

  void it("guards async request races across idle/re-arm cycles and handles rejections silently", async () => {
    const harness = createHarness(true);

    // Start render -> arm fires -> render ends and restarts before OS request resolves.
    harness.controller.setActive(true);
    harness.timers.at(-1)?.callback();
    const staleRequest = harness.pendingRequests.shift();
    assert.ok(staleRequest);

    harness.controller.setActive(false);
    harness.controller.setActive(true);
    // Re-arm must schedule cleanly even while the obsolete OS request is still in flight.
    assert.equal(harness.timers.length, 2);
    const rearmTimer = harness.timers.at(1);
    assert.ok(rearmTimer);
    assert.equal(rearmTimer.canceled, false);

    // When the stale request resolves late, it must immediately release without leaking.
    const staleSentinel = new FakeSentinel();
    staleRequest.resolve(staleSentinel);
    await flushMicrotasks();
    assert.equal(staleSentinel.releaseCalls, 1);

    // The fresh arm timer fires and cleanly recovers even after an OS rejection (e.g. low battery).
    rearmTimer.callback();
    harness.pendingRequests.shift()?.reject(new Error("NotAllowedError"));
    await flushMicrotasks();

    // External OS release followed by visibility return re-arms while still active.
    harness.setVisible(false);
    harness.setVisible(true);
    harness.timers.at(-1)?.callback();
    const freshSentinel = new FakeSentinel();
    harness.pendingRequests.shift()?.resolve(freshSentinel);
    await flushMicrotasks();
    assert.equal(freshSentinel.released, false);
    freshSentinel.emitExternalRelease();

    harness.setVisible(false);
    harness.setVisible(true);
    assert.equal(harness.timers.at(-1)?.canceled, false);
  });

  void it("releases on persisted pagehide without dropping active state, re-arms on back-forward cache pageshow, and disposes on non-persisted pagehide", async () => {
    const harness = createHarness(true);

    harness.controller.setActive(true);
    harness.timers.at(-1)?.callback();
    const initialSentinel = new FakeSentinel();
    harness.pendingRequests.shift()?.resolve(initialSentinel);
    await flushMicrotasks();
    assert.equal(initialSentinel.released, false);

    // Persisted pagehide (back-forward cache) releases the sentinel while preserving active intent.
    harness.emitPageHide(true);
    assert.equal(initialSentinel.releaseCalls, 1);
    assert.equal(harness.hasLifecycleListeners(), true);

    // Returning from back-forward cache via persisted pageshow re-arms cleanly without worker re-signaling.
    harness.emitPageShow(true);
    const restoredTimer = harness.timers.at(-1);
    assert.ok(restoredTimer && !restoredTimer.canceled);
    restoredTimer.callback();
    const restoredSentinel = new FakeSentinel();
    harness.pendingRequests.shift()?.resolve(restoredSentinel);
    await flushMicrotasks();
    assert.equal(restoredSentinel.released, false);

    // Non-persisted pagehide disposes controller, releases lock, and detaches all listeners.
    harness.emitPageHide(false);
    assert.equal(restoredSentinel.releaseCalls, 1);
    assert.equal(harness.hasLifecycleListeners(), false);
  });

  void it("defers acquisition while hidden, re-arms on return to visible, and detaches on dispose", async () => {
    const harness = createHarness(false);

    harness.controller.setActive(true);
    assert.equal(harness.timers.length, 0);

    harness.setVisible(true);
    assert.equal(harness.timers.length, 1);
    harness.timers.at(0)?.callback();
    const sentinel = new FakeSentinel();
    harness.pendingRequests.shift()?.resolve(sentinel);
    await flushMicrotasks();
    assert.equal(sentinel.released, false);

    harness.controller.dispose();
    assert.equal(sentinel.releaseCalls, 1);
    assert.equal(harness.hasLifecycleListeners(), false);

    // Calls after dispose are no-ops.
    harness.controller.setActive(true);
    assert.equal(harness.timers.length, 1);
  });

  void it("resets phase to idle if request resolves while document is already hidden so visibility return re-arms", async () => {
    const harness = createHarness(true);

    harness.controller.setActive(true);
    harness.timers.at(0)?.callback();
    assert.equal(harness.pendingRequests.length, 1);

    // Document flips hidden without firing visibilitychange before requestLock() resolves.
    harness.setVisibleSilently(false);
    const hiddenSentinel = new FakeSentinel();
    harness.pendingRequests.shift()?.resolve(hiddenSentinel);
    await flushMicrotasks();
    assert.equal(hiddenSentinel.releaseCalls, 1);

    // Returning visible must re-arm cleanly instead of staying wedged in requesting phase.
    harness.setVisible(true);
    assert.equal(harness.timers.length, 2);
    harness.timers.at(1)?.callback();
    assert.equal(harness.pendingRequests.length, 1);
  });
});
