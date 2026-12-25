import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { test } from "node:test";

import { TarskiClientSession } from "../client_session.ts";
import type * as vscode from "../vscode.d.ts";
import {
  createFakeHarness,
  makeUri,
  type RecordedNotification,
  spawnFakeLspServer,
} from "./testing/harness.ts";

void test("registers server-advertised watchGlobs, suppresses same-URI didSave watcher echo, and debounces external changes", async () => {
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vscode-client-watch-"));
  try {
    const storageDir = path.join(tempRoot, "global-storage");
    const debugDir = path.join(tempRoot, "tools", "tarski", "target", "debug");
    fs.mkdirSync(debugDir, { recursive: true });
    const builtBin = path.join(debugDir, "tarski");
    fs.writeFileSync(builtBin, "elf-v1");

    const proofUri = makeUri(
      "file:///repo/docs/proofs/math_01.md",
      path.join(tempRoot, "docs", "proofs", "math_01.md"),
    );
    const proofDocument: vscode.TextDocument = {
      uri: proofUri,
      languageId: "markdown",
      version: 1,
      getText: () => "# Proof\n",
    };

    const harness = createFakeHarness(tempRoot, storageDir, [proofDocument]);
    const seenNotifications: RecordedNotification[] = [];
    const session = new TarskiClientSession({
      context: harness.context,
      host: harness.host,
      platform: "linux",
      spawner: spawnFakeLspServer([], seenNotifications),
    });

    await session.start();
    const patterns = new Set(harness.watchers.map(w => w.pattern));
    assert.ok(patterns.has("tarski.toml"));
    assert.ok(patterns.has("docs/proofs/**/*.md"));

    const proofWatcher = harness.watchers.find(w => w.pattern === "docs/proofs/**/*.md");
    assert.ok(proofWatcher);
    harness.fireSave(proofDocument);
    proofWatcher.fireChange(proofUri);

    await new Promise<void>(resolve => {
      setTimeout(resolve, 210);
    });
    assert.equal(seenNotifications.filter(n => n.method === "textDocument/didSave").length, 1);
    assert.equal(
      seenNotifications.filter(n => n.method === "workspace/didChangeWatchedFiles").length,
      0,
    );

    const externalUri = makeUri(
      "file:///repo/docs/proofs/other.md",
      path.join(tempRoot, "docs", "proofs", "other.md"),
    );
    proofWatcher.fireChange(externalUri);
    proofWatcher.fireChange(externalUri);
    proofWatcher.fireChange(externalUri);
    await new Promise<void>(resolve => {
      setTimeout(resolve, 210);
    });
    assert.equal(
      seenNotifications.filter(n => n.method === "workspace/didChangeWatchedFiles").length,
      1,
    );

    session.dispose();
  } finally {
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
});

void test("ignores watcher events traversing experimental.ignoredDirs while forwarding non-ignored paths", async () => {
  const tempBase = fs.mkdtempSync(path.join(os.tmpdir(), "vscode-client-ignored-"));
  const workspaceRoot = path.join(tempBase, "target", "repo");
  try {
    fs.mkdirSync(workspaceRoot, { recursive: true });
    const storageDir = path.join(tempBase, "global-storage");
    const debugDir = path.join(workspaceRoot, "tools", "tarski", "target", "debug");
    fs.mkdirSync(debugDir, { recursive: true });
    const builtBin = path.join(debugDir, "tarski");
    fs.writeFileSync(builtBin, "elf-v1");

    const harness = createFakeHarness(workspaceRoot, storageDir, []);
    const seenNotifications: RecordedNotification[] = [];
    const session = new TarskiClientSession({
      context: harness.context,
      host: harness.host,
      platform: "linux",
      spawner: spawnFakeLspServer([], seenNotifications),
    });

    await session.start();
    const toolsWatcher = harness.watchers.find(w => w.pattern === "tools/**/*.{Cargo.toml,*.rs}");
    assert.ok(toolsWatcher);

    const buildArtifactPath = path.join(
      workspaceRoot,
      "tools",
      "tarski",
      "target",
      "debug",
      "build",
      "generated.rs",
    );
    const buildArtifactUri = makeUri(
      `file:///${buildArtifactPath.replace(/\\/gu, "/")}`,
      buildArtifactPath,
    );
    const cachePath = path.join(workspaceRoot, "tools", ".cache", "state.rs");
    const cacheUri = makeUri(`file:///${cachePath.replace(/\\/gu, "/")}`, cachePath);

    toolsWatcher.fireCreate(buildArtifactUri);
    toolsWatcher.fireChange(buildArtifactUri);
    toolsWatcher.fireDelete(buildArtifactUri);
    toolsWatcher.fireChange(cacheUri);

    await new Promise<void>(resolve => {
      setTimeout(resolve, 210);
    });
    assert.equal(
      seenNotifications.filter(n => n.method === "workspace/didChangeWatchedFiles").length,
      0,
      "events inside target/ or .cache/ must not emit didChangeWatchedFiles",
    );

    const liveSourcePath = path.join(
      workspaceRoot,
      "tools",
      "tarski",
      "crates",
      "tarski_core",
      "src",
      "topology",
      "target_dag.rs",
    );
    const liveSourceUri = makeUri(`file:///${liveSourcePath.replace(/\\/gu, "/")}`, liveSourcePath);
    toolsWatcher.fireChange(liveSourceUri);

    await new Promise<void>(resolve => {
      setTimeout(resolve, 210);
    });
    assert.equal(
      seenNotifications.filter(n => n.method === "workspace/didChangeWatchedFiles").length,
      1,
      "segment prefix match like target_dag.rs (even under a parent 'target' dir outside workspace root) must still trigger",
    );

    session.dispose();
  } finally {
    fs.rmSync(tempBase, { recursive: true, force: true });
  }
});
