import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { type ActionStatusPill } from "../core_dom/status_pill_dom.ts";
import {
  RECONNECT_BADGE_DELAY_MS,
  ServerConnectionController,
  parseConnectionStatus,
} from "./connection_controller.ts";
import {
  CONNECTION_DISCONNECTED,
  CONNECTION_RECONNECTING,
  CONNECTION_SUPERSEDED,
  SERVER_CONNECTION_STATUS,
} from "./workers/client_api.ts";

interface RecordedTimer {
  readonly id: number;
  readonly delayMs: number;
  readonly callback: () => void;
  canceled: boolean;
}

function createHarness() {
  const reconnects: boolean[] = [];
  const visibilities: boolean[] = [];
  const shows: { readonly text: string; readonly actionLabel: string }[] = [];
  const timers: RecordedTimer[] = [];
  let hideCalls = 0;
  let nextTimerId = 1;

  const pill: ActionStatusPill = {
    element: {} as unknown as HTMLDivElement,
    show: (text, actionLabel) => {
      shows.push({ text, actionLabel });
    },
    hide: () => {
      hideCalls += 1;
    },
  };

  const controller = new ServerConnectionController({
    postReconnect: force => {
      reconnects.push(force);
    },
    postVisibility: visible => {
      visibilities.push(visible);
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
    pill,
  });

  return {
    controller,
    reconnects,
    visibilities,
    shows,
    timers,
    getHideCalls: () => hideCalls,
  };
}

void describe("ServerConnectionController", () => {
  void it("debounces transient reconnecting badge by 300 ms and cancels early on reconnect", () => {
    const harness = createHarness();
    harness.controller.applyStatus(CONNECTION_RECONNECTING);
    assert.equal(harness.shows.length, 0);
    assert.equal(harness.timers.length, 1);
    const firstTimer = harness.timers[0];
    assert.ok(firstTimer);
    assert.equal(firstTimer.delayMs, RECONNECT_BADGE_DELAY_MS);

    // Connected before 300 ms cancels the debounce timer without ever showing the pill.
    harness.controller.handleConnected();
    assert.equal(firstTimer.canceled, true);
    assert.equal(harness.shows.length, 0);
    assert.equal(harness.getHideCalls(), 1);

    // Reconnecting longer than 300 ms reveals the badge once the debounce timer fires.
    harness.controller.applyStatus(CONNECTION_RECONNECTING);
    const secondTimer = harness.timers[1];
    assert.ok(secondTimer && !secondTimer.canceled);
    secondTimer.callback();
    assert.deepEqual(harness.shows, [{ text: "Reconnecting…", actionLabel: "Retry now" }]);
  });

  void it("shows superseded and disconnected badges immediately and gates focus/online/click reconnects", () => {
    const harness = createHarness();

    // While connected, focus and online are no-ops.
    harness.controller.handleFocus();
    harness.controller.handleOnline();
    assert.deepEqual(harness.reconnects, []);

    // Superseded reveals immediately, ignores online, and forces reconnect on focus or button click.
    harness.controller.applyStatus(CONNECTION_SUPERSEDED);
    assert.deepEqual(harness.shows.at(-1), {
      text: "Paused — active in another tab",
      actionLabel: "Reconnect",
    });
    harness.controller.handleOnline();
    assert.deepEqual(harness.reconnects, []);
    harness.controller.handleFocus();
    harness.controller.handleActionClick();
    assert.deepEqual(harness.reconnects, [true, true]);

    // Disconnected reveals immediately and forwards non-forced online reconnect.
    harness.controller.applyStatus(CONNECTION_DISCONNECTED);
    assert.deepEqual(harness.shows.at(-1), {
      text: "Server disconnected",
      actionLabel: "Reconnect",
    });
    harness.controller.handleOnline();
    assert.deepEqual(harness.reconnects, [true, true, false]);

    // Visibility changes forward cleanly.
    harness.controller.handleVisibilityChange(false);
    harness.controller.handleVisibilityChange(true);
    assert.deepEqual(harness.visibilities, [false, true]);
  });

  void it("parses integer-tagged SERVER_CONNECTION_STATUS messages without colliding with string ServerMessage tags", () => {
    assert.deepEqual(
      parseConnectionStatus({ type: SERVER_CONNECTION_STATUS, status: CONNECTION_SUPERSEDED }),
      { type: SERVER_CONNECTION_STATUS, status: CONNECTION_SUPERSEDED },
    );
    assert.equal(parseConnectionStatus({ type: "1", status: CONNECTION_SUPERSEDED }), undefined);
    assert.equal(
      parseConnectionStatus({ type: SERVER_CONNECTION_STATUS, status: "other" }),
      undefined,
    );
  });
});
