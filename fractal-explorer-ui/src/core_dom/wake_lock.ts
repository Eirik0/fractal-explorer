export const WAKE_LOCK_ARM_DELAY_MS = 2_000;

export interface WakeLockSentinelLike {
  readonly released: boolean;
  release(): Promise<void>;
  addEventListener(type: "release", listener: () => void, options?: AddEventListenerOptions): void;
}

export interface PageTransitionEventLike {
  readonly persisted: boolean;
}

export interface WakeLockControllerDeps {
  readonly requestLock: () => Promise<WakeLockSentinelLike>;
  readonly isDocumentVisible: () => boolean;
  readonly addVisibilityListener: (listener: () => void, signal: AbortSignal) => void;
  readonly addPageHideListener: (
    listener: (event: PageTransitionEventLike) => void,
    signal: AbortSignal,
  ) => void;
  readonly addPageShowListener: (
    listener: (event: PageTransitionEventLike) => void,
    signal: AbortSignal,
  ) => void;
  readonly scheduleTimeout: (callback: () => void, delayMs: number) => number;
  readonly cancelTimeout: (id: number) => void;
  readonly armDelayMs?: number | undefined;
}

export interface WakeLockHandle {
  setActive(active: boolean): void;
  dispose(): void;
}

type LockPhase =
  | { readonly kind: "idle" }
  | { readonly kind: "armed"; readonly timerId: number }
  | { readonly kind: "requesting"; readonly generation: number }
  | {
      readonly kind: "held";
      readonly sentinel: WakeLockSentinelLike;
      readonly abort: AbortController;
    };

const NOOP_WAKE_LOCK: WakeLockHandle = {
  setActive: (): void => {},
  dispose: (): void => {},
};

export function createWakeLockController(): WakeLockHandle {
  const wakeLock = readBrowserWakeLock();
  if (!wakeLock) {
    return NOOP_WAKE_LOCK;
  }
  return new WakeLockController({
    requestLock: () => wakeLock.request("screen"),
    isDocumentVisible: () => document.visibilityState !== "hidden",
    addVisibilityListener: (listener, signal) => {
      document.addEventListener("visibilitychange", listener, { signal });
    },
    addPageHideListener: (listener, signal) => {
      globalThis.addEventListener("pagehide", listener, { signal });
    },
    addPageShowListener: (listener, signal) => {
      globalThis.addEventListener("pageshow", listener, { signal });
    },
    scheduleTimeout: (callback, delayMs) => globalThis.setTimeout(callback, delayMs),
    cancelTimeout: id => {
      globalThis.clearTimeout(id);
    },
  });
}

export class WakeLockController implements WakeLockHandle {
  readonly #deps: WakeLockControllerDeps;
  readonly #armDelayMs: number;
  readonly #abort = new AbortController();

  #active = false;
  #disposed = false;
  #generation = 0;
  #phase: LockPhase = { kind: "idle" };

  constructor(deps: WakeLockControllerDeps) {
    this.#deps = deps;
    this.#armDelayMs = deps.armDelayMs ?? WAKE_LOCK_ARM_DELAY_MS;
    const { signal } = this.#abort;
    this.#deps.addVisibilityListener(() => {
      this.#handleVisibilityChange();
    }, signal);
    this.#deps.addPageHideListener(event => {
      this.#handlePageHide(event);
    }, signal);
    this.#deps.addPageShowListener(event => {
      this.#handlePageShow(event);
    }, signal);
  }

  public setActive(active: boolean): void {
    if (this.#disposed || this.#active === active) {
      return;
    }
    this.#active = active;
    if (active) {
      if (this.#deps.isDocumentVisible()) {
        this.#scheduleArm();
      }
      return;
    }
    this.#transitionToIdle();
  }

  public dispose(): void {
    if (this.#disposed) {
      return;
    }
    this.#disposed = true;
    this.#active = false;
    this.#transitionToIdle();
    this.#abort.abort();
  }

  #handleVisibilityChange(): void {
    if (this.#disposed) {
      return;
    }
    if (!this.#deps.isDocumentVisible()) {
      this.#transitionToIdle();
      return;
    }
    if (this.#active) {
      this.#scheduleArm();
    }
  }

  #handlePageHide(event: PageTransitionEventLike): void {
    if (this.#disposed) {
      return;
    }
    if (event.persisted) {
      this.#transitionToIdle();
      return;
    }
    this.dispose();
  }

  #handlePageShow(event: PageTransitionEventLike): void {
    if (this.#disposed || !event.persisted) {
      return;
    }
    if (this.#active && this.#deps.isDocumentVisible()) {
      this.#scheduleArm();
    }
  }

  #scheduleArm(): void {
    if (this.#phase.kind !== "idle") {
      return;
    }
    const timerId = this.#deps.scheduleTimeout(() => {
      if (this.#phase.kind !== "armed" || this.#phase.timerId !== timerId) {
        return;
      }
      void this.#acquire();
    }, this.#armDelayMs);
    this.#phase = { kind: "armed", timerId };
  }

  async #acquire(): Promise<void> {
    this.#generation += 1;
    const generation = this.#generation;
    this.#phase = { kind: "requesting", generation };
    try {
      const sentinel = await this.#deps.requestLock();
      this.#handleAcquireResolved(generation, sentinel);
    } catch {
      this.#handleAcquireRejected(generation);
    }
  }

  #handleAcquireRejected(generation: number): void {
    if (this.#phase.kind === "requesting" && this.#phase.generation === generation) {
      this.#phase = { kind: "idle" };
    }
  }

  #handleAcquireResolved(generation: number, sentinel: WakeLockSentinelLike): void {
    if (this.#phase.kind !== "requesting" || this.#phase.generation !== generation) {
      releaseSentinelSafely(sentinel);
      return;
    }
    if (!this.#deps.isDocumentVisible()) {
      this.#phase = { kind: "idle" };
      releaseSentinelSafely(sentinel);
      return;
    }
    const abort = new AbortController();
    this.#phase = { kind: "held", sentinel, abort };
    sentinel.addEventListener(
      "release",
      () => {
        if (this.#phase.kind === "held" && this.#phase.sentinel === sentinel) {
          this.#phase = { kind: "idle" };
          abort.abort();
        }
      },
      { signal: abort.signal },
    );
  }

  #transitionToIdle(): void {
    const previous = this.#phase;
    this.#phase = { kind: "idle" };
    switch (previous.kind) {
      case "idle":
      case "requesting": {
        return;
      }
      case "armed": {
        this.#deps.cancelTimeout(previous.timerId);
        return;
      }
      case "held": {
        previous.abort.abort();
        releaseSentinelSafely(previous.sentinel);
        return;
      }
    }
  }
}

function readBrowserWakeLock(): WakeLock | undefined {
  if (typeof navigator !== "object" || !("wakeLock" in navigator)) {
    return undefined;
  }
  const candidate: unknown = Reflect.get(navigator, "wakeLock");
  if (
    typeof candidate !== "object"
    || !candidate
    || typeof Reflect.get(candidate, "request") !== "function"
  ) {
    return undefined;
  }
  return navigator.wakeLock;
}

function releaseSentinelSafely(sentinel: WakeLockSentinelLike): void {
  if (!sentinel.released) {
    void sentinel.release().catch(ignoreWakeLockError);
  }
}

function ignoreWakeLockError(): void {
  // Expected when OS low-power policy or visibility changes revoke or deny wake lock.
}
