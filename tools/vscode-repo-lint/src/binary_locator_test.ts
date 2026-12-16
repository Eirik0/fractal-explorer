import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { test } from "node:test";

import { ShadowBinaryManager, resolvePrebuiltBinary } from "./binary_locator.ts";

void test("resolvePrebuiltBinary prefers newest build and supports explicit serverPath", () => {
  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "repo-lint-locator-"));
  try {
    assert.equal(resolvePrebuiltBinary(tmpRoot, "", "linux"), undefined);

    const releaseDir = path.join(tmpRoot, "tools", "repo_lint", "target", "release");
    const debugDir = path.join(tmpRoot, "tools", "repo_lint", "target", "debug");
    fs.mkdirSync(releaseDir, { recursive: true });
    fs.mkdirSync(debugDir, { recursive: true });

    const releaseBin = path.join(releaseDir, "repo_lint");
    const debugBin = path.join(debugDir, "repo_lint");
    fs.writeFileSync(releaseBin, "release-v1");
    fs.writeFileSync(debugBin, "debug-v2-newer");
    const olderTime = new Date(1_700_000_000_000);
    const newerTime = new Date(1_700_000_050_000);
    fs.utimesSync(releaseBin, olderTime, olderTime);
    fs.utimesSync(debugBin, newerTime, newerTime);

    const picked = resolvePrebuiltBinary(tmpRoot, "", "linux");
    assert.equal(picked?.sourcePath, debugBin);

    const customDir = path.join(tmpRoot, "custom");
    fs.mkdirSync(customDir, { recursive: true });
    const winExe = path.join(customDir, "my_lint.exe");
    fs.writeFileSync(winExe, "MZ-stub");
    const winResolved = resolvePrebuiltBinary(tmpRoot, "custom/my_lint", "win32");
    assert.equal(winResolved?.sourcePath, winExe);
  } finally {
    fs.rmSync(tmpRoot, { recursive: true, force: true });
  }
});

void test("ShadowBinaryManager stages isolated copy, detects rebuilds, and cleans up", () => {
  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "repo-lint-shadow-"));
  try {
    const debugDir = path.join(tmpRoot, "tools", "repo_lint", "target", "debug");
    const shadowDir = path.join(tmpRoot, "storage", "shadows");
    fs.mkdirSync(debugDir, { recursive: true });
    fs.mkdirSync(shadowDir, { recursive: true });

    const staleFile = path.join(shadowDir, "repo_lint_shadow_999_1_1.exe");
    fs.writeFileSync(staleFile, "stale");

    const srcBin = path.join(debugDir, "repo_lint.exe");
    fs.writeFileSync(srcBin, "binary-v1");
    const t1 = new Date(1_700_000_100_000);
    fs.utimesSync(srcBin, t1, t1);

    const manager = new ShadowBinaryManager(shadowDir, "win32");
    const resolved1 = resolvePrebuiltBinary(tmpRoot, "", "win32");
    assert.ok(resolved1);
    const staged = manager.stage(resolved1);

    assert.equal(fs.existsSync(staleFile), false);
    assert.notEqual(staged.shadowPath, srcBin);
    assert.equal(fs.readFileSync(staged.shadowPath, "utf8"), "binary-v1");
    assert.equal(manager.hasSourceChanged(tmpRoot, ""), false);

    // Overwriting the original source binary succeeds while the shadow copy exists.
    fs.writeFileSync(srcBin, "binary-v2-rebuilt");
    const t2 = new Date(1_700_000_200_000);
    fs.utimesSync(srcBin, t2, t2);
    assert.equal(manager.hasSourceChanged(tmpRoot, ""), true);

    manager.releaseActiveShadow();
    assert.equal(fs.existsSync(staged.shadowPath), false);
  } finally {
    fs.rmSync(tmpRoot, { recursive: true, force: true });
  }
});
