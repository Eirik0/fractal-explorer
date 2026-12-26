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

void test("registers server-advertised watchGlobs, suppresses same-URI didSave watcher echo, and forwards debounced FileEvents", async () => {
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

    const createdUri = makeUri(
      "file:///repo/docs/proofs/created.md",
      path.join(tempRoot, "docs", "proofs", "created.md"),
    );
    const deletedUri = makeUri(
      "file:///repo/docs/proofs/deleted.md",
      path.join(tempRoot, "docs", "proofs", "deleted.md"),
    );
    proofWatcher.fireCreate(createdUri);
    proofWatcher.fireChange(createdUri);
    proofWatcher.fireDelete(deletedUri);
    await new Promise<void>(resolve => {
      setTimeout(resolve, 210);
    });

    const watchedNotices = seenNotifications.filter(
      n => n.method === "workspace/didChangeWatchedFiles",
    );
    assert.equal(watchedNotices.length, 1);
    assert.deepEqual(watchedNotices[0]?.params, {
      changes: [
        { uri: "file:///repo/docs/proofs/created.md", type: 2 },
        { uri: "file:///repo/docs/proofs/deleted.md", type: 3 },
      ],
    });

    for (let index = 0; index < 70; index += 1) {
      const burstUri = makeUri(
        `file:///repo/docs/proofs/burst_${String(index)}.md`,
        path.join(tempRoot, "docs", "proofs", `burst_${String(index)}.md`),
      );
      proofWatcher.fireCreate(burstUri);
    }
    await new Promise<void>(resolve => {
      setTimeout(resolve, 210);
    });

    const afterOverflow = seenNotifications.filter(
      n => n.method === "workspace/didChangeWatchedFiles",
    );
    assert.equal(afterOverflow.length, 2);
    assert.deepEqual(afterOverflow[1]?.params, { changes: [] });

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
    const forwarded = seenNotifications.filter(n => n.method === "workspace/didChangeWatchedFiles");
    assert.equal(
      forwarded.length,
      1,
      "segment prefix match like target_dag.rs (even under a parent 'target' dir outside workspace root) must still trigger",
    );
    assert.deepEqual(forwarded[0]?.params, {
      changes: [{ uri: liveSourceUri.toString(), type: 2 }],
    });

    const venvPath = path.join(
      workspaceRoot,
      ".venv",
      "Lib",
      "site-packages",
      "basedpyright",
      "package.json",
    );
    const venvDocument: vscode.TextDocument = {
      uri: makeUri(`file:///${venvPath.replace(/\\/gu, "/")}`, venvPath),
      languageId: "json",
      version: 1,
      getText: () => '{"name":"basedpyright"}\n',
    };
    const zeroRange = harness.host.createRange(
      harness.host.createPosition(0, 0),
      harness.host.createPosition(0, 0),
    );
    const beforeIgnoredCount = seenNotifications.length;
    harness.fireOpen(venvDocument);
    harness.fireChange({
      document: venvDocument,
      contentChanges: [{ range: zeroRange, text: "{}" }],
    });
    harness.fireSave(venvDocument);
    harness.fireClose(venvDocument);
    const actionProvider = harness.codeActionProvider();
    assert.ok(actionProvider);
    const actions = await actionProvider.provideCodeActions(
      venvDocument,
      zeroRange,
      { diagnostics: [], only: undefined },
      { isCancellationRequested: false },
    );
    const linkProvider = harness.linkProvider();
    assert.ok(linkProvider);
    const links = await linkProvider.provideDocumentLinks(venvDocument, {
      isCancellationRequested: false,
    });
    assert.deepEqual(actions, []);
    assert.deepEqual(links, []);
    assert.equal(
      seenNotifications.length,
      beforeIgnoredCount,
      "ignored .venv documents must never emit open/change/save/close/codeAction/documentLink RPCs",
    );

    const plainTargetPath = path.join(workspaceRoot, "docs", "target");
    const plainTargetDocument: vscode.TextDocument = {
      uri: makeUri(`file:///${plainTargetPath.replace(/\\/gu, "/")}`, plainTargetPath),
      languageId: "plaintext",
      version: 1,
      getText: () => "notes\n",
    };
    const dotGitFilePath = path.join(workspaceRoot, ".git");
    const dotGitDocument: vscode.TextDocument = {
      uri: makeUri(`file:///${dotGitFilePath.replace(/\\/gu, "/")}`, dotGitFilePath),
      languageId: "plaintext",
      version: 1,
      getText: () => "gitdir: ../.git/worktrees/demo\n",
    };
    const beforeLeafCount = seenNotifications.length;
    harness.fireOpen(dotGitDocument);
    assert.equal(
      seenNotifications.length,
      beforeLeafCount,
      "leaf .git worktree file must stay ignored",
    );
    harness.fireOpen(plainTargetDocument);
    assert.equal(
      seenNotifications.length,
      beforeLeafCount + 1,
      "plain file named 'target' must remain forwarded to match tarski_core",
    );
    assert.equal(seenNotifications[seenNotifications.length - 1]?.method, "textDocument/didOpen");

    session.dispose();
  } finally {
    fs.rmSync(tempBase, { recursive: true, force: true });
  }
});
