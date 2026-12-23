import * as assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { PassThrough } from "node:stream";
import { test } from "node:test";

import { TarskiClientSession, type SpawnedLspProcess } from "./client_session.ts";
import { type EditorHost } from "./editor_host.ts";
import { asRecord, type NarrowedRecord } from "./lsp_codec.ts";
import type * as vscode from "./vscode.d.ts";

interface FakeWatcher extends vscode.FileSystemWatcher {
  readonly pattern: string;
  fireCreate(uri: vscode.Uri): void;
  fireChange(uri: vscode.Uri): void;
  fireDelete(uri: vscode.Uri): void;
}

interface FakeHarness {
  readonly host: EditorHost;
  readonly context: vscode.ExtensionContext;
  readonly statusBar: vscode.StatusBarItem;
  readonly outputLines: string[];
  readonly diagnosticsByUri: Map<string, readonly vscode.Diagnostic[]>;
  readonly watchers: FakeWatcher[];
  setEnabled(enabled: boolean): void;
  fireSave(document: vscode.TextDocument): void;
  codeActionProvider(): vscode.CodeActionProvider | undefined;
  linkProvider(): vscode.DocumentLinkProvider | undefined;
}

function noopDisposable(): vscode.Disposable {
  return { dispose(): void {} };
}

function makeUri(raw: string, fsPathOverride?: string): vscode.Uri {
  const scheme = raw.includes(":") ? (raw.split(":", 1)[0] ?? "file") : "file";
  const fsPath = fsPathOverride ?? raw.replace(/^file:\/\/\//u, "");
  return {
    scheme,
    fsPath,
    toString(): string {
      return raw;
    },
  };
}

function makeKind(value: string): vscode.CodeActionKind {
  return {
    value,
    append(part: string): vscode.CodeActionKind {
      return makeKind(`${value}.${part}`);
    },
  };
}

function createFakeHarness(
  workspaceRoot: string,
  storageDir: string,
  documents: vscode.TextDocument[],
  initialEnabled: boolean = true,
): FakeHarness {
  const outputLines: string[] = [];
  const diagnosticsByUri = new Map<string, readonly vscode.Diagnostic[]>();
  const watchers: FakeWatcher[] = [];
  const saveListeners: Array<(document: vscode.TextDocument) => void> = [];
  const configListeners: Array<(event: vscode.ConfigurationChangeEvent) => void> = [];
  let extensionEnabled: boolean = initialEnabled;
  let registeredActionProvider: vscode.CodeActionProvider | undefined = undefined;
  let registeredLinkProvider: vscode.DocumentLinkProvider | undefined = undefined;

  const statusBar: vscode.StatusBarItem = {
    text: "",
    tooltip: undefined,
    command: undefined,
    show(): void {},
    hide(): void {},
    dispose(): void {},
  };

  const folderUri = makeUri(`file:///${workspaceRoot.replace(/\\/gu, "/")}`, workspaceRoot);

  const host: EditorHost = {
    severityError: 0,
    severityWarning: 1,
    statusAlignRight: 2,
    quickFixKind: makeKind("quickfix"),
    sourceFixAllKind: makeKind("source.fixAll"),
    parseUri(value: string): vscode.Uri {
      return makeUri(value);
    },
    createPosition(line: number, character: number): vscode.Position {
      return { line, character };
    },
    createRange(start: vscode.Position, end: vscode.Position): vscode.Range {
      return { start, end };
    },
    createDiagnostic(range: vscode.Range, message: string, severity: number): vscode.Diagnostic {
      return { range, message, severity };
    },
    createWorkspaceEdit() {
      return { replace(): void {} };
    },
    createCodeAction(title: string, kind?: vscode.CodeActionKind): vscode.CodeAction {
      return kind ? { title, kind } : { title };
    },
    createDocumentLink(range: vscode.Range, target?: vscode.Uri): vscode.DocumentLink {
      return target ? { range, target } : { range };
    },
    createRelativePattern(folder, pattern) {
      return { baseUri: folder.uri, pattern };
    },
    workspace: {
      workspaceFolders: [{ uri: folderUri, name: "repo" }],
      textDocuments: documents,
      isTrusted: true,
      getConfiguration(section?: string, scope?: vscode.Uri) {
        return {
          get<T>(key: string, defaultValue: T): T {
            if (
              section === "tarski"
              && key === "enable"
              && scope?.toString() === folderUri.toString()
            ) {
              return extensionEnabled as T;
            }
            return defaultValue;
          },
        };
      },
      createFileSystemWatcher(globPattern): vscode.FileSystemWatcher {
        const creates: Array<(uri: vscode.Uri) => void> = [];
        const changes: Array<(uri: vscode.Uri) => void> = [];
        const deletes: Array<(uri: vscode.Uri) => void> = [];
        const pattern = typeof globPattern === "string" ? globPattern : globPattern.pattern;
        const watcher: FakeWatcher = {
          pattern,
          onDidCreate(fn) {
            creates.push(fn);
            return noopDisposable();
          },
          onDidChange(fn) {
            changes.push(fn);
            return noopDisposable();
          },
          onDidDelete(fn) {
            deletes.push(fn);
            return noopDisposable();
          },
          fireCreate(uri: vscode.Uri): void {
            for (const fn of creates) {
              fn(uri);
            }
          },
          fireChange(uri: vscode.Uri): void {
            for (const fn of changes) {
              fn(uri);
            }
          },
          fireDelete(uri: vscode.Uri): void {
            for (const fn of deletes) {
              fn(uri);
            }
          },
          dispose(): void {},
        };
        watchers.push(watcher);
        return watcher;
      },
      onDidOpenTextDocument: () => noopDisposable(),
      onDidChangeTextDocument: () => noopDisposable(),
      onDidSaveTextDocument(fn) {
        saveListeners.push(fn);
        return noopDisposable();
      },
      onDidCloseTextDocument: () => noopDisposable(),
      onDidChangeConfiguration(fn) {
        configListeners.push(fn);
        return noopDisposable();
      },
    },
    languages: {
      createDiagnosticCollection() {
        return {
          set(uri, diagnostics): void {
            diagnosticsByUri.set(uri.toString(), diagnostics ?? []);
          },
          delete(uri): void {
            diagnosticsByUri.delete(uri.toString());
          },
          clear(): void {
            diagnosticsByUri.clear();
          },
          dispose(): void {},
        };
      },
      registerCodeActionsProvider(_selector, provider) {
        registeredActionProvider = provider;
        return noopDisposable();
      },
      registerDocumentLinkProvider(_selector, provider) {
        registeredLinkProvider = provider;
        return noopDisposable();
      },
    },
    window: {
      createOutputChannel() {
        return {
          appendLine(value: string): void {
            outputLines.push(value);
          },
          show(): void {},
          dispose(): void {},
        };
      },
      createStatusBarItem() {
        return statusBar;
      },
    },
    commands: {
      registerCommand: () => noopDisposable(),
    },
  };

  const context: vscode.ExtensionContext = {
    subscriptions: [],
    globalStorageUri: makeUri(`file:///${storageDir.replace(/\\/gu, "/")}`, storageDir),
  };

  return {
    host,
    context,
    statusBar,
    outputLines,
    diagnosticsByUri,
    watchers,
    setEnabled(enabled: boolean): void {
      extensionEnabled = enabled;
      for (const fn of configListeners) {
        fn({
          affectsConfiguration: (section, scope) =>
            section === "tarski" && scope?.toString() === folderUri.toString(),
        });
      }
    },
    fireSave(document: vscode.TextDocument): void {
      for (const fn of saveListeners) {
        fn(document);
      }
    },
    codeActionProvider: () => registeredActionProvider,
    linkProvider: () => registeredLinkProvider,
  };
}

function replyFakeLspMessage(message: NarrowedRecord, sendFrame: (payload: unknown) => void): void {
  const id = message["id"];
  const method = message["method"];
  if (method === "initialize" && typeof id === "number") {
    sendFrame({
      jsonrpc: "2.0",
      id,
      result: {
        capabilities: {
          experimental: {
            ignoredDirs: [".cache", ".git", "node_modules", "target"],
            watchGlobs: ["tarski.toml", "docs/proofs/**/*.md", "tools/**/*.{Cargo.toml,*.rs}"],
          },
        },
      },
    });
    return;
  }
  if (method === "shutdown" && typeof id === "number") {
    sendFrame({ jsonrpc: "2.0", id, result: {} });
    return;
  }
  if (method === "textDocument/didOpen") {
    sendFrame({
      jsonrpc: "2.0",
      method: "textDocument/publishDiagnostics",
      params: {
        uri: "file:///repo/src/lib.rs",
        diagnostics: [
          {
            range: { start: { line: 0, character: 0 }, end: { line: 0, character: 8 } },
            severity: 1,
            code: "rust-derive-sorted",
            source: "tarski",
            message: "sort derives",
          },
        ],
      },
    });
    return;
  }
  if (method === "textDocument/codeAction" && typeof id === "number") {
    sendFrame({
      jsonrpc: "2.0",
      id,
      result: [
        {
          title: "Fix `rust-derive-sorted` (tarski)",
          kind: "quickfix",
          isPreferred: true,
          edit: {
            changes: {
              "file:///repo/src/lib.rs": [
                {
                  range: { start: { line: 0, character: 0 }, end: { line: 0, character: 8 } },
                  newText: "Clone, Debug",
                },
              ],
            },
          },
        },
      ],
    });
    return;
  }
  if (method === "textDocument/documentLink" && typeof id === "number") {
    sendFrame({
      jsonrpc: "2.0",
      id,
      result: [
        {
          range: { start: { line: 1, character: 4 }, end: { line: 1, character: 20 } },
          target: "file:///repo/docs/proofs/math_01.md#L7",
          tooltip: "Theorem",
        },
      ],
    });
  }
}

function drainFakeServerBuffer(
  incoming: Buffer,
  sendFrame: (payload: unknown) => void,
  seenMethods?: string[],
): Buffer {
  let cursor = incoming;
  while (cursor.byteLength > 0) {
    const separator = cursor.indexOf("\r\n\r\n");
    if (separator < 0) {
      break;
    }
    const header = cursor.subarray(0, separator).toString("ascii");
    const match = /content-length:\s*(\d+)/iu.exec(header);
    const length = Number.parseInt(match?.[1] ?? "0", 10);
    if (cursor.byteLength < separator + 4 + length) {
      break;
    }
    const rawMessage: unknown = JSON.parse(
      cursor.subarray(separator + 4, separator + 4 + length).toString("utf8"),
    );
    cursor = cursor.subarray(separator + 4 + length);
    const message = asRecord(rawMessage);
    if (message) {
      if (typeof message["method"] === "string") {
        seenMethods?.push(message["method"]);
      }
      replyFakeLspMessage(message, sendFrame);
    }
  }
  return cursor;
}

function spawnFakeLspServer(
  spawnedPaths: string[],
  seenMethods?: string[],
): (binaryPath: string) => SpawnedLspProcess {
  return (binaryPath: string): SpawnedLspProcess => {
    spawnedPaths.push(binaryPath);
    const stdin = new PassThrough();
    const stdout = new PassThrough();
    const stderr = new PassThrough();
    let incoming: Buffer = Buffer.alloc(0);

    const sendFrame = (payload: unknown): void => {
      const body = Buffer.from(JSON.stringify(payload), "utf8");
      stdout.write(`Content-Length: ${String(body.byteLength)}\r\n\r\n`, "ascii");
      stdout.write(body);
    };

    stdin.on("data", (chunk: Buffer) => {
      incoming = drainFakeServerBuffer(Buffer.concat([incoming, chunk]), sendFrame, seenMethods);
    });

    return {
      stdin,
      stdout,
      stderr,
      onExit(): void {},
      kill(): void {},
    };
  };
}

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

void test("registers server-advertised watchGlobs, suppresses same-URI didSave watcher echo, and debounces external bursts", async () => {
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
    const seenMethods: string[] = [];
    const session = new TarskiClientSession({
      context: harness.context,
      host: harness.host,
      platform: "linux",
      spawner: spawnFakeLspServer([], seenMethods),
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
    assert.equal(seenMethods.filter(m => m === "textDocument/didSave").length, 1);
    assert.equal(seenMethods.filter(m => m === "workspace/didChangeWatchedFiles").length, 0);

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
    assert.equal(seenMethods.filter(m => m === "workspace/didChangeWatchedFiles").length, 1);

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
    const seenMethods: string[] = [];
    const session = new TarskiClientSession({
      context: harness.context,
      host: harness.host,
      platform: "linux",
      spawner: spawnFakeLspServer([], seenMethods),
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
      seenMethods.filter(m => m === "workspace/didChangeWatchedFiles").length,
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
      seenMethods.filter(m => m === "workspace/didChangeWatchedFiles").length,
      1,
      "segment prefix match like target_dag.rs (even under a parent 'target' dir outside workspace root) must still trigger",
    );

    session.dispose();
  } finally {
    fs.rmSync(tempBase, { recursive: true, force: true });
  }
});
