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
  WORKER_RENDER_STATUS,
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

interface ScheduledTimer {
  readonly id: number;
  readonly delayMs: number;
  readonly callback: () => void;
  canceled: boolean;
}

function requireById(byId: ReadonlyMap<string, FakeElement>, id: string): FakeElement {
  const element = byId.get(id);
  assert.ok(element, `Expected element #${id}`);
  return element;
}

function assertStatusBarAndDiagnosticsSmoke(
  documentRoot: FakeElement,
  diagnosticsButton: FakeElement,
  worker: FakeWorker,
  sampleInit: ServerInit,
  timers: readonly ScheduledTimer[],
): void {
  const statusBar = documentRoot.querySelector("#status-bar");
  const statusNotice = documentRoot.querySelector(".status-bar-notice");
  const diagnosticsPanel = documentRoot.querySelector("#diagnostics-panel");
  assert.ok(statusBar && statusNotice && diagnosticsPanel);
  assert.equal(statusNotice.classList.has("hidden"), true);
  assert.equal(diagnosticsPanel.classList.has("hidden"), true);
  worker.emitMessage({ type: SERVER_CONNECTION_STATUS, status: CONNECTION_SUPERSEDED });
  assert.equal(statusBar.classList.has("hidden"), false);
  assert.equal(statusNotice.classList.has("hidden"), false);
  worker.emitMessage(sampleInit);
  assert.equal(statusNotice.classList.has("hidden"), true);

  worker.emitMessage({
    type: WORKER_RENDER_STATUS,
    progress: {
      phase: "progress",
      active: false,
      passIndex: 6,
      completedPasses: 0b111_1111,
      enabledPasses: 0b111_1111,
      passProgress: [255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0],
    },
    viewport: {
      pose: {
        centerX: -0.6,
        centerY: 0,
        scaleInv: 3.1 / 1_000,
        rotation: 0,
      },
      width: 1_000,
      height: 1_000,
    },
  });
  const meter = statusBar.querySelector(".status-bar-meter");
  const percent = statusBar.querySelector(".status-bar-percent");
  assert.ok(meter && percent);
  assert.equal(statusBar.querySelectorAll(".status-bar-tier").length, 7);
  assert.equal(meter.classList.has("auto-hidden"), false);
  assert.equal(percent.textContent, "");
  assert.equal(percent.classList.has("hidden"), true);

  // Settle-hold timer fires and hides the standalone progress bar cleanly.
  const settleTimer = timers.at(-1);
  assert.ok(settleTimer);
  assert.equal(settleTimer.delayMs, 600);
  assert.equal(settleTimer.canceled, false);
  settleTimer.callback();
  assert.equal(meter.classList.has("auto-hidden"), true);

  // Opening Diagnostics reveals complex Center, Scale, Angle, Resolution, and per-pass badges.
  diagnosticsButton.dispatch("click");
  assert.equal(diagnosticsPanel.classList.has("hidden"), false);
  assert.equal(diagnosticsButton.classList.has("active"), true);
  assert.equal(
    diagnosticsPanel.querySelector(".diagnostics-center")?.textContent,
    "-0.600 + 0.000i",
  );
  assert.equal(diagnosticsPanel.querySelector(".diagnostics-scale")?.textContent, "3.10");
  assert.equal(diagnosticsPanel.querySelector(".diagnostics-rotation")?.textContent, "0.0°");
  assert.equal(
    diagnosticsPanel.querySelector(".diagnostics-resolution")?.textContent,
    "1000 × 1000",
  );
  assert.equal(
    diagnosticsPanel.querySelector(".diagnostics-render-status")?.textContent,
    "Ready at 1x",
  );
  const passNodes = diagnosticsPanel.querySelectorAll(".diagnostics-pass");
  assert.equal(passNodes.length, 7);
  assert.equal(
    passNodes.every(node => node.style.getPropertyValue("--pass-progress") === "100.0%"),
    true,
  );
  diagnosticsButton.dispatch("click");
  assert.equal(diagnosticsPanel.classList.has("hidden"), true);
  assert.equal(diagnosticsButton.classList.has("active"), false);
}

void describe("Oxc production server main smoke tests", () => {
  void it("executes the Oxc-minified main bundle with real booleans and idempotent SERVER_INIT reconciliation", async () => {
    const { documentRoot, byId } = buildMinimalDom();
    const documentElement = new FakeElement("html");
    const workers: FakeWorker[] = [];
    const timers: ScheduledTimer[] = [];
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
    Object.defineProperty(fakeDocument, "createElementNS", {
      value: (_namespace: string, tag: string): FakeElement => new FakeElement(tag),
    });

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
          "setTimeout",
          (callback: () => void, delayMs = 0): number => {
            const id = timers.length + 1;
            timers.push({ id, delayMs, callback, canceled: false });
            return id;
          },
        ],
        [
          "clearTimeout",
          (id: number): void => {
            const entry = timers.find(item => item.id === id);
            if (entry) entry.canceled = true;
          },
        ],
        [
          "addEventListener",
          (): void => {
            // No-op in minimal window shim.
          },
        ],
        [
          "matchMedia",
          (): { readonly matches: boolean; addEventListener: () => void } => ({
            matches: false,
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

        const fractalSettings = requireById(byId, "fractal-settings");
        const fractalParameters = requireById(byId, "fractal-parameters");
        const overlayLiveSettings = requireById(byId, "overlay-live-settings");
        const presetsButton = requireById(byId, "presets-button");
        const diagnosticsButton = requireById(byId, "diagnostics-button");
        const resetButton = requireById(byId, "reset-view-button");
        const helpButton = requireById(byId, "help-button");

        const controlsAfterFirstInit = fractalSettings.children.length;
        const parametersAfterFirstInit = fractalParameters.children.length;
        const messagesAfterFirstInit = worker.postedMessages.length;
        assert.ok(controlsAfterFirstInit > 0);
        assert.ok(parametersAfterFirstInit > 0);
        assert.equal(fractalParameters.classList.has("hidden"), true);
        assert.equal(documentElement.style.getPropertyValue("--color-bg-opacity"), "50%");
        assert.equal(documentElement.style.getPropertyValue("--panel-blur"), "4px");
        assert.equal(documentElement.style.getPropertyValue("--panel-text-shadow-opacity"), "80%");
        assert.equal(documentElement.style.getPropertyValue("--panel-border-opacity"), "20%");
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
        assert.equal(fractalParameters.children.length, parametersAfterFirstInit);
        assert.equal(fractalParameters.classList.has("hidden"), false);
        assert.equal(worker.postedMessages.length, messagesAfterFirstInit);
        const fractalSelect = fractalSettings.querySelector("select");
        assert.ok(fractalSelect);
        assert.equal(fractalSelect.value, FRACTAL_JULIA);

        // Toggle Worker Cursors checkbox to verify Oxc did not rewrite booleans to integers (1/0).
        const checkboxes = overlayLiveSettings.querySelectorAll("input");
        const renderIndicatorCheckbox = checkboxes[0];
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
        assert.equal(fractalParameters.classList.has("hidden"), true);

        assertStatusBarAndDiagnosticsSmoke(
          documentRoot,
          diagnosticsButton,
          worker,
          sampleInit,
          timers,
        );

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

        assert.equal(presetsPanel.querySelector(".panel-close"), undefined);
        presetsButton.dispatch("click");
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
