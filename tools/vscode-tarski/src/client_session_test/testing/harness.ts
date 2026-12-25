import { Buffer } from "node:buffer";
import { PassThrough } from "node:stream";

import { type SpawnedLspProcess } from "../../client_session.ts";
import { type EditorHost } from "../../editor_host.ts";
import { asRecord, type NarrowedRecord } from "../../lsp_codec.ts";
import type * as vscode from "../../vscode.d.ts";

export interface FakeWatcher extends vscode.FileSystemWatcher {
  readonly pattern: string;
  fireCreate(uri: vscode.Uri): void;
  fireChange(uri: vscode.Uri): void;
  fireDelete(uri: vscode.Uri): void;
}

export interface RecordedNotification {
  readonly method: string;
  readonly params: unknown;
}

export interface FakeHarness {
  readonly host: EditorHost;
  readonly context: vscode.ExtensionContext;
  readonly statusBar: vscode.StatusBarItem;
  readonly outputLines: string[];
  readonly diagnosticsByUri: Map<string, readonly vscode.Diagnostic[]>;
  readonly watchers: FakeWatcher[];
  setEnabled(enabled: boolean): void;
  fireOpen(document: vscode.TextDocument): void;
  fireChange(event: vscode.TextDocumentChangeEvent): void;
  fireSave(document: vscode.TextDocument): void;
  fireClose(document: vscode.TextDocument): void;
  codeActionProvider(): vscode.CodeActionProvider | undefined;
  linkProvider(): vscode.DocumentLinkProvider | undefined;
}

interface HarnessState {
  readonly folderUri: vscode.Uri;
  readonly documents: vscode.TextDocument[];
  readonly outputLines: string[];
  readonly diagnosticsByUri: Map<string, readonly vscode.Diagnostic[]>;
  readonly watchers: FakeWatcher[];
  readonly openListeners: Array<(document: vscode.TextDocument) => void>;
  readonly changeListeners: Array<(event: vscode.TextDocumentChangeEvent) => void>;
  readonly saveListeners: Array<(document: vscode.TextDocument) => void>;
  readonly closeListeners: Array<(document: vscode.TextDocument) => void>;
  readonly configListeners: Array<(event: vscode.ConfigurationChangeEvent) => void>;
  readonly statusBar: vscode.StatusBarItem;
  extensionEnabled: boolean;
  registeredActionProvider: vscode.CodeActionProvider | undefined;
  registeredLinkProvider: vscode.DocumentLinkProvider | undefined;
}

export function createFakeHarness(
  workspaceRoot: string,
  storageDir: string,
  documents: vscode.TextDocument[],
  initialEnabled: boolean = true,
): FakeHarness {
  const state = createHarnessState(workspaceRoot, documents, initialEnabled);
  const host = createFakeHost(state);
  const context: vscode.ExtensionContext = {
    subscriptions: [],
    globalStorageUri: makeUri(`file:///${storageDir.replace(/\\/gu, "/")}`, storageDir),
  };

  return {
    host,
    context,
    statusBar: state.statusBar,
    outputLines: state.outputLines,
    diagnosticsByUri: state.diagnosticsByUri,
    watchers: state.watchers,
    setEnabled(enabled: boolean): void {
      state.extensionEnabled = enabled;
      for (const fn of state.configListeners) {
        fn({
          affectsConfiguration: (section, scope) =>
            section === "tarski" && scope?.toString() === state.folderUri.toString(),
        });
      }
    },
    fireOpen(document: vscode.TextDocument): void {
      for (const fn of state.openListeners) {
        fn(document);
      }
    },
    fireChange(event: vscode.TextDocumentChangeEvent): void {
      for (const fn of state.changeListeners) {
        fn(event);
      }
    },
    fireSave(document: vscode.TextDocument): void {
      for (const fn of state.saveListeners) {
        fn(document);
      }
    },
    fireClose(document: vscode.TextDocument): void {
      for (const fn of state.closeListeners) {
        fn(document);
      }
    },
    codeActionProvider: () => state.registeredActionProvider,
    linkProvider: () => state.registeredLinkProvider,
  };
}

export function makeUri(raw: string, fsPathOverride?: string): vscode.Uri {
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

export function spawnFakeLspServer(
  spawnedPaths: string[],
  seenNotifications?: RecordedNotification[],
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
      incoming = drainFakeServerBuffer(
        Buffer.concat([incoming, chunk]),
        sendFrame,
        seenNotifications,
      );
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

function createHarnessState(
  workspaceRoot: string,
  documents: vscode.TextDocument[],
  initialEnabled: boolean,
): HarnessState {
  return {
    folderUri: makeUri(`file:///${workspaceRoot.replace(/\\/gu, "/")}`, workspaceRoot),
    documents,
    outputLines: [],
    diagnosticsByUri: new Map<string, readonly vscode.Diagnostic[]>(),
    watchers: [],
    openListeners: [],
    changeListeners: [],
    saveListeners: [],
    closeListeners: [],
    configListeners: [],
    statusBar: {
      text: "",
      tooltip: undefined,
      command: undefined,
      show(): void {},
      hide(): void {},
      dispose(): void {},
    },
    extensionEnabled: initialEnabled,
    registeredActionProvider: undefined,
    registeredLinkProvider: undefined,
  };
}

function createFakeHost(state: HarnessState): EditorHost {
  return {
    severityError: 0,
    severityWarning: 1,
    statusAlignRight: 2,
    quickFixKind: makeKind("quickfix"),
    sourceFixAllKind: makeKind("source.fixAll"),
    parseUri: (value: string): vscode.Uri => makeUri(value),
    createPosition: (line: number, character: number): vscode.Position => ({ line, character }),
    createRange: (start: vscode.Position, end: vscode.Position): vscode.Range => ({ start, end }),
    createDiagnostic: (
      range: vscode.Range,
      message: string,
      severity: number,
    ): vscode.Diagnostic => ({ range, message, severity }),
    createWorkspaceEdit: () => ({ replace(): void {} }),
    createCodeAction: (title: string, kind?: vscode.CodeActionKind): vscode.CodeAction =>
      kind ? { title, kind } : { title },
    createDocumentLink: (range: vscode.Range, target?: vscode.Uri): vscode.DocumentLink =>
      target ? { range, target } : { range },
    createRelativePattern: (folder, pattern) => ({ baseUri: folder.uri, pattern }),
    workspace: createFakeWorkspace(state),
    languages: createFakeLanguages(state),
    window: {
      createOutputChannel() {
        return {
          appendLine(value: string): void {
            state.outputLines.push(value);
          },
          show(): void {},
          dispose(): void {},
        };
      },
      createStatusBarItem: () => state.statusBar,
    },
    commands: { registerCommand: () => noopDisposable() },
  };
}

function createFakeWorkspace(state: HarnessState): EditorHost["workspace"] {
  return {
    workspaceFolders: [{ uri: state.folderUri, name: "repo" }],
    textDocuments: state.documents,
    isTrusted: true,
    getConfiguration(section?: string, scope?: vscode.Uri) {
      return {
        get<T>(key: string, defaultValue: T): T {
          if (
            section === "tarski"
            && key === "enable"
            && scope?.toString() === state.folderUri.toString()
          ) {
            return state.extensionEnabled as T;
          }
          return defaultValue;
        },
      };
    },
    createFileSystemWatcher(globPattern): vscode.FileSystemWatcher {
      const pattern = typeof globPattern === "string" ? globPattern : globPattern.pattern;
      const watcher = createFakeWatcher(pattern);
      state.watchers.push(watcher);
      return watcher;
    },
    onDidOpenTextDocument(fn) {
      state.openListeners.push(fn);
      return noopDisposable();
    },
    onDidChangeTextDocument(fn) {
      state.changeListeners.push(fn);
      return noopDisposable();
    },
    onDidSaveTextDocument(fn) {
      state.saveListeners.push(fn);
      return noopDisposable();
    },
    onDidCloseTextDocument(fn) {
      state.closeListeners.push(fn);
      return noopDisposable();
    },
    onDidChangeConfiguration(fn) {
      state.configListeners.push(fn);
      return noopDisposable();
    },
  };
}

function createFakeLanguages(state: HarnessState): EditorHost["languages"] {
  return {
    createDiagnosticCollection() {
      return {
        set(uri, diagnostics): void {
          state.diagnosticsByUri.set(uri.toString(), diagnostics ?? []);
        },
        delete(uri): void {
          state.diagnosticsByUri.delete(uri.toString());
        },
        clear(): void {
          state.diagnosticsByUri.clear();
        },
        dispose(): void {},
      };
    },
    registerCodeActionsProvider(_selector, provider) {
      state.registeredActionProvider = provider;
      return noopDisposable();
    },
    registerDocumentLinkProvider(_selector, provider) {
      state.registeredLinkProvider = provider;
      return noopDisposable();
    },
  };
}

function createFakeWatcher(pattern: string): FakeWatcher {
  const creates: Array<(uri: vscode.Uri) => void> = [];
  const changes: Array<(uri: vscode.Uri) => void> = [];
  const deletes: Array<(uri: vscode.Uri) => void> = [];
  return {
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
}

function noopDisposable(): vscode.Disposable {
  return { dispose(): void {} };
}

function makeKind(value: string): vscode.CodeActionKind {
  return {
    value,
    append(part: string): vscode.CodeActionKind {
      return makeKind(`${value}.${part}`);
    },
  };
}

function drainFakeServerBuffer(
  incoming: Buffer,
  sendFrame: (payload: unknown) => void,
  seenNotifications?: RecordedNotification[],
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
        seenNotifications?.push({ method: message["method"], params: message["params"] });
      }
      replyFakeLspMessage(message, sendFrame);
    }
  }
  return cursor;
}

function replyFakeLspMessage(message: NarrowedRecord, sendFrame: (payload: unknown) => void): void {
  const id = message["id"];
  const method = message["method"];
  if (method === "initialize" && typeof id === "number") {
    sendFrame(makeInitializeResponse(id));
  } else if (method === "shutdown" && typeof id === "number") {
    sendFrame({ jsonrpc: "2.0", id, result: {} });
  } else if (method === "textDocument/didOpen") {
    sendFrame(makeSampleDiagnosticsNotification());
  } else if (method === "textDocument/codeAction" && typeof id === "number") {
    sendFrame(makeSampleCodeActionResponse(id));
  } else if (method === "textDocument/documentLink" && typeof id === "number") {
    sendFrame(makeSampleDocumentLinkResponse(id));
  }
}

function makeInitializeResponse(id: number): unknown {
  return {
    jsonrpc: "2.0",
    id,
    result: {
      capabilities: {
        experimental: {
          ignoredDirs: [".cache", ".git", ".venv", "node_modules", "target"],
          watchGlobs: ["tarski.toml", "docs/proofs/**/*.md", "tools/**/*.{Cargo.toml,*.rs}"],
        },
      },
    },
  };
}

function makeSampleDiagnosticsNotification(): unknown {
  return {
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
  };
}

function makeSampleCodeActionResponse(id: number): unknown {
  return {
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
  };
}

function makeSampleDocumentLinkResponse(id: number): unknown {
  return {
    jsonrpc: "2.0",
    id,
    result: [
      {
        range: { start: { line: 1, character: 4 }, end: { line: 1, character: 20 } },
        target: "file:///repo/docs/proofs/math_01.md#L7",
        tooltip: "Theorem",
      },
    ],
  };
}
