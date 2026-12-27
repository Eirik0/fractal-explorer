import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  CLIENT_RESET_VIEW,
  CLIENT_SET_VIEW,
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  type ServerInit,
} from "../../src/core_protocol/protocol_api.ts";
import {
  WORKER_CLIENT_MESSAGE,
  WORKER_INDICATOR_SETTINGS,
  WORKER_INIT,
  type WorkerIndicatorSettings,
} from "../../src/core_worker/worker_api.ts";
import {
  CONNECTION_SUPERSEDED,
  SERVER_CONNECTION_STATUS,
  SERVER_WORKER_VISIBILITY,
} from "../../src/server/workers/client_api.ts";
import { createSampleServerInit, findBuiltAssetUrl } from "./testing/bundle_assets.ts";
import { FakeElement, buildMinimalDom } from "./testing/fake_dom.ts";
import { FakeWorker } from "./testing/fake_transport.ts";
import { withPatchedGlobals } from "./testing/global_patch.ts";

function assertInitialTabAccessibility(documentRoot: FakeElement): void {
  const [generalTab, fractalTab] = documentRoot.querySelectorAll(".tab-button");
  assert.ok(generalTab && fractalTab);
  assert.equal(fractalTab.getAttribute("aria-selected"), "true");
  assert.equal(fractalTab.tabIndex, 0);
  assert.equal(generalTab.tabIndex, -1);
}

void describe("Oxc production server main smoke tests", () => {
  void it("executes the Oxc-minified main bundle with real booleans and idempotent SERVER_INIT reconciliation", async () => {
    const { documentRoot, byId } = buildMinimalDom();
    const documentElement = new FakeElement("html");
    const workers: FakeWorker[] = [];
    const fakeDocument = {
      body: documentRoot,
      documentElement,
      activeElement: documentRoot,
      visibilityState: "visible",
      addEventListener: (): void => {},
      createElement: (tag: string): FakeElement => new FakeElement(tag),
      querySelector: (selector: string): FakeElement | undefined =>
        documentRoot.querySelector(selector),
      querySelectorAll: (selector: string): FakeElement[] =>
        documentRoot.querySelectorAll(selector),
    };

    class CapturingWorker extends FakeWorker {
      constructor() {
        super();
        workers.push(this);
      }
    }

    await withPatchedGlobals(
      [
        ["document", fakeDocument],
        ["HTMLElement", FakeElement],
        ["Worker", CapturingWorker],
        ["devicePixelRatio", 2],
        ["innerWidth", 800],
        ["innerHeight", 600],
        [
          "addEventListener",
          (): void => {
            // No-op in minimal window shim.
          },
        ],
        [
          "matchMedia",
          (): { addEventListener: () => void } => ({
            addEventListener: (): void => {
              // No-op in minimal matchMedia shim.
            },
          }),
        ],
      ],
      async () => {
        const mainHref = findBuiltAssetUrl("index-", ".js").href;
        await import(`${mainHref}?smoke=main`);

        assert.equal(workers.length, 1);
        const worker = workers[0];
        assert.ok(worker);
        assert.equal(worker.postedMessages.length, 2);
        assert.equal(worker.postedMessages[0]?.type, SERVER_WORKER_VISIBILITY);
        assert.equal(worker.postedMessages[1]?.type, WORKER_INIT);

        const sampleInit = createSampleServerInit();
        worker.emitMessage(sampleInit);

        const fractalSettings = byId.get("fractal-settings");
        const overlaySettings = byId.get("overlay-settings");
        const presetsButton = byId.get("presets-button");
        const resetButton = byId.get("reset-view-button");
        const helpButton = byId.get("help-button");
        assert.ok(fractalSettings && overlaySettings && presetsButton && resetButton && helpButton);

        const controlsAfterFirstInit = fractalSettings.children.length;
        const messagesAfterFirstInit = worker.postedMessages.length;
        assert.ok(controlsAfterFirstInit > 0);
        assert.equal(documentElement.style.getPropertyValue("--color-bg-opacity"), "80%");
        assertInitialTabAccessibility(documentRoot);

        // A second SERVER_INIT must reconcile updated server state idempotently without duplicating DOM or echoing messages.
        const updatedInit: ServerInit = {
          ...sampleInit,
          fractal: { fractal: FRACTAL_JULIA, cx: -0.4, cy: 0.6 },
          palette: [
            { r: 10, g: 20, b: 30, steps: 16 },
            { r: 40, g: 50, b: 60, steps: 24 },
          ],
        };
        worker.emitMessage(updatedInit);
        assert.equal(fractalSettings.children.length, controlsAfterFirstInit);
        assert.equal(worker.postedMessages.length, messagesAfterFirstInit);
        const fractalSelect = fractalSettings.querySelector("select");
        assert.ok(fractalSelect);
        assert.equal(fractalSelect.value, FRACTAL_JULIA);

        // Toggle an overlay checkbox to verify Oxc did not rewrite booleans to integers (1/0).
        const checkboxes = overlaySettings.querySelectorAll("input");
        const renderIndicatorCheckbox = checkboxes[1];
        assert.ok(renderIndicatorCheckbox);
        renderIndicatorCheckbox.checked = true;
        renderIndicatorCheckbox.dispatch("change");

        const indicatorMessage = worker.postedMessages.find(
          (message): message is WorkerIndicatorSettings =>
            message.type === WORKER_INDICATOR_SETTINGS,
        );
        assert.ok(indicatorMessage);
        assert.equal(typeof indicatorMessage.highContrast, "boolean");
        assert.equal(typeof indicatorMessage.renderIndicator, "boolean");
        assert.equal(typeof indicatorMessage.splitIndicator, "boolean");
        assert.equal(typeof indicatorMessage.completionIndicator, "boolean");
        assert.equal(indicatorMessage.highContrast, false);
        assert.equal(indicatorMessage.renderIndicator, true);
        assert.equal(indicatorMessage.splitIndicator, false);
        assert.equal(indicatorMessage.completionIndicator, false);

        // A subsequent SERVER_INIT must preserve client-local overlay preferences.
        worker.emitMessage(sampleInit);
        assert.equal(renderIndicatorCheckbox.checked, true);
        assert.equal(fractalSelect.value, FRACTAL_MANDELBROT);

        // Connection status pill reveals on tab takeover and hides cleanly on reconnect ServerInit.
        const statusPill = documentRoot.querySelector(".status-pill");
        assert.ok(statusPill);
        assert.equal(statusPill.classList.has("hidden"), true);
        worker.emitMessage({ type: SERVER_CONNECTION_STATUS, status: CONNECTION_SUPERSEDED });
        assert.equal(statusPill.classList.has("hidden"), false);
        worker.emitMessage(sampleInit);
        assert.equal(statusPill.classList.has("hidden"), true);

        const shortcutsDialog = documentRoot.querySelector("#shortcuts-dialog");
        assert.ok(shortcutsDialog);
        assert.equal(shortcutsDialog.open, false);
        helpButton.dispatch("click");
        assert.equal(shortcutsDialog.open, true);
        shortcutsDialog.dispatch("click", { target: shortcutsDialog });
        assert.equal(shortcutsDialog.open, false);

        const presetsPanel = documentRoot.querySelector("#presets-panel");
        assert.ok(presetsPanel);
        assert.equal(presetsPanel.classList.has("hidden"), true);
        const presetThumbnails = presetsPanel.querySelectorAll(".preset-thumbnail");
        assert.equal(presetThumbnails.length, 2);
        assert.equal(
          presetThumbnails[0]?.getAttribute("src"),
          findBuiltAssetUrl("seahorse_valley-", ".png").href,
        );
        assert.equal(
          presetThumbnails[1]?.getAttribute("src"),
          findBuiltAssetUrl("julia_spiral_galaxy-", ".png").href,
        );
        presetsButton.dispatch("click");
        assert.equal(presetsPanel.classList.has("hidden"), false);

        const firstPresetCard = presetsPanel.querySelector(".preset-card");
        assert.ok(firstPresetCard);
        firstPresetCard.dispatch("click");
        assert.equal(presetsPanel.classList.has("hidden"), false);
        assert.deepEqual(worker.postedMessages.at(-1), {
          type: WORKER_CLIENT_MESSAGE,
          payload: {
            seq: 2,
            command: {
              type: CLIENT_SET_VIEW,
              centerX: -0.745_428,
              centerY: 0.113_009,
              span: 6.0e-4,
              rotation: 0,
            },
          },
        });

        const presetsCloseButton = presetsPanel.querySelector(".panel-close");
        assert.ok(presetsCloseButton);
        presetsCloseButton.dispatch("click");
        assert.equal(presetsPanel.classList.has("hidden"), true);

        resetButton.dispatch("click");
        assert.deepEqual(worker.postedMessages.at(-1), {
          type: WORKER_CLIENT_MESSAGE,
          payload: { seq: 3, command: { type: CLIENT_RESET_VIEW } },
        });
      },
    );
  });
});
