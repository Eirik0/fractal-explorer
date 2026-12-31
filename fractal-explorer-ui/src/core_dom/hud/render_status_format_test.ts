import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as fc from "fast-check";

import { PASS_COUNT } from "../../core_protocol/protocol_api.ts";
import {
  formatRenderProgress,
  formatRenderStatus,
  formatViewReadout,
} from "./render_status_format.ts";

const MANDELBROT_SPAN = 3.1;
const JULIA_SPAN = 3.2;

void describe("render_status pure formatting", () => {
  void it("formats empty, restarting, active multi-tier, paused, and settled render states", () => {
    const idleEmpty = formatRenderProgress({ phase: "empty", active: false });
    assert.equal(idleEmpty.active, false);
    assert.equal(idleEmpty.centerLabel, "Idle");

    const preFrame = formatRenderProgress({ phase: "empty", active: true });
    assert.equal(preFrame.active, true);
    assert.equal(preFrame.tiers.length, 0);
    assert.equal(preFrame.centerLabel, "Rendering…");
    assert.equal(preFrame.settled, false);

    // formatRenderStatus preserves viewport telemetry beside formatted progress.
    const statusViewport = {
      pose: { centerX: -0.6, centerY: 0, scaleInv: MANDELBROT_SPAN / 1_000, rotation: 0 },
      width: 1_000,
      height: 1_000,
    };
    const formattedStatus = formatRenderStatus({
      progress: { phase: "restarting", active: true, enabledPasses: 0x3ff },
      viewport: statusViewport,
    });
    assert.equal(formattedStatus.progress.active, true);
    assert.equal(formattedStatus.viewport, statusViewport);

    // Idle-to-active restart (phase="restarting" with enabledPasses > 0) renders 0% tiers instead
    // of flashing "Rendering…" without needing a dummy passProgress array.
    const idleToActiveRestart = formatRenderProgress({
      phase: "restarting",
      active: true,
      enabledPasses: 0x3ff,
    });
    assert.equal(idleToActiveRestart.tiers.length, 10);
    assert.equal(idleToActiveRestart.overallPercent, 0);
    assert.equal(idleToActiveRestart.centerLabel, "0%");
    assert.equal(idleToActiveRestart.ariaValueText, "Rendering");
    assert.equal(idleToActiveRestart.settled, false);
    assert.equal(
      idleToActiveRestart.tiers.every(tier => tier.percent === 0),
      true,
    );

    // Disconnecting during restart keeps the state unsettled and pauses at 0%.
    const pausedRestart = formatRenderProgress({
      phase: "restarting",
      active: false,
      enabledPasses: 0x3ff,
    });
    assert.equal(pausedRestart.active, false);
    assert.equal(pausedRestart.tiers.length, 10);
    assert.equal(pausedRestart.overallPercent, 0);
    assert.equal(pausedRestart.centerLabel, "Paused (0%)");
    assert.equal(pausedRestart.ariaValueText, "Paused at 0%");
    assert.equal(pausedRestart.settled, false);

    // Pipelined drag without supersampling: a completed prior-sequence 1x frame while a newer
    // command is still in flight must format as "Rendering 1x" rather than a "1x → 1x" self-arrow.
    const pipelinedNoSupersampling = formatRenderProgress({
      phase: "progress",
      active: true,
      passIndex: 6,
      completedPasses: 0b111_1111,
      enabledPasses: 0b111_1111,
      passProgress: [255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0],
    });
    assert.equal(pipelinedNoSupersampling.overallPercent, 99);
    assert.equal(pipelinedNoSupersampling.ariaValueText, "99% — Rendering 1x");

    // Active render transitioning from 1/4 -> 1x with concurrent progress on 4x.
    const refiningCoarseToNative = formatRenderProgress({
      phase: "progress",
      active: true,
      passIndex: 6,
      completedPasses: 0b11_1111,
      enabledPasses: 0b1111_1111,
      passProgress: [255, 255, 255, 255, 255, 255, 128, 64, 0, 0, 0, 0, 0],
    });
    assert.equal(refiningCoarseToNative.tiers.length, 8);
    const nativeTier = refiningCoarseToNative.tiers[6];
    const supersampleTier = refiningCoarseToNative.tiers[7];
    assert.ok(nativeTier && supersampleTier);
    assert.equal(nativeTier.label, "1x");
    assert.equal(nativeTier.percent, 50);
    assert.equal(supersampleTier.label, "4x");
    assert.equal(supersampleTier.percent, 25);
    assert.match(refiningCoarseToNative.ariaValueText, /1\/4 → 1x$/u);
    assert.equal(refiningCoarseToNative.settled, false);

    // Active supersampling pass (16x) labels Refining 16x and never shows 100% while active.
    const refiningSupersample = formatRenderProgress({
      phase: "progress",
      active: true,
      passIndex: 8,
      completedPasses: 0b1111_1111,
      enabledPasses: 0b1_1111_1111,
      passProgress: [255, 255, 255, 255, 255, 255, 255, 255, 254, 0, 0, 0, 0],
    });
    assert.equal(refiningSupersample.overallPercent, 99);
    assert.equal(refiningSupersample.centerLabel, "99%");
    assert.equal(refiningSupersample.ariaValueText, "99% — Refining 16x");

    // Paused mid-render (e.g., socket closed) shows Paused (%) rather than Ready.
    const paused = formatRenderProgress({
      phase: "progress",
      active: false,
      passIndex: 8,
      completedPasses: 0b1111_1111,
      enabledPasses: 0b1_1111_1111,
      passProgress: [255, 255, 255, 255, 255, 255, 255, 255, 128, 0, 0, 0, 0],
    });
    assert.equal(paused.settled, false);
    assert.match(paused.centerLabel, /^Paused \(\d+%\)$/u);

    // Settled render clears the visual center label while keeping Ready at <pass> for assistive tech.
    const settled = formatRenderProgress({
      phase: "progress",
      active: false,
      passIndex: 9,
      completedPasses: 0x3ff,
      enabledPasses: 0x3ff,
      passProgress: [255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0],
    });
    assert.equal(settled.settled, true);
    assert.equal(settled.overallPercent, 100);
    assert.equal(settled.centerLabel, "");
    assert.equal(settled.ariaValueText, "Ready at 64x");
  });

  void it("formats complex center coordinates, superscript scale, rotation, and resolution", () => {
    const defaultMandelbrot = formatViewReadout({
      pose: { centerX: -0.6, centerY: -0.0, scaleInv: MANDELBROT_SPAN / 1_000, rotation: 0 },
      width: 1_000,
      height: 1_000,
    });
    assert.equal(defaultMandelbrot.centerLabel, "-0.600 + 0.000i");
    assert.equal(defaultMandelbrot.scaleLabel, "3.10");
    assert.equal(defaultMandelbrot.rotationLabel, "0.0°");
    assert.equal(defaultMandelbrot.resolutionLabel, "1000 × 1000");

    const negativeImaginary = formatViewReadout({
      pose: { centerX: 0, centerY: -1.25, scaleInv: JULIA_SPAN / 1_920, rotation: 0 },
      width: 1_920,
      height: 1_080,
    });
    assert.equal(negativeImaginary.centerLabel, "0.000 - 1.250i");
    assert.equal(negativeImaginary.resolutionLabel, "1920 × 1080");

    // Tiny negative imaginary parts that round to 0.000 normalize to "+ 0.000i" rather than "- 0.000i".
    const tinyNegativeImaginary = formatViewReadout({
      pose: { centerX: -0.6, centerY: -0.000_1, scaleInv: MANDELBROT_SPAN / 1_000, rotation: 0 },
      width: 1_000,
      height: 1_000,
    });
    assert.equal(tinyNegativeImaginary.centerLabel, "-0.600 + 0.000i");

    const deepRotated = formatViewReadout({
      pose: {
        centerX: -0.743_642_858_7,
        centerY: 0.131_826_121_8,
        scaleInv: 6.0e-6 / 1_000,
        rotation: 0.35,
      },
      width: 1_000,
      height: 1_000,
    });
    assert.equal(deepRotated.centerLabel, "-0.74364286 + 0.13182612i");
    assert.equal(deepRotated.scaleLabel, "6.0×10⁻⁶");
    assert.equal(deepRotated.rotationLabel, "20.1°");
    assert.equal(deepRotated.resolutionLabel, "1000 × 1000");

    const deepNegativeImaginary = formatViewReadout({
      pose: {
        centerX: -0.743_642_858_7,
        centerY: -0.131_826_121_8,
        scaleInv: 6.0e-6 / 1_000,
        rotation: 0,
      },
      width: 1_000,
      height: 1_000,
    });
    assert.equal(deepNegativeImaginary.centerLabel, "-0.74364286 - 0.13182612i");

    const juliaDefault = formatViewReadout({
      pose: { centerX: 0, centerY: 0, scaleInv: JULIA_SPAN / 500, rotation: -Math.PI / 4 },
      width: 500,
      height: 500,
    });
    assert.equal(juliaDefault.centerLabel, "0.000 + 0.000i");
    assert.equal(juliaDefault.scaleLabel, "3.20");
    assert.equal(juliaDefault.rotationLabel, "-45.0°");
    assert.equal(juliaDefault.resolutionLabel, "500 × 500");

    // Scale formatting tiers (scientific superscript < 0.01 or >= 1000, fixed in between) and
    // extreme overflow guard.
    assert.equal(
      formatViewReadout({
        pose: { centerX: 0, centerY: 0, scaleInv: 3.0e-10 / 100, rotation: 0 },
        width: 100,
        height: 100,
      }).scaleLabel,
      "3.0×10⁻¹⁰",
    );
    assert.equal(
      formatViewReadout({
        pose: { centerX: 0, centerY: 0, scaleInv: 0.0042 / 100, rotation: 0 },
        width: 100,
        height: 100,
      }).scaleLabel,
      "4.2×10⁻³",
    );
    assert.equal(
      formatViewReadout({
        pose: { centerX: 0, centerY: 0, scaleInv: 0.42 / 100, rotation: 0 },
        width: 100,
        height: 100,
      }).scaleLabel,
      "0.420",
    );
    assert.equal(
      formatViewReadout({
        pose: { centerX: 0, centerY: 0, scaleInv: 12.34 / 100, rotation: 0 },
        width: 100,
        height: 100,
      }).scaleLabel,
      "12.3",
    );
    assert.equal(
      formatViewReadout({
        pose: { centerX: 0, centerY: 0, scaleInv: 450.2 / 100, rotation: 0 },
        width: 100,
        height: 100,
      }).scaleLabel,
      "450",
    );
    assert.equal(
      formatViewReadout({
        pose: { centerX: 0, centerY: 0, scaleInv: 25_000 / 100, rotation: 0 },
        width: 100,
        height: 100,
      }).scaleLabel,
      "2.5×10⁴",
    );
    assert.throws(
      () =>
        formatViewReadout({
          pose: { centerX: 0, centerY: 0, scaleInv: Number.MAX_VALUE, rotation: 0 },
          width: 10,
          height: 10,
        }),
      /Viewport span must be finite and positive/u,
    );

    // Small rotations below 0.05 deg (e.g., ±0.0005 rad ~= ±0.029 deg) normalize to unsigned "0.0°".
    assert.equal(
      formatViewReadout({
        pose: { centerX: 0, centerY: 0, scaleInv: MANDELBROT_SPAN / 100, rotation: -0.0005 },
        width: 100,
        height: 100,
      }).rotationLabel,
      "0.0°",
    );
    assert.equal(
      formatViewReadout({
        pose: { centerX: 0, centerY: 0, scaleInv: MANDELBROT_SPAN / 100, rotation: 0.0009 },
        width: 100,
        height: 100,
      }).rotationLabel,
      "0.1°",
    );
  });

  void it("preserves bounded percent and non-empty tier invariants across arbitrary pass masks", () => {
    fc.assert(
      fc.property(
        fc.record({
          active: fc.boolean(),
          enabledPasses: fc.integer({ min: 1, max: (1 << PASS_COUNT) - 1 }),
          passProgress: fc.array(fc.integer({ min: 0, max: 255 }), {
            minLength: PASS_COUNT,
            maxLength: PASS_COUNT,
          }),
        }),
        spec => {
          const completedPasses = spec.active ? 0 : spec.enabledPasses;
          const progress = spec.passProgress.map((value, index) => {
            const bit = 1 << index;
            if ((spec.enabledPasses & bit) === 0) return 0;
            if ((completedPasses & bit) !== 0) return 255;
            return value;
          });
          const formatted = formatRenderProgress({
            phase: "progress",
            active: spec.active,
            passIndex: 0,
            completedPasses,
            enabledPasses: spec.enabledPasses,
            passProgress: progress,
          });
          assert.ok(formatted.tiers.length >= 1 && formatted.tiers.length <= PASS_COUNT);
          assert.ok(formatted.overallPercent >= 0 && formatted.overallPercent <= 100);
          if (spec.active) {
            assert.ok(formatted.overallPercent <= 99);
            assert.equal(formatted.settled, false);
          } else {
            assert.equal(formatted.overallPercent, 100);
            assert.equal(formatted.settled, true);
          }
        },
      ),
      { numRuns: 64 },
    );
  });
});
