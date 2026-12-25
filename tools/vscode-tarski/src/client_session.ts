/** Lifecycle, shadow-binary hot-reload, diagnostics, CodeAction, and DocumentLink session over `tarski lsp`. */

import { spawn } from "node:child_process";
import * as path from "node:path";
import { type Readable, type Writable } from "node:stream";

import { ShadowBinaryManager, resolvePrebuiltBinary } from "./binary_locator.ts";
import { type EditorHost } from "./editor_host.ts";
import { JsonRpcStreamTransport } from "./jsonrpc_transport.ts";
import {
  type InitializeWatchConfig,
  decodeCodeActionList,
  decodeDocumentLinkList,
  decodeInitializeWatchConfig,
  decodePublishDiagnostics,
} from "./lsp_codec.ts";
import {
  CODE_ACTION_FIX_ALL_TARSKI,
  CODE_ACTION_QUICKFIX,
  LSP_DIAGNOSTIC_SOURCE,
  LSP_SEVERITY_WARNING,
  type LspCodeAction,
  type LspDiagnostic,
  type LspRange,
} from "./lsp_protocol_api.ts";
import type * as vscode from "./vscode.d.ts";

const RESTART_COMMAND_ID: string = "tarski.restartServer";
const SHOW_OUTPUT_COMMAND_ID: string = "tarski.showOutput";
const BINARY_WATCH_GLOB: string = "tools/tarski/target/{debug,release}/tarski*";
const WATCHER_DEBOUNCE_MS: number = 150;
const DID_SAVE_SUPPRESS_TTL_MS: number = 750;
const MAX_PENDING_WATCH_EVENTS: number = 64;
const FILE_CHANGE_CREATED: number = 1;
const FILE_CHANGE_CHANGED: number = 2;
const FILE_CHANGE_DELETED: number = 3;

export interface SpawnedLspProcess {
  readonly stdin: Writable;
  readonly stdout: Readable;
  readonly stderr: Readable;
  onExit(listener: (code: number | undefined, error?: Error) => void): void;
  kill(): void;
}

export type LspProcessSpawner = (
  binaryPath: string,
  args: readonly string[],
  cwd: string,
) => SpawnedLspProcess;

export interface ClientSessionOptions {
  readonly context: vscode.ExtensionContext;
  readonly host: EditorHost;
  readonly spawner?: LspProcessSpawner;
  readonly platform?: NodeJS.Platform;
}

export class TarskiClientSession
  implements vscode.CodeActionProvider, vscode.Disposable, vscode.DocumentLinkProvider
{
  readonly #host: EditorHost;
  readonly #spawner: LspProcessSpawner;
  readonly #platform: NodeJS.Platform;
  readonly #output: vscode.OutputChannel;
  readonly #diagnostics: vscode.DiagnosticCollection;
  readonly #statusBar: vscode.StatusBarItem;
  readonly #shadowManager: ShadowBinaryManager;
  readonly #workspaceFolder: vscode.WorkspaceFolder | undefined;
  readonly #subscriptions: vscode.Disposable[] = [];
  readonly #dynamicWatchSubscriptions: vscode.Disposable[] = [];
  readonly #recentSavedAtByUri: Map<string, number> = new Map<string, number>();
  readonly #pendingWatchChanges: Map<string, number> = new Map<string, number>();
  #ignoredDirs: ReadonlySet<string> = new Set<string>();
  #transport: JsonRpcStreamTransport | undefined = undefined;
  #process: SpawnedLspProcess | undefined = undefined;
  #watchDebounceTimer: ReturnType<typeof setTimeout> | undefined = undefined;
  #pendingWatchOverflow: boolean = false;
  #disposed: boolean = false;
  #unbuiltNoticeLogged: boolean = false;
  #transitionChain: Promise<void> = Promise.resolve();

  constructor(options: ClientSessionOptions) {
    this.#host = options.host;
    this.#spawner = options.spawner ?? defaultSpawnLspProcess;
    this.#platform = options.platform ?? process.platform;
    this.#output = this.#host.window.createOutputChannel("Tarski");
    this.#diagnostics = this.#host.languages.createDiagnosticCollection(LSP_DIAGNOSTIC_SOURCE);
    this.#statusBar = this.#host.window.createStatusBarItem(this.#host.statusAlignRight, 90);
    const shadowRoot = path.join(options.context.globalStorageUri.fsPath, "shadow-bin");
    this.#shadowManager = new ShadowBinaryManager(shadowRoot, this.#platform);
    this.#workspaceFolder = this.#host.workspace.workspaceFolders?.[0];
    this.#registerHostHooks();
  }

  public start(): Promise<void> {
    return this.#enqueueTransition(() => this.#startInternal());
  }

  public restart(): Promise<void> {
    return this.#enqueueTransition(async () => {
      await this.#stopActiveTransport();
      await this.#startInternal();
    });
  }

  public waitForIdle(): Promise<void> {
    return this.#transitionChain;
  }

  public async provideCodeActions(
    document: vscode.TextDocument,
    range: vscode.Range,
    context: vscode.CodeActionContext,
    token: vscode.CancellationToken,
  ): Promise<vscode.CodeAction[]> {
    const active = this.#transport;
    if (
      !active
      || active.isClosed()
      || token.isCancellationRequested
      || !isFileDocument(document)
      || this.#isIgnoredDocumentPath(document.uri.fsPath)
    ) {
      return [];
    }
    const onlyFilter = context.only ? [context.only.value] : undefined;
    try {
      const response = await active.sendRequest("textDocument/codeAction", {
        textDocument: { uri: document.uri.toString() },
        range: toLspRange(range),
        context: {
          diagnostics: [],
          ...(onlyFilter !== undefined ? { only: onlyFilter } : {}),
        },
      });
      return decodeCodeActionList(response).map(item => this.#toCodeAction(item));
    } catch {
      return [];
    }
  }

  public async provideDocumentLinks(
    document: vscode.TextDocument,
    token: vscode.CancellationToken,
  ): Promise<vscode.DocumentLink[]> {
    const active = this.#transport;
    if (
      !active
      || active.isClosed()
      || token.isCancellationRequested
      || !isFileDocument(document)
      || this.#isIgnoredDocumentPath(document.uri.fsPath)
    ) {
      return [];
    }
    try {
      const response = await active.sendRequest("textDocument/documentLink", {
        textDocument: { uri: document.uri.toString() },
      });
      return decodeDocumentLinkList(response).map(item => {
        const link = this.#host.createDocumentLink(
          this.#toRange(item.range),
          this.#host.parseUri(item.target, true),
        );
        if (item.tooltip !== undefined) {
          link.tooltip = item.tooltip;
        }
        return link;
      });
    } catch {
      return [];
    }
  }

  public dispose(): void {
    if (this.#disposed) {
      return;
    }
    this.#disposed = true;
    for (const subscription of this.#subscriptions) {
      subscription.dispose();
    }
    this.#subscriptions.length = 0;
    void this.#stopActiveTransport();
    this.#diagnostics.dispose();
    this.#statusBar.dispose();
    this.#output.dispose();
  }

  #registerHostHooks(): void {
    const selector = [{ scheme: "file" }] as const;
    const fixAllKind = this.#host.sourceFixAllKind.append("tarski");
    this.#subscriptions.push(
      this.#host.commands.registerCommand(RESTART_COMMAND_ID, () => this.restart()),
      this.#host.commands.registerCommand(SHOW_OUTPUT_COMMAND_ID, () => {
        this.#output.show(true);
      }),
      this.#host.languages.registerCodeActionsProvider(selector, this, {
        providedCodeActionKinds: [this.#host.quickFixKind, fixAllKind],
      }),
      this.#host.languages.registerDocumentLinkProvider(selector, this),
      this.#host.workspace.onDidOpenTextDocument(document => {
        this.#sendDidOpen(document);
      }),
      this.#host.workspace.onDidChangeTextDocument(event => {
        this.#sendDidChange(event);
      }),
      this.#host.workspace.onDidSaveTextDocument(document => {
        this.#handleDocumentSaved(document);
      }),
      this.#host.workspace.onDidCloseTextDocument(document => {
        this.#sendDidClose(document);
      }),
      this.#host.workspace.onDidChangeConfiguration(event => {
        if (event.affectsConfiguration("tarski", this.#workspaceFolder?.uri)) {
          void this.restart();
        }
      }),
    );
    this.#registerBinaryWatcher();
  }

  #registerBinaryWatcher(): void {
    const folder = this.#workspaceFolder;
    if (!folder) {
      return;
    }
    const binWatcher = this.#host.workspace.createFileSystemWatcher(
      this.#host.createRelativePattern(folder, BINARY_WATCH_GLOB),
    );

    const checkBinaryChange = (): void => {
      if (this.#isExtensionEnabled() && this.#shouldReloadForBinaryUpdate(folder.uri.fsPath)) {
        void this.restart();
      }
    };

    this.#subscriptions.push(
      binWatcher,
      binWatcher.onDidCreate(checkBinaryChange),
      binWatcher.onDidChange(checkBinaryChange),
      binWatcher.onDidDelete(checkBinaryChange),
    );
  }

  #enqueueTransition(step: () => Promise<void>): Promise<void> {
    const next = this.#transitionChain.then(step, step);
    this.#transitionChain = next.catch(() => {});
    return next;
  }

  async #startInternal(): Promise<void> {
    if (this.#disposed || !this.#host.workspace.isTrusted) {
      return;
    }
    if (!this.#isExtensionEnabled()) {
      this.#enterDisabledStandby();
      return;
    }
    const folder = this.#workspaceFolder;
    if (!folder) {
      return;
    }
    const workspaceRoot = folder.uri.fsPath;
    const configuredPath = this.#configuredServerPath();
    const resolved = resolvePrebuiltBinary(workspaceRoot, configuredPath, this.#platform);
    if (!resolved) {
      this.#enterUnbuiltStandby();
      return;
    }

    this.#unbuiltNoticeLogged = false;
    const traceEnabled = this.#isTraceEnabled();
    let pendingTransport: JsonRpcStreamTransport | undefined = undefined;

    try {
      const staged = this.#shadowManager.stage(resolved);
      const child = this.#spawner(
        staged.shadowPath,
        ["lsp", "--root", workspaceRoot],
        workspaceRoot,
      );
      this.#process = child;
      pendingTransport = this.#attachChildTransport(child, traceEnabled);

      const initResult = await pendingTransport.sendRequest("initialize", {
        processId: process.pid,
        rootUri: folder.uri.toString(),
        workspaceFolders: [{ uri: folder.uri.toString(), name: folder.name }],
        capabilities: {},
      });
      if (this.#isInactiveForChild(child)) {
        pendingTransport.close("client session disposed during initialize");
        child.kill();
        return;
      }
      this.#transport = pendingTransport;
      const watchConfig = decodeInitializeWatchConfig(initResult);
      this.#replaceWorkspaceWatchers(folder, watchConfig);
      pendingTransport.sendNotification("initialized", {});
      this.#enterRunningStatus(resolved.sourcePath);
      for (const document of this.#host.workspace.textDocuments) {
        this.#sendDidOpen(document);
      }
    } catch (error) {
      pendingTransport?.close("initialize failed");
      this.#logInitFailure(error);
      await this.#stopActiveTransport();
    }
  }

  #isInactiveForChild(child: SpawnedLspProcess): boolean {
    return this.#disposed || this.#process !== child;
  }

  #attachChildTransport(child: SpawnedLspProcess, traceEnabled: boolean): JsonRpcStreamTransport {
    child.stderr.on("data", (chunk: Buffer | string) => {
      const message = typeof chunk === "string" ? chunk : chunk.toString("utf8");
      if (!this.#disposed && message.trim().length > 0) {
        this.#output.appendLine(message.trimEnd());
      }
    });
    const transport = new JsonRpcStreamTransport({
      input: child.stdout,
      output: child.stdin,
      onNotification: (method, params) => {
        this.#handleServerNotification(method, params);
      },
      ...(traceEnabled
        ? {
            onTrace: (line: string) => {
              if (!this.#disposed) {
                this.#output.appendLine(line);
              }
            },
          }
        : {}),
    });
    child.onExit((_code, spawnError) => {
      transport.close(spawnError ? spawnError.message : "tarski lsp process exited");
    });
    return transport;
  }

  #replaceWorkspaceWatchers(
    folder: vscode.WorkspaceFolder,
    watchConfig: InitializeWatchConfig,
  ): void {
    this.#clearWorkspaceWatchers();
    this.#ignoredDirs = new Set(watchConfig.ignoredDirs);

    for (const glob of watchConfig.watchGlobs) {
      const workspaceWatcher = this.#host.workspace.createFileSystemWatcher(
        this.#host.createRelativePattern(folder, glob),
      );
      this.#dynamicWatchSubscriptions.push(
        workspaceWatcher,
        workspaceWatcher.onDidCreate(uri => {
          if (!this.#isIgnoredWatchPath(uri.fsPath)) {
            this.#scheduleWatchedFilesNotification(uri.toString(), FILE_CHANGE_CREATED);
          }
        }),
        workspaceWatcher.onDidChange(uri => {
          if (
            !this.#isIgnoredWatchPath(uri.fsPath)
            && !this.#wasRecentlySavedInEditor(uri.toString())
          ) {
            this.#scheduleWatchedFilesNotification(uri.toString(), FILE_CHANGE_CHANGED);
          }
        }),
        workspaceWatcher.onDidDelete(uri => {
          if (!this.#isIgnoredWatchPath(uri.fsPath)) {
            this.#scheduleWatchedFilesNotification(uri.toString(), FILE_CHANGE_DELETED);
          }
        }),
      );
    }
  }

  #wasRecentlySavedInEditor(uri: string): boolean {
    const savedAt = this.#recentSavedAtByUri.get(uri);
    if (savedAt === undefined) {
      return false;
    }
    if (Date.now() - savedAt > DID_SAVE_SUPPRESS_TTL_MS) {
      this.#recentSavedAtByUri.delete(uri);
      return false;
    }
    return true;
  }

  #scheduleWatchedFilesNotification(uri: string, changeType: number): void {
    if (!this.#pendingWatchOverflow) {
      if (
        this.#pendingWatchChanges.has(uri)
        || this.#pendingWatchChanges.size < MAX_PENDING_WATCH_EVENTS
      ) {
        this.#pendingWatchChanges.set(uri, changeType);
      } else {
        this.#pendingWatchOverflow = true;
        this.#pendingWatchChanges.clear();
      }
    }
    if (this.#watchDebounceTimer !== undefined) {
      clearTimeout(this.#watchDebounceTimer);
    }
    this.#watchDebounceTimer = setTimeout(() => {
      this.#watchDebounceTimer = undefined;
      const changes = this.#pendingWatchOverflow
        ? []
        : Array.from(this.#pendingWatchChanges, ([eventUri, type]) => ({ uri: eventUri, type }));
      this.#pendingWatchChanges.clear();
      this.#pendingWatchOverflow = false;
      this.#transport?.sendNotification("workspace/didChangeWatchedFiles", { changes });
    }, WATCHER_DEBOUNCE_MS);
  }

  #logInitFailure(error: unknown): void {
    if (this.#disposed) {
      return;
    }
    const detail = error instanceof Error ? error.message : String(error);
    this.#output.appendLine(`[tarski] Failed to initialize tarski lsp: ${detail}`);
  }

  async #stopActiveTransport(): Promise<void> {
    const activeTransport = this.#transport;
    const activeProcess = this.#process;
    this.#transport = undefined;
    this.#process = undefined;
    this.#clearWorkspaceWatchers();
    this.#diagnostics.clear();

    if (activeTransport) {
      await activeTransport.shutdownAndClose();
    }
    activeProcess?.kill();
    this.#shadowManager.releaseActiveShadow();
  }

  #clearWorkspaceWatchers(): void {
    if (this.#watchDebounceTimer !== undefined) {
      clearTimeout(this.#watchDebounceTimer);
      this.#watchDebounceTimer = undefined;
    }
    this.#pendingWatchChanges.clear();
    this.#pendingWatchOverflow = false;
    this.#recentSavedAtByUri.clear();
    this.#ignoredDirs = new Set<string>();
    for (const subscription of this.#dynamicWatchSubscriptions) {
      subscription.dispose();
    }
    this.#dynamicWatchSubscriptions.length = 0;
  }

  #enterDisabledStandby(): void {
    this.#unbuiltNoticeLogged = false;
    this.#statusBar.text = "$(circle-slash) Tarski (off)";
    this.#statusBar.tooltip =
      "Tarski is disabled in workspace settings (set 'tarski.enable' to true to activate).";
    this.#statusBar.command = undefined;
    this.#statusBar.show();
  }

  #enterUnbuiltStandby(): void {
    if (!this.#unbuiltNoticeLogged) {
      this.#unbuiltNoticeLogged = true;
      this.#output.appendLine(
        "[tarski] Prebuilt tarski binary not found. Run 'just check-tarski' (or 'cargo build --manifest-path tools/tarski/Cargo.toml --bin tarski') to activate live diagnostics.",
      );
    }
    this.#statusBar.text = "$(circle-slash) Tarski (unbuilt)";
    this.#statusBar.tooltip =
      "Prebuilt tarski binary not found. Run 'just check-tarski' to enable live Stratum S0 diagnostics (click for Output details).";
    this.#statusBar.command = SHOW_OUTPUT_COMMAND_ID;
    this.#statusBar.show();
  }

  #enterRunningStatus(sourcePath: string): void {
    this.#output.appendLine(`[tarski] Connected to tarski lsp (source: ${sourcePath})`);
    this.#statusBar.text = "$(check) Tarski";
    this.#statusBar.tooltip = `Tarski LSP active (${sourcePath}) — click to restart`;
    this.#statusBar.command = RESTART_COMMAND_ID;
    this.#statusBar.show();
  }

  #handleDocumentSaved(document: vscode.TextDocument): void {
    if (!this.#isExtensionEnabled()) {
      return;
    }
    const folder = this.#workspaceFolder;
    if (folder && this.#shouldReloadForBinaryUpdate(folder.uri.fsPath)) {
      void this.restart();
      return;
    }
    if (
      !isFileDocument(document)
      || this.#isIgnoredDocumentPath(document.uri.fsPath)
      || !this.#transport
      || this.#transport.isClosed()
    ) {
      return;
    }
    const uriText = document.uri.toString();
    this.#recordRecentEditorSave(uriText);
    this.#transport.sendNotification("textDocument/didSave", {
      textDocument: { uri: uriText },
    });
  }

  #recordRecentEditorSave(uri: string): void {
    const now = Date.now();
    for (const [key, savedAt] of this.#recentSavedAtByUri) {
      if (now - savedAt > DID_SAVE_SUPPRESS_TTL_MS) {
        this.#recentSavedAtByUri.delete(key);
      }
    }
    this.#recentSavedAtByUri.set(uri, now);
  }

  #shouldReloadForBinaryUpdate(workspaceRoot: string): boolean {
    const serverPath = this.#configuredServerPath();
    if (!this.#transport || this.#transport.isClosed()) {
      return resolvePrebuiltBinary(workspaceRoot, serverPath, this.#platform) !== undefined;
    }
    return this.#shadowManager.hasSourceChanged(workspaceRoot, serverPath);
  }

  #isExtensionEnabled(): boolean {
    return this.#config().get<boolean>("enable", true);
  }

  #configuredServerPath(): string {
    return this.#config().get<string>("serverPath", "");
  }

  #isTraceEnabled(): boolean {
    return this.#config().get<string>("trace", "off") === "messages";
  }

  #config(): vscode.WorkspaceConfiguration {
    return this.#host.workspace.getConfiguration("tarski", this.#workspaceFolder?.uri);
  }

  #sendDidOpen(document: vscode.TextDocument): void {
    if (!isFileDocument(document) || this.#isIgnoredDocumentPath(document.uri.fsPath)) {
      return;
    }
    this.#transport?.sendNotification("textDocument/didOpen", {
      textDocument: {
        uri: document.uri.toString(),
        languageId: document.languageId,
        version: document.version,
        text: document.getText(),
      },
    });
  }

  #sendDidChange(event: vscode.TextDocumentChangeEvent): void {
    if (
      !isFileDocument(event.document)
      || this.#isIgnoredDocumentPath(event.document.uri.fsPath)
      || event.contentChanges.length === 0
    ) {
      return;
    }
    this.#transport?.sendNotification("textDocument/didChange", {
      textDocument: {
        uri: event.document.uri.toString(),
        version: event.document.version,
      },
      contentChanges: event.contentChanges.map(change => ({
        range: toLspRange(change.range),
        text: change.text,
      })),
    });
  }

  #sendDidClose(document: vscode.TextDocument): void {
    if (!isFileDocument(document) || this.#isIgnoredDocumentPath(document.uri.fsPath)) {
      return;
    }
    this.#diagnostics.delete(document.uri);
    this.#transport?.sendNotification("textDocument/didClose", {
      textDocument: { uri: document.uri.toString() },
    });
  }

  #isIgnoredDocumentPath(filePath: string): boolean {
    return this.#matchesIgnoredDir(filePath, false);
  }

  #isIgnoredWatchPath(filePath: string): boolean {
    return this.#matchesIgnoredDir(filePath, true);
  }

  #matchesIgnoredDir(filePath: string, matchLeafSegment: boolean): boolean {
    const folder = this.#workspaceFolder;
    if (!folder || this.#ignoredDirs.size === 0 || filePath.length === 0) {
      return false;
    }
    const relativePath = computeWorkspaceRelativePosix(folder.uri.fsPath, filePath, this.#platform);
    if (relativePath === undefined) {
      return false;
    }
    return hasIgnoredWalkSegment(relativePath, this.#ignoredDirs, matchLeafSegment);
  }

  #handleServerNotification(method: string, params: unknown): void {
    if (method !== "textDocument/publishDiagnostics") {
      return;
    }
    const decoded = decodePublishDiagnostics(params);
    if (!decoded) {
      return;
    }
    const uri = this.#host.parseUri(decoded.uri, true);
    const converted = decoded.diagnostics.map(diagnostic => this.#toDiagnostic(diagnostic));
    this.#diagnostics.set(uri, converted);
  }

  #toCodeAction(item: LspCodeAction): vscode.CodeAction {
    const kind = this.#resolveCodeActionKind(item.kind);
    const action = this.#host.createCodeAction(item.title, kind);
    if (item.isPreferred !== undefined) {
      action.isPreferred = item.isPreferred;
    }
    if (item.diagnostics !== undefined) {
      action.diagnostics = item.diagnostics.map(d => this.#toDiagnostic(d));
    }
    if (item.edit !== undefined) {
      const workspaceEdit = this.#host.createWorkspaceEdit();
      for (const [targetUri, edits] of Object.entries(item.edit.changes)) {
        const parsedUri = this.#host.parseUri(targetUri, true);
        for (const edit of edits) {
          workspaceEdit.replace(parsedUri, this.#toRange(edit.range), edit.newText);
        }
      }
      action.edit = workspaceEdit;
    }
    return action;
  }

  #resolveCodeActionKind(rawKind: string): vscode.CodeActionKind {
    if (rawKind === CODE_ACTION_QUICKFIX) {
      return this.#host.quickFixKind;
    }
    if (rawKind === CODE_ACTION_FIX_ALL_TARSKI) {
      return this.#host.sourceFixAllKind.append("tarski");
    }
    return this.#host.sourceFixAllKind;
  }

  #toDiagnostic(diagnostic: LspDiagnostic): vscode.Diagnostic {
    const severity =
      diagnostic.severity === LSP_SEVERITY_WARNING
        ? this.#host.severityWarning
        : this.#host.severityError;
    const item = this.#host.createDiagnostic(
      this.#toRange(diagnostic.range),
      diagnostic.message,
      severity,
    );
    item.code = diagnostic.code;
    item.source = diagnostic.source;
    return item;
  }

  #toRange(range: LspRange): vscode.Range {
    return this.#host.createRange(
      this.#host.createPosition(range.start.line, range.start.character),
      this.#host.createPosition(range.end.line, range.end.character),
    );
  }
}

function defaultSpawnLspProcess(
  binaryPath: string,
  args: readonly string[],
  cwd: string,
): SpawnedLspProcess {
  const child = spawn(binaryPath, [...args], {
    cwd,
    stdio: ["pipe", "pipe", "pipe"],
    windowsHide: true,
  });
  let settled = false;
  const exitListeners: Array<(code: number | undefined, error?: Error) => void> = [];
  let pendingOutcome: { readonly code: number | undefined; readonly error?: Error } | undefined =
    undefined;

  const notifyOnce = (code: number | undefined, error?: Error): void => {
    if (settled) {
      return;
    }
    settled = true;
    pendingOutcome = error ? { code, error } : { code };
    for (const fn of exitListeners) {
      fn(code, error);
    }
  };

  child.on("error", error => {
    notifyOnce(undefined, error);
  });
  child.on("exit", code => {
    notifyOnce(typeof code === "number" ? code : undefined);
  });

  return {
    stdin: child.stdin,
    stdout: child.stdout,
    stderr: child.stderr,
    onExit(listener: (code: number | undefined, error?: Error) => void): void {
      if (pendingOutcome) {
        listener(pendingOutcome.code, pendingOutcome.error);
        return;
      }
      exitListeners.push(listener);
    },
    kill(): void {
      if (!child.killed) {
        child.kill();
      }
    },
  };
}

function hasIgnoredWalkSegment(
  relativePath: string,
  ignoredDirs: ReadonlySet<string>,
  matchLeafSegment: boolean,
): boolean {
  const segments = relativePath.split("/");
  const lastIndex = segments.length - 1;
  return segments.some((segment, index) => {
    if (segment === ".git") {
      return true;
    }
    return (matchLeafSegment || index < lastIndex) && ignoredDirs.has(segment);
  });
}

function computeWorkspaceRelativePosix(
  workspaceRoot: string,
  filePath: string,
  platform: NodeJS.Platform,
): string | undefined {
  const normRoot = workspaceRoot.replace(/\\/gu, "/").replace(/\/+$/u, "");
  const normFile = filePath.replace(/\\/gu, "/");
  if (normRoot.length === 0 || normFile.length === 0) {
    return undefined;
  }
  const rootPrefix = `${normRoot}/`;
  if (normFile.startsWith(rootPrefix)) {
    return normFile.slice(rootPrefix.length);
  }
  if (
    platform === "win32"
    && normFile.length >= rootPrefix.length
    && normFile.slice(0, rootPrefix.length).toLowerCase() === rootPrefix.toLowerCase()
  ) {
    return normFile.slice(rootPrefix.length);
  }
  return undefined;
}

function isFileDocument(document: vscode.TextDocument): boolean {
  return document.uri.scheme === "file";
}

function toLspRange(range: vscode.Range): LspRange {
  return {
    start: { line: range.start.line, character: range.start.character },
    end: { line: range.end.line, character: range.end.character },
  };
}
