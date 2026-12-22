/** Type-safe boundary decoders and URI helpers for incoming `tarski lsp` JSON-RPC payloads. */

import {
  type LspCodeAction,
  type LspDiagnostic,
  type LspDocumentLink,
  type LspPosition,
  type LspPublishDiagnosticsParams,
  type LspRange,
  type LspTextEdit,
  type LspWorkspaceEdit,
} from "./lsp_protocol_api.ts";

export interface NarrowedRecord {
  readonly [key: string]: unknown;
}

export interface InitializeWatchConfig {
  readonly watchGlobs: readonly string[];
  readonly ignoredDirs: readonly string[];
}

export function decodePublishDiagnostics(raw: unknown): LspPublishDiagnosticsParams | undefined {
  const obj = asRecord(raw);
  if (!obj || typeof obj["uri"] !== "string" || !Array.isArray(obj["diagnostics"])) {
    return undefined;
  }
  const diagnostics: LspDiagnostic[] = [];
  for (const item of obj["diagnostics"]) {
    const parsed = decodeDiagnostic(item);
    if (parsed) {
      diagnostics.push(parsed);
    }
  }
  const version = typeof obj["version"] === "number" ? obj["version"] : undefined;
  if (version !== undefined) {
    return { uri: obj["uri"], version, diagnostics };
  }
  return { uri: obj["uri"], diagnostics };
}

export function decodeCodeActionList(raw: unknown): readonly LspCodeAction[] {
  if (!Array.isArray(raw)) {
    return [];
  }
  const actions: LspCodeAction[] = [];
  for (const entry of raw) {
    const parsed = decodeSingleCodeAction(entry);
    if (parsed) {
      actions.push(parsed);
    }
  }
  return actions;
}

export function decodeDocumentLinkList(raw: unknown): readonly LspDocumentLink[] {
  if (!Array.isArray(raw)) {
    return [];
  }
  const links: LspDocumentLink[] = [];
  for (const entry of raw) {
    const obj = asRecord(entry);
    if (!obj || typeof obj["target"] !== "string") {
      continue;
    }
    const range = decodeRange(obj["range"]);
    if (!range) {
      continue;
    }
    const tooltip = typeof obj["tooltip"] === "string" ? obj["tooltip"] : undefined;
    links.push(
      tooltip !== undefined
        ? { range, target: obj["target"], tooltip }
        : { range, target: obj["target"] },
    );
  }
  return links;
}

export function decodeInitializeWatchConfig(raw: unknown): InitializeWatchConfig {
  const root = asRecord(raw);
  const caps = root ? asRecord(root["capabilities"]) : undefined;
  const experimental = caps ? asRecord(caps["experimental"]) : undefined;
  return {
    watchGlobs: decodeNonEmptyStringArray(experimental?.["watchGlobs"]),
    ignoredDirs: decodeNonEmptyStringArray(experimental?.["ignoredDirs"]),
  };
}

export function asRecord(value: unknown): NarrowedRecord | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return undefined;
  }
  return Object.fromEntries(Object.entries(value));
}

function decodeNonEmptyStringArray(raw: unknown): readonly string[] {
  if (!Array.isArray(raw)) {
    return [];
  }
  const out: string[] = [];
  for (const entry of raw) {
    if (typeof entry === "string" && entry.trim().length > 0) {
      out.push(entry.trim());
    }
  }
  return out;
}

function decodeSingleCodeAction(raw: unknown): LspCodeAction | undefined {
  const obj = asRecord(raw);
  if (!obj || typeof obj["title"] !== "string" || typeof obj["kind"] !== "string") {
    return undefined;
  }
  const edit = obj["edit"] !== undefined ? decodeWorkspaceEdit(obj["edit"]) : undefined;
  const isPreferred = typeof obj["isPreferred"] === "boolean" ? obj["isPreferred"] : undefined;
  const diagnostics = Array.isArray(obj["diagnostics"])
    ? decodeDiagnosticArray(obj["diagnostics"])
    : undefined;

  return {
    title: obj["title"],
    kind: obj["kind"],
    ...(isPreferred !== undefined ? { isPreferred } : {}),
    ...(diagnostics !== undefined ? { diagnostics } : {}),
    ...(edit !== undefined ? { edit } : {}),
  };
}

function decodeWorkspaceEdit(raw: unknown): LspWorkspaceEdit | undefined {
  const obj = asRecord(raw);
  const changesObj = obj ? asRecord(obj["changes"]) : undefined;
  if (!changesObj) {
    return undefined;
  }
  const changes: Record<string, readonly LspTextEdit[]> = {};
  for (const [uri, rawEdits] of Object.entries(changesObj)) {
    if (!Array.isArray(rawEdits)) {
      continue;
    }
    const edits: LspTextEdit[] = [];
    for (const item of rawEdits) {
      const edit = decodeTextEdit(item);
      if (edit) {
        edits.push(edit);
      }
    }
    changes[uri] = edits;
  }
  return { changes };
}

function decodeTextEdit(raw: unknown): LspTextEdit | undefined {
  const obj = asRecord(raw);
  if (!obj || typeof obj["newText"] !== "string") {
    return undefined;
  }
  const range = decodeRange(obj["range"]);
  return range ? { range, newText: obj["newText"] } : undefined;
}

function decodeDiagnosticArray(items: readonly unknown[]): readonly LspDiagnostic[] {
  const out: LspDiagnostic[] = [];
  for (const item of items) {
    const diag = decodeDiagnostic(item);
    if (diag) {
      out.push(diag);
    }
  }
  return out;
}

function decodeDiagnostic(raw: unknown): LspDiagnostic | undefined {
  const obj = asRecord(raw);
  if (!obj || typeof obj["message"] !== "string") {
    return undefined;
  }
  const range = decodeRange(obj["range"]);
  if (!range) {
    return undefined;
  }
  const severity = typeof obj["severity"] === "number" ? obj["severity"] : 1;
  const code = typeof obj["code"] === "string" ? obj["code"] : "tarski";
  const source = typeof obj["source"] === "string" ? obj["source"] : "tarski";
  return { range, severity, code, source, message: obj["message"] };
}

function decodeRange(raw: unknown): LspRange | undefined {
  const obj = asRecord(raw);
  if (!obj) {
    return undefined;
  }
  const start = decodePosition(obj["start"]);
  const end = decodePosition(obj["end"]);
  return start && end ? { start, end } : undefined;
}

function decodePosition(raw: unknown): LspPosition | undefined {
  const obj = asRecord(raw);
  if (!obj || typeof obj["line"] !== "number" || typeof obj["character"] !== "number") {
    return undefined;
  }
  return { line: obj["line"], character: obj["character"] };
}
