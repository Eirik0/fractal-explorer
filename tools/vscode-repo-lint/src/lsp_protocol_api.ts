/** Pure deep-readonly JSON-RPC 2.0 and LSP 3.17 wire contracts for `repo_lint lsp`. */

export const LSP_DIAGNOSTIC_SOURCE: string = "repo_lint";
export const LSP_SEVERITY_WARNING: number = 2;
export const CODE_ACTION_QUICKFIX: string = "quickfix";
export const CODE_ACTION_FIX_ALL_REPO_LINT: string = "source.fixAll.repo-lint";
export const MAX_LSP_FRAME_BYTES: number = 16_777_216;
export const DEFAULT_RPC_TIMEOUT_MS: number = 10_000;

export interface LspPosition {
  readonly line: number;
  readonly character: number;
}

export interface LspRange {
  readonly start: LspPosition;
  readonly end: LspPosition;
}

export interface LspTextEdit {
  readonly range: LspRange;
  readonly newText: string;
}

export interface LspDiagnostic {
  readonly range: LspRange;
  readonly severity: number;
  readonly code: string;
  readonly source: string;
  readonly message: string;
}

export interface LspPublishDiagnosticsParams {
  readonly uri: string;
  readonly version?: number;
  readonly diagnostics: readonly LspDiagnostic[];
}

export interface LspDocumentLink {
  readonly range: LspRange;
  readonly target: string;
  readonly tooltip?: string;
}

export interface LspWorkspaceEdit {
  readonly changes: {
    readonly [uri: string]: readonly LspTextEdit[];
  };
}

export interface LspCodeAction {
  readonly title: string;
  readonly kind: string;
  readonly isPreferred?: boolean;
  readonly diagnostics?: readonly LspDiagnostic[];
  readonly edit?: LspWorkspaceEdit;
}

export interface JsonRpcRequestMessage {
  readonly jsonrpc: "2.0";
  readonly id: number;
  readonly method: string;
  readonly params?: unknown;
}

export interface JsonRpcNotificationMessage {
  readonly jsonrpc: "2.0";
  readonly method: string;
  readonly params?: unknown;
}

export type JsonRpcOutgoingMessage = JsonRpcNotificationMessage | JsonRpcRequestMessage;
