import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import { registerHooks } from "node:module";
import * as os from "node:os";
import * as path from "node:path";
import { test } from "node:test";

const MOCK_VSCODE_SOURCE: string = `
const makeKind = (value) => ({ value, append: (p) => makeKind(value + "." + p) });
const noopDisp = () => ({ dispose() {} });
export const DiagnosticSeverity = { Error: 0, Warning: 1, Information: 2, Hint: 3 };
export const StatusBarAlignment = { Left: 1, Right: 2 };
export const CodeActionKind = { QuickFix: makeKind("quickfix"), SourceFixAll: makeKind("source.fixAll") };
export const Uri = {
  file: (fsPath) => ({ scheme: "file", fsPath, toString: () => "file:///" + fsPath }),
  parse: (raw) => ({ scheme: "file", fsPath: raw, toString: () => raw }),
};
export class Position { constructor(line, character) { this.line = line; this.character = character; } }
export class Range { constructor(start, end) { this.start = start; this.end = end; } }
export class Diagnostic { constructor(range, message, severity) { this.range = range; this.message = message; this.severity = severity; } }
export class WorkspaceEdit { replace() {} }
export class CodeAction { constructor(title, kind) { this.title = title; this.kind = kind; } }
export class DocumentLink { constructor(range, target) { this.range = range; this.target = target; } }
export class RelativePattern { constructor(folder, pattern) { this.baseUri = folder.uri; this.pattern = pattern; } }
export const workspace = {
  workspaceFolders: undefined,
  textDocuments: [],
  isTrusted: true,
  getConfiguration: () => ({ get: (_k, d) => d }),
  createFileSystemWatcher: () => ({ onDidCreate: noopDisp, onDidChange: noopDisp, onDidDelete: noopDisp, dispose() {} }),
  onDidOpenTextDocument: noopDisp,
  onDidChangeTextDocument: noopDisp,
  onDidSaveTextDocument: noopDisp,
  onDidCloseTextDocument: noopDisp,
  onDidChangeConfiguration: noopDisp,
};
export const languages = {
  createDiagnosticCollection: () => ({ set() {}, delete() {}, clear() {}, dispose() {} }),
  registerCodeActionsProvider: noopDisp,
  registerDocumentLinkProvider: noopDisp,
};
export const window = {
  createOutputChannel: () => ({ appendLine() {}, show() {}, dispose() {} }),
  createStatusBarItem: () => ({ text: "", tooltip: undefined, command: undefined, show() {}, hide() {}, dispose() {} }),
};
export const commands = { registerCommand: noopDisp };
`;

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier === "vscode") {
      return {
        shortCircuit: true,
        url: "vscode-mock://ambient/vscode.mjs",
      };
    }
    return nextResolve(specifier, context);
  },
  load(url, context, nextLoad) {
    if (url === "vscode-mock://ambient/vscode.mjs") {
      return {
        shortCircuit: true,
        format: "module",
        source: MOCK_VSCODE_SOURCE,
      };
    }
    return nextLoad(url, context);
  },
});

void test("activate and deactivate manage extension subscription lifecycle cleanly", async () => {
  const ext = await import("./extension.ts");
  const tmpStorage = fs.mkdtempSync(path.join(os.tmpdir(), "repo-lint-ext-test-"));
  try {
    const context = {
      subscriptions: [] as Array<{ dispose(): void }>,
      globalStorageUri: {
        scheme: "file",
        fsPath: tmpStorage,
        toString: () => `file:///${tmpStorage}`,
      },
    };
    await ext.activate(context);
    assert.equal(context.subscriptions.length, 1);
    ext.deactivate();
  } finally {
    fs.rmSync(tmpStorage, { recursive: true, force: true });
  }
});
