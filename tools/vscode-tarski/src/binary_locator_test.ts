import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { test } from "node:test";

import { ShadowBinaryManager, resolvePrebuiltBinary } from "./binary_locator.ts";

void test("resolvePrebuiltBinary prefers newest build and supports explicit serverPath", () => {
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "tarski-locator-"));
  try {
    assert.equal(resolvePrebuiltBinary(tempRoot, "", "linux"), undefined);

    const releaseDir = path.join(tempRoot, "tools", "tarski", "target", "release");
    const debugDir = path.join(tempRoot, "tools", "tarski", "target", "debug");
    fs.mkdirSync(releaseDir, { recursive: true });
    fs.mkdirSync(debugDir, { recursive: true });

    const releaseBin = path.join(releaseDir, "tarski");
    const debugBin = path.join(debugDir, "tarski");
    fs.writeFileSync(releaseBin, "release-v1");
    fs.writeFileSync(debugBin, "debug-v2-newer");
    const olderTime = new Date(1_700_000_000_000);
    const newerTime = new Date(1_700_000_050_000);
    fs.utimesSync(releaseBin, olderTime, olderTime);
    fs.utimesSync(debugBin, newerTime, newerTime);

    const picked = resolvePrebuiltBinary(tempRoot, "", "linux");
    assert.equal(picked?.sourcePath, debugBin);

    const customDir = path.join(tempRoot, "custom");
    fs.mkdirSync(customDir, { recursive: true });
    const winExe = path.join(customDir, "my_lint.exe");
    fs.writeFileSync(winExe, "MZ-stub");
    const winResolved = resolvePrebuiltBinary(tempRoot, "custom/my_lint", "win32");
    assert.equal(winResolved?.sourcePath, winExe);
  } finally {
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
});

void test("ShadowBinaryManager stages isolated copy, detects rebuilds, and cleans up", () => {
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "tarski-shadow-"));
  try {
    const debugDir = path.join(tempRoot, "tools", "tarski", "target", "debug");
    const shadowDir = path.join(tempRoot, "storage", "shadows");
    fs.mkdirSync(debugDir, { recursive: true });
    fs.mkdirSync(shadowDir, { recursive: true });

    const staleFile = path.join(shadowDir, "tarski_shadow_999_1_1.exe");
    fs.writeFileSync(staleFile, "stale");

    const sourceBin = path.join(debugDir, "tarski.exe");
    fs.writeFileSync(sourceBin, "binary-v1");
    const t1 = new Date(1_700_000_100_000);
    fs.utimesSync(sourceBin, t1, t1);

    const manager = new ShadowBinaryManager(shadowDir, "win32");
    const resolved1 = resolvePrebuiltBinary(tempRoot, "", "win32");
    assert.ok(resolved1);
    const staged = manager.stage(resolved1);

    assert.equal(fs.existsSync(staleFile), false);
    assert.notEqual(staged.shadowPath, sourceBin);
    assert.equal(fs.readFileSync(staged.shadowPath, "utf8"), "binary-v1");
    assert.equal(manager.hasSourceChanged(tempRoot, ""), false);

    // Overwriting the original source binary succeeds while the shadow copy exists.
    fs.writeFileSync(sourceBin, "binary-v2-rebuilt");
    const t2 = new Date(1_700_000_200_000);
    fs.utimesSync(sourceBin, t2, t2);
    assert.equal(manager.hasSourceChanged(tempRoot, ""), true);

    manager.releaseActiveShadow();
    assert.equal(fs.existsSync(staged.shadowPath), false);
  } finally {
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
});
