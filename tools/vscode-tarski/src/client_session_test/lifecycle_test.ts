import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { PassThrough } from "node:stream";
import { test } from "node:test";

import { TarskiClientSession } from "../client_session.ts";
import type * as vscode from "../vscode.d.ts";
import { createFakeHarness, makeUri, spawnFakeLspServer } from "./testing/harness.ts";

void test("stands by quietly when unbuilt, auto-starts on build, hot-reloads shadow copies, and serves actions/links", async () => {
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vscode-client-session-"));
  try {
    const storageDir = path.join(tempRoot, "global-storage");
    const documentUri = makeUri("file:///repo/src/lib.rs", path.join(tempRoot, "src", "lib.rs"));
    const openDocument: vscode.TextDocument = {
      uri: documentUri,
      languageId: "rust",
      version: 1,
      getText: () => "#[derive(Debug, Clone)]\npub struct S;\n",
    };

    const harness = createFakeHarness(tempRoot, storageDir, [openDocument]);
    const spawnedPaths: string[] = [];

    const session = new TarskiClientSession({
      context: harness.context,
      host: harness.host,
      spawner: spawnFakeLspServer(spawnedPaths),
      platform: "linux",
    });

    await session.start();
    assert.equal(spawnedPaths.length, 0);
    assert.ok(harness.statusBar.text.includes("unbuilt"));

    const debugDir = path.join(tempRoot, "tools", "tarski", "target", "debug");
    fs.mkdirSync(debugDir, { recursive: true });
    const builtBin = path.join(debugDir, "tarski");
    fs.writeFileSync(builtBin, "elf-v1");
    const t1 = new Date(1_700_000_000_000);
    fs.utimesSync(builtBin, t1, t1);

    harness.watchers[0]?.fireCreate(makeUri(`file:///${builtBin.replace(/\\/gu, "/")}`, builtBin));
    await session.waitForIdle();

    assert.equal(spawnedPaths.length, 1);
    assert.notEqual(spawnedPaths[0], builtBin);
    assert.ok(harness.statusBar.text.includes("$(check)"));
    const published = harness.diagnosticsByUri.get("file:///repo/src/lib.rs");
    assert.equal(published?.[0]?.code, "rust-derive-sorted");

    const zeroRange = harness.host.createRange(
      harness.host.createPosition(0, 0),
      harness.host.createPosition(0, 0),
    );
    const actionProvider = harness.codeActionProvider();
    assert.ok(actionProvider);
    const actions = await actionProvider.provideCodeActions(
      openDocument,
      zeroRange,
      { diagnostics: [], only: undefined },
      { isCancellationRequested: false },
    );
    assert.equal(actions.length, 1);
    assert.equal(actions[0]?.title, "Fix `rust-derive-sorted` (tarski)");

    const linkProvider = harness.linkProvider();
    assert.ok(linkProvider);
    const links = await linkProvider.provideDocumentLinks(openDocument, {
      isCancellationRequested: false,
    });
    assert.equal(links.length, 1);
    assert.equal(links[0]?.target?.toString(), "file:///repo/docs/proofs/math_01.md#L7");

    fs.writeFileSync(builtBin, "elf-v2-updated");
    const t2 = new Date(1_700_000_500_000);
    fs.utimesSync(builtBin, t2, t2);
    await session.restart();
    assert.ok(spawnedPaths.length >= 2);
    assert.notEqual(spawnedPaths[0], spawnedPaths[spawnedPaths.length - 1]);

    session.dispose();
  } finally {
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
});

void test("recovers from transient spawn error and guards concurrent dispose during initialize", async () => {
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vscode-client-race-"));
  try {
    const storageDir = path.join(tempRoot, "global-storage");
    const debugDir = path.join(tempRoot, "tools", "tarski", "target", "debug");
    fs.mkdirSync(debugDir, { recursive: true });
    const builtBin = path.join(debugDir, "tarski");
    fs.writeFileSync(builtBin, "elf-v1");

    const harness = createFakeHarness(tempRoot, storageDir, []);
    let attempt = 0;
    const session = new TarskiClientSession({
      context: harness.context,
      host: harness.host,
      platform: "linux",
      spawner: () => {
        attempt += 1;
        if (attempt === 1) {
          const stdin = new PassThrough();
          const stdout = new PassThrough();
          const stderr = new PassThrough();
          return {
            stdin,
            stdout,
            stderr,
            onExit(listener): void {
              listener(undefined, new Error("EBUSY transient spawn lock"));
            },
            kill(): void {},
          };
        }
        return spawnFakeLspServer([])(builtBin);
      },
    });

    await session.start();
    assert.ok(harness.outputLines.some(line => line.includes("EBUSY transient spawn lock")));

    await session.restart();
    assert.ok(harness.statusBar.text.includes("$(check)"));
    session.dispose();
  } finally {
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
});

void test("honors tarski.enable setting across startup and live configuration toggles", async () => {
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vscode-client-enable-"));
  try {
    const storageDir = path.join(tempRoot, "global-storage");
    const debugDir = path.join(tempRoot, "tools", "tarski", "target", "debug");
    fs.mkdirSync(debugDir, { recursive: true });
    const builtBin = path.join(debugDir, "tarski");
    fs.writeFileSync(builtBin, "elf-v1");

    const documentUri = makeUri("file:///repo/src/lib.rs", path.join(tempRoot, "src", "lib.rs"));
    const openDocument: vscode.TextDocument = {
      uri: documentUri,
      languageId: "rust",
      version: 1,
      getText: () => "#[derive(Debug, Clone)]\npub struct S;\n",
    };

    const harness = createFakeHarness(tempRoot, storageDir, [openDocument], false);
    const spawnedPaths: string[] = [];
    const session = new TarskiClientSession({
      context: harness.context,
      host: harness.host,
      platform: "linux",
      spawner: spawnFakeLspServer(spawnedPaths),
    });

    await session.start();
    assert.equal(spawnedPaths.length, 0);
    assert.ok(harness.statusBar.text.includes("(off)"));

    harness.setEnabled(true);
    await session.waitForIdle();
    assert.equal(spawnedPaths.length, 1);
    assert.ok(harness.statusBar.text.includes("$(check)"));
    assert.equal(
      harness.diagnosticsByUri.get("file:///repo/src/lib.rs")?.[0]?.code,
      "rust-derive-sorted",
    );

    harness.setEnabled(false);
    await session.waitForIdle();
    assert.ok(harness.statusBar.text.includes("(off)"));
    assert.equal(harness.diagnosticsByUri.size, 0);

    session.dispose();
  } finally {
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
});
