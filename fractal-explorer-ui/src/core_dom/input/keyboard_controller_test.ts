import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  CLIENT_RESET_VIEW,
  CLIENT_TRANSFORM_VIEW,
  type ClientMessage,
} from "../../core_protocol/protocol_api.ts";
import { type RenderTransport } from "../../core_protocol/render_transport.ts";
import { type Viewport } from "../viewport.ts";
import {
  type KeyboardStageMetrics,
  initializeKeyboardController,
  isDiagnosticsToggleEvent,
  isPresetsToggleEvent,
  isShortcutsToggleEvent,
  resolveKeyboardCommand,
} from "./keyboard_controller.ts";
import {
  FakeDomElement,
  createFakeListenerTarget,
  installFakeGlobals,
} from "./testing/fake_dom.ts";

const DEFAULT_STAGE: KeyboardStageMetrics = { width: 800, height: 600, scale: 2 };

function readDefaultStage(): KeyboardStageMetrics {
  return DEFAULT_STAGE;
}

void describe("resolveKeyboardCommand", () => {
  void it("matches unmodified R anywhere outside text inputs and Home outside settings controls", () => {
    assert.deepEqual(
      resolveKeyboardCommand(
        { key: "r", hasModifier: false, repeat: false, targetTagName: undefined },
        readDefaultStage,
      ),
      { type: CLIENT_RESET_VIEW },
    );
    assert.deepEqual(
      resolveKeyboardCommand(
        { key: "R", hasModifier: false, repeat: false, targetTagName: "BODY" },
        readDefaultStage,
      ),
      { type: CLIENT_RESET_VIEW },
    );
    assert.deepEqual(
      resolveKeyboardCommand(
        {
          key: "r",
          hasModifier: false,
          repeat: false,
          targetTagName: "BUTTON",
          isInsidePanel: true,
        },
        readDefaultStage,
      ),
      { type: CLIENT_RESET_VIEW },
    );
    assert.deepEqual(
      resolveKeyboardCommand(
        { key: "Home", hasModifier: false, repeat: false, targetTagName: "BODY" },
        readDefaultStage,
      ),
      { type: CLIENT_RESET_VIEW },
    );
    assert.equal(
      resolveKeyboardCommand(
        { key: "Escape", hasModifier: false, repeat: false, targetTagName: "BODY" },
        readDefaultStage,
      ),
      undefined,
    );
  });

  void it("maps Arrow pan, +/- zoom, and [/] rotation using stage metrics and allows key repeat", () => {
    // Stage 800x600 at scale 2 -> panStep = min(800, 600) * 0.1 * 2 = 120, center = (800, 600).
    assert.deepEqual(
      resolveKeyboardCommand(
        { key: "ArrowLeft", hasModifier: false, repeat: false, targetTagName: "BODY" },
        readDefaultStage,
      ),
      { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 120, dy: 0 } },
    );
    assert.deepEqual(
      resolveKeyboardCommand(
        { key: "ArrowRight", hasModifier: false, repeat: true, targetTagName: "BODY" },
        readDefaultStage,
      ),
      { type: CLIENT_TRANSFORM_VIEW, pan: { dx: -120, dy: 0 } },
    );
    assert.deepEqual(
      resolveKeyboardCommand(
        { key: "ArrowUp", hasModifier: false, repeat: false, targetTagName: "DIV" },
        readDefaultStage,
      ),
      { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 0, dy: 120 } },
    );
    assert.deepEqual(
      resolveKeyboardCommand(
        { key: "ArrowDown", hasModifier: false, repeat: false, targetTagName: "BODY" },
        readDefaultStage,
      ),
      { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 0, dy: -120 } },
    );

    // Fractional HiDPI scale rounds pan steps to exact integers (min 1 backing px on tiny stages).
    const fractionalPan = resolveKeyboardCommand(
      { key: "ArrowLeft", hasModifier: false, repeat: false, targetTagName: "BODY" },
      () => ({ width: 800, height: 601, scale: 1.25 }),
    );
    assert.deepEqual(fractionalPan, { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 75, dy: 0 } });
    const tinyStagePan = resolveKeyboardCommand(
      { key: "ArrowLeft", hasModifier: false, repeat: false, targetTagName: "BODY" },
      () => ({ width: 4, height: 4, scale: 0.5 }),
    );
    assert.deepEqual(tinyStagePan, { type: CLIENT_TRANSFORM_VIEW, pan: { dx: 1, dy: 0 } });

    const zoomIn = resolveKeyboardCommand(
      { key: "+", hasModifier: false, repeat: true, targetTagName: "BODY" },
      readDefaultStage,
    );
    assert.deepEqual(zoomIn, {
      type: CLIENT_TRANSFORM_VIEW,
      anchored: { anchorX: 800, anchorY: 600, logScale: Math.LN2 * 0.5 },
    });
    assert.deepEqual(
      resolveKeyboardCommand(
        { key: "=", hasModifier: false, repeat: false, targetTagName: "BODY" },
        readDefaultStage,
      ),
      zoomIn,
    );

    const zoomOut = resolveKeyboardCommand(
      { key: "-", hasModifier: false, repeat: false, targetTagName: "BODY" },
      readDefaultStage,
    );
    assert.deepEqual(zoomOut, {
      type: CLIENT_TRANSFORM_VIEW,
      anchored: { anchorX: 800, anchorY: 600, logScale: -Math.LN2 * 0.5 },
    });

    assert.deepEqual(
      resolveKeyboardCommand(
        { key: "[", hasModifier: false, repeat: true, targetTagName: "BODY" },
        readDefaultStage,
      ),
      {
        type: CLIENT_TRANSFORM_VIEW,
        anchored: { anchorX: 800, anchorY: 600, deltaRotation: -Math.PI / 12 },
      },
    );
    assert.deepEqual(
      resolveKeyboardCommand(
        { key: "]", hasModifier: false, repeat: false, targetTagName: "BODY" },
        readDefaultStage,
      ),
      {
        type: CLIENT_TRANSFORM_VIEW,
        anchored: { anchorX: 800, anchorY: 600, deltaRotation: Math.PI / 12 },
      },
    );

    // Zero-size stage suppresses degenerate navigation transforms while preserving Reset.
    assert.equal(
      resolveKeyboardCommand(
        { key: "ArrowRight", hasModifier: false, repeat: false, targetTagName: "BODY" },
        () => ({ width: 0, height: 0, scale: 1 }),
      ),
      undefined,
    );
  });

  void it("ignores modified, repeated reset, editable, form, button, and in-panel navigation key events", () => {
    for (const info of [
      { key: "r", hasModifier: true, repeat: false, targetTagName: "BODY" },
      { key: "Home", hasModifier: true, repeat: false, targetTagName: "BODY" },
      { key: "+", hasModifier: true, repeat: false, targetTagName: "BODY" },
      { key: "ArrowLeft", hasModifier: true, repeat: false, targetTagName: "BODY" },
      { key: "r", hasModifier: false, repeat: true, targetTagName: "BODY" },
      { key: "Home", hasModifier: false, repeat: true, targetTagName: "BODY" },
      { key: "r", hasModifier: false, repeat: false, targetTagName: "INPUT" },
      { key: "ArrowRight", hasModifier: false, repeat: false, targetTagName: "INPUT" },
      { key: "Home", hasModifier: false, repeat: false, targetTagName: "SELECT" },
      { key: "r", hasModifier: false, repeat: false, targetTagName: "TEXTAREA" },
      {
        key: "r",
        hasModifier: false,
        repeat: false,
        targetTagName: "DIV",
        isContentEditable: true,
      },
      { key: "Home", hasModifier: false, repeat: false, targetTagName: "DIV", isInsidePanel: true },
      {
        key: "ArrowUp",
        hasModifier: false,
        repeat: false,
        targetTagName: "DIV",
        isInsidePanel: true,
      },
      { key: "[", hasModifier: false, repeat: false, targetTagName: "DIV", isInsidePanel: true },
      { key: "Home", hasModifier: false, repeat: false, targetTagName: "BUTTON" },
      { key: "ArrowDown", hasModifier: false, repeat: false, targetTagName: "BUTTON" },
      { key: "+", hasModifier: false, repeat: false, targetTagName: "BUTTON" },
      { key: "]", hasModifier: false, repeat: false, targetTagName: "A" },
      { key: "r", hasModifier: false, repeat: false, targetTagName: "BODY", isModalOpen: true },
      {
        key: "ArrowLeft",
        hasModifier: false,
        repeat: false,
        targetTagName: "BODY",
        isModalOpen: true,
      },
    ]) {
      assert.equal(resolveKeyboardCommand(info, readDefaultStage), undefined);
    }
  });

  void it("matches unmodified non-repeat ? outside editable targets even while a modal is open", () => {
    assert.equal(
      isShortcutsToggleEvent({
        key: "?",
        hasModifier: false,
        repeat: false,
        targetTagName: "BODY",
        isModalOpen: false,
      }),
      true,
    );
    assert.equal(
      isShortcutsToggleEvent({
        key: "?",
        hasModifier: false,
        repeat: false,
        targetTagName: "DIALOG",
        isModalOpen: true,
      }),
      true,
    );
    for (const info of [
      { key: "?", hasModifier: true, repeat: false, targetTagName: "BODY" },
      { key: "?", hasModifier: false, repeat: true, targetTagName: "BODY" },
      { key: "?", hasModifier: false, repeat: false, targetTagName: "INPUT" },
      { key: "?", hasModifier: false, repeat: false, targetTagName: "TEXTAREA" },
      {
        key: "?",
        hasModifier: false,
        repeat: false,
        targetTagName: "DIV",
        isContentEditable: true,
      },
    ]) {
      assert.equal(isShortcutsToggleEvent(info), false);
    }
  });

  void it("matches unmodified non-repeat P outside editable targets and open modals", () => {
    assert.equal(
      isPresetsToggleEvent({
        key: "p",
        hasModifier: false,
        repeat: false,
        targetTagName: "BODY",
        isModalOpen: false,
      }),
      true,
    );
    assert.equal(
      isPresetsToggleEvent({
        key: "P",
        hasModifier: false,
        repeat: false,
        targetTagName: "BUTTON",
        isInsidePanel: true,
      }),
      true,
    );
    for (const info of [
      { key: "p", hasModifier: true, repeat: false, targetTagName: "BODY" },
      { key: "p", hasModifier: false, repeat: true, targetTagName: "BODY" },
      { key: "p", hasModifier: false, repeat: false, targetTagName: "INPUT" },
      { key: "p", hasModifier: false, repeat: false, targetTagName: "BODY", isModalOpen: true },
    ]) {
      assert.equal(isPresetsToggleEvent(info), false);
    }
  });

  void it("matches unmodified non-repeat D outside editable targets and open modals", () => {
    assert.equal(
      isDiagnosticsToggleEvent({
        key: "d",
        hasModifier: false,
        repeat: false,
        targetTagName: "BODY",
        isModalOpen: false,
      }),
      true,
    );
    assert.equal(
      isDiagnosticsToggleEvent({
        key: "D",
        hasModifier: false,
        repeat: false,
        targetTagName: "BUTTON",
        isInsidePanel: true,
      }),
      true,
    );
    for (const info of [
      { key: "d", hasModifier: true, repeat: false, targetTagName: "BODY" },
      { key: "d", hasModifier: false, repeat: true, targetTagName: "BODY" },
      { key: "d", hasModifier: false, repeat: false, targetTagName: "INPUT" },
      { key: "d", hasModifier: false, repeat: false, targetTagName: "BODY", isModalOpen: true },
    ]) {
      assert.equal(isDiagnosticsToggleEvent(info), false);
    }
  });

  void it("wires keydown to stage metrics, dispatches commands, and aborts listener on dispose", () => {
    const globalListeners = createFakeListenerTarget();
    const restore = installFakeGlobals([
      ["Element", FakeDomElement],
      ["HTMLElement", FakeDomElement],
      ["addEventListener", globalListeners.addEventListener],
    ]);
    try {
      const sent: ClientMessage[] = [];
      const transport: RenderTransport = {
        sendClientMessage: message => {
          sent.push(message);
        },
        sendOverlayResize: () => {},
        sendIndicatorSettings: () => {},
      };
      let rectReads = 0;
      const fakeStage = {
        getBoundingClientRect: () => {
          rectReads += 1;
          return { left: 0, top: 0, width: 1_000, height: 500 };
        },
      } as unknown as HTMLElement;
      const fakeViewport = {
        getScale: () => 2,
      } as unknown as Viewport;

      let shortcutToggles = 0;
      let presetToggles = 0;
      let diagnosticsToggles = 0;
      let resetCount = 0;
      let modalOpen = false;
      const dispose = initializeKeyboardController(transport, fakeStage, fakeViewport, {
        isModalOpen: () => modalOpen,
        onResetView: () => {
          resetCount += 1;
        },
        onTogglePresets: () => {
          presetToggles += 1;
        },
        onToggleDiagnostics: () => {
          diagnosticsToggles += 1;
        },
        onToggleShortcuts: () => {
          shortcutToggles += 1;
          modalOpen = !modalOpen;
        },
      });
      assert.equal(globalListeners.listeners.size, 1);
      const dispatch = globalListeners.listeners.get("keydown");
      assert.ok(dispatch);

      let prevented = 0;
      dispatch({
        key: "]",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("BODY"),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      assert.equal(rectReads, 1);
      // Reset, non-navigation, in-panel, and modified key events must skip stage layout reads.
      dispatch({
        key: "r",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("BODY"),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      dispatch({
        key: "p",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("BODY"),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      dispatch({
        key: "d",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("BODY"),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      dispatch({
        key: "?",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("BODY"),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      // While the shortcuts modal is open, canvas reset, presets/diagnostics toggles, and
      // navigation stay suppressed, while ? still toggles the modal closed.
      dispatch({
        key: "p",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("BODY"),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      dispatch({
        key: "d",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("BODY"),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      dispatch({
        key: "r",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("BODY"),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      dispatch({
        key: "?",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("BODY"),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      assert.equal(shortcutToggles, 2);
      assert.equal(modalOpen, false);
      dispatch({
        key: "Escape",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("BODY"),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      dispatch({
        key: "ArrowRight",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("DIV", { insidePanel: true }),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      dispatch({
        key: "]",
        ctrlKey: true,
        metaKey: false,
        altKey: false,
        repeat: false,
        target: new FakeDomElement("BODY"),
        preventDefault: (): void => {
          prevented += 1;
        },
      });
      assert.equal(rectReads, 1);
      assert.equal(prevented, 6);
      assert.equal(presetToggles, 1);
      assert.equal(diagnosticsToggles, 1);
      assert.equal(resetCount, 1);
      assert.deepEqual(sent, [
        {
          type: CLIENT_TRANSFORM_VIEW,
          anchored: { anchorX: 1_000, anchorY: 500, deltaRotation: Math.PI / 12 },
        },
      ]);

      dispose();
      assert.equal(globalListeners.listeners.size, 0);
    } finally {
      restore();
    }
  });
});
