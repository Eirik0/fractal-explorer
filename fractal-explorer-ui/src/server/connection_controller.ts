import { type PersistentActionNotice } from "../core_dom/hud/status_alerts_dom.ts";
import {
  CONNECTION_DISCONNECTED,
  CONNECTION_RECONNECTING,
  CONNECTION_SUPERSEDED,
  SERVER_CONNECTION_STATUS,
  SERVER_WORKER_RECONNECT,
  SERVER_WORKER_VISIBILITY,
  type ServerConnectionState,
  type ServerConnectionStatus,
  type ServerWorkerReconnect,
  type ServerWorkerVisibility,
} from "./workers/client_api.ts";

export const RECONNECT_BADGE_DELAY_MS = 300;

export interface ConnectionControllerDeps {
  readonly postReconnect: (force: boolean) => void;
  readonly postVisibility: (visible: boolean) => void;
  readonly scheduleTimeout: (callback: () => void, delayMs: number) => number;
  readonly cancelTimeout: (id: number) => void;
  readonly notice: PersistentActionNotice;
}

export class ServerConnectionController {
  readonly #deps: ConnectionControllerDeps;

  #status: ServerConnectionState | undefined = undefined;
  #badgeVisible = false;
  #badgeDelayTimer: number | undefined = undefined;

  constructor(deps: ConnectionControllerDeps) {
    this.#deps = deps;
  }

  public applyStatus(status: ServerConnectionState): void {
    this.#status = status;
    switch (status) {
      case CONNECTION_SUPERSEDED: {
        this.#showBadge("Paused — active in another tab", "Reconnect");
        return;
      }
      case CONNECTION_DISCONNECTED: {
        this.#showBadge("Server disconnected", "Reconnect");
        return;
      }
      case CONNECTION_RECONNECTING: {
        if (this.#badgeVisible) {
          this.#showBadge("Reconnecting…", "Retry now");
          return;
        }
        this.#badgeDelayTimer ??= this.#deps.scheduleTimeout(() => {
          this.#badgeDelayTimer = undefined;
          if (this.#status === CONNECTION_RECONNECTING) {
            this.#showBadge("Reconnecting…", "Retry now");
          }
        }, RECONNECT_BADGE_DELAY_MS);
        return;
      }
    }
  }

  public handleConnected(): void {
    this.#clearBadgeDelay();
    this.#status = undefined;
    this.#badgeVisible = false;
    this.#deps.notice.hide();
  }

  public handleVisibilityChange(visible: boolean): void {
    this.#deps.postVisibility(visible);
  }

  public handleFocus(): void {
    if (this.#status !== undefined) {
      this.#deps.postReconnect(true);
    }
  }

  public handleOnline(): void {
    if (this.#status !== undefined && this.#status !== CONNECTION_SUPERSEDED) {
      this.#deps.postReconnect(false);
    }
  }

  public handleActionClick(): void {
    this.#deps.postReconnect(true);
  }

  #showBadge(text: string, actionLabel: string): void {
    this.#clearBadgeDelay();
    this.#badgeVisible = true;
    this.#deps.notice.show(text, actionLabel);
  }

  #clearBadgeDelay(): void {
    if (this.#badgeDelayTimer !== undefined) {
      this.#deps.cancelTimeout(this.#badgeDelayTimer);
      this.#badgeDelayTimer = undefined;
    }
  }
}

export function parseConnectionStatus(data: unknown): ServerConnectionStatus | undefined {
  if (typeof data !== "object" || !data || !("type" in data)) {
    return undefined;
  }
  if (data.type !== SERVER_CONNECTION_STATUS || !("status" in data)) {
    return undefined;
  }
  const { status } = data;
  if (
    status === CONNECTION_RECONNECTING
    || status === CONNECTION_DISCONNECTED
    || status === CONNECTION_SUPERSEDED
  ) {
    return { type: SERVER_CONNECTION_STATUS, status };
  }
  return undefined;
}

export function createReconnectMessage(force: boolean): ServerWorkerReconnect {
  return { type: SERVER_WORKER_RECONNECT, force };
}

export function createVisibilityMessage(visible: boolean): ServerWorkerVisibility {
  return { type: SERVER_WORKER_VISIBILITY, visible };
}
