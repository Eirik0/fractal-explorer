/** Visual Studio Code Extension Host module declarations for zero-dependency compilation. */

export interface Disposable {
  dispose(): void;
}

export interface Uri {
  readonly scheme: string;
  readonly fsPath: string;
  toString(): string;
}

export const Uri: {
  file(filePath: string): Uri;
  parse(value: string, strict?: boolean): Uri;
};

export interface Position {
  readonly line: number;
  readonly character: number;
}

export const Position: {
  new (line: number, character: number): Position;
};

export interface Range {
  readonly start: Position;
  readonly end: Position;
}

export const Range: {
  new (start: Position, end: Position): Range;
};

export const DiagnosticSeverity: {
  readonly Error: number;
  readonly Warning: number;
  readonly Information: number;
  readonly Hint: number;
};

export interface Diagnostic {
  readonly range: Range;
  readonly message: string;
  readonly severity: number;
  code?: string;
  source?: string;
}

export const Diagnostic: {
  new (range: Range, message: string, severity: number): Diagnostic;
};

export interface DiagnosticCollection extends Disposable {
  set(uri: Uri, diagnostics: readonly Diagnostic[] | undefined): void;
  delete(uri: Uri): void;
  clear(): void;
}

export interface WorkspaceEdit {
  replace(uri: Uri, range: Range, newText: string): void;
}

export const WorkspaceEdit: {
  new (): WorkspaceEdit;
};

export interface CodeActionKind {
  readonly value: string;
  append(parts: string): CodeActionKind;
}

export const CodeActionKind: {
  readonly QuickFix: CodeActionKind;
  readonly SourceFixAll: CodeActionKind;
};

export interface CodeAction {
  readonly title: string;
  readonly kind?: CodeActionKind;
  edit?: WorkspaceEdit;
  diagnostics?: Diagnostic[];
  isPreferred?: boolean;
}

export const CodeAction: {
  new (title: string, kind?: CodeActionKind): CodeAction;
};

export interface CodeActionContext {
  readonly diagnostics: readonly Diagnostic[];
  readonly only: CodeActionKind | undefined;
}

export interface CancellationToken {
  readonly isCancellationRequested: boolean;
}

export interface TextDocument {
  readonly uri: Uri;
  readonly languageId: string;
  readonly version: number;
  getText(): string;
}

export interface TextDocumentContentChangeEvent {
  readonly range: Range;
  readonly text: string;
}

export interface TextDocumentChangeEvent {
  readonly document: TextDocument;
  readonly contentChanges: readonly TextDocumentContentChangeEvent[];
}

export interface CodeActionProvider {
  provideCodeActions(
    document: TextDocument,
    range: Range,
    context: CodeActionContext,
    token: CancellationToken,
  ): Promise<CodeAction[]>;
}

export interface CodeActionProviderMetadata {
  readonly providedCodeActionKinds?: readonly CodeActionKind[];
}

export interface DocumentLink {
  readonly range: Range;
  readonly target?: Uri;
  tooltip?: string;
}

export const DocumentLink: {
  new (range: Range, target?: Uri): DocumentLink;
};

export interface DocumentLinkProvider {
  provideDocumentLinks(document: TextDocument, token: CancellationToken): Promise<DocumentLink[]>;
}

export interface DocumentFilter {
  readonly scheme: string;
}

export interface OutputChannel extends Disposable {
  appendLine(value: string): void;
  show(preserveFocus?: boolean): void;
}

export const StatusBarAlignment: {
  readonly Left: number;
  readonly Right: number;
};

export interface StatusBarItem extends Disposable {
  text: string;
  tooltip: string | undefined;
  command: string | undefined;
  show(): void;
  hide(): void;
}

export interface FileSystemWatcher extends Disposable {
  onDidCreate(listener: (uri: Uri) => void): Disposable;
  onDidChange(listener: (uri: Uri) => void): Disposable;
  onDidDelete(listener: (uri: Uri) => void): Disposable;
}

export interface WorkspaceFolder {
  readonly uri: Uri;
  readonly name: string;
}

export interface RelativePattern {
  readonly baseUri: Uri;
  readonly pattern: string;
}

export const RelativePattern: {
  new (base: WorkspaceFolder, pattern: string): RelativePattern;
};

export interface WorkspaceConfiguration {
  get<T>(section: string, defaultValue: T): T;
}

export interface ConfigurationChangeEvent {
  affectsConfiguration(section: string, scope?: Uri): boolean;
}

export interface ExtensionContext {
  readonly subscriptions: Disposable[];
  readonly globalStorageUri: Uri;
}

export const workspace: {
  readonly workspaceFolders: readonly WorkspaceFolder[] | undefined;
  readonly textDocuments: readonly TextDocument[];
  readonly isTrusted: boolean;
  getConfiguration(section?: string, scope?: Uri): WorkspaceConfiguration;
  createFileSystemWatcher(globPattern: RelativePattern | string): FileSystemWatcher;
  onDidOpenTextDocument(listener: (document: TextDocument) => void): Disposable;
  onDidChangeTextDocument(listener: (event: TextDocumentChangeEvent) => void): Disposable;
  onDidSaveTextDocument(listener: (document: TextDocument) => void): Disposable;
  onDidCloseTextDocument(listener: (document: TextDocument) => void): Disposable;
  onDidChangeConfiguration(listener: (event: ConfigurationChangeEvent) => void): Disposable;
};

export const languages: {
  createDiagnosticCollection(name?: string): DiagnosticCollection;
  registerCodeActionsProvider(
    selector: readonly DocumentFilter[],
    provider: CodeActionProvider,
    metadata?: CodeActionProviderMetadata,
  ): Disposable;
  registerDocumentLinkProvider(
    selector: readonly DocumentFilter[],
    provider: DocumentLinkProvider,
  ): Disposable;
};

export const window: {
  createOutputChannel(name: string): OutputChannel;
  createStatusBarItem(alignment?: number, priority?: number): StatusBarItem;
};

export const commands: {
  registerCommand(command: string, callback: () => unknown): Disposable;
};
