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
  const record = asRecord(raw);
  if (!record || typeof record["uri"] !== "string" || !Array.isArray(record["diagnostics"])) {
    return undefined;
  }
  const diagnostics: LspDiagnostic[] = [];
  for (const item of record["diagnostics"]) {
    const parsed = decodeDiagnostic(item);
    if (parsed) {
      diagnostics.push(parsed);
    }
  }
  const version = typeof record["version"] === "number" ? record["version"] : undefined;
  if (version !== undefined) {
    return { uri: record["uri"], version, diagnostics };
  }
  return { uri: record["uri"], diagnostics };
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
    const record = asRecord(entry);
    if (!record || typeof record["target"] !== "string") {
      continue;
    }
    const range = decodeRange(record["range"]);
    if (!range) {
      continue;
    }
    const tooltip = typeof record["tooltip"] === "string" ? record["tooltip"] : undefined;
    links.push(
      tooltip !== undefined
        ? { range, target: record["target"], tooltip }
        : { range, target: record["target"] },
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
  const record = asRecord(raw);
  if (!record || typeof record["title"] !== "string" || typeof record["kind"] !== "string") {
    return undefined;
  }
  const edit = record["edit"] !== undefined ? decodeWorkspaceEdit(record["edit"]) : undefined;
  const isPreferred =
    typeof record["isPreferred"] === "boolean" ? record["isPreferred"] : undefined;
  const diagnostics = Array.isArray(record["diagnostics"])
    ? decodeDiagnosticArray(record["diagnostics"])
    : undefined;

  return {
    title: record["title"],
    kind: record["kind"],
    ...(isPreferred !== undefined ? { isPreferred } : {}),
    ...(diagnostics !== undefined ? { diagnostics } : {}),
    ...(edit !== undefined ? { edit } : {}),
  };
}

function decodeWorkspaceEdit(raw: unknown): LspWorkspaceEdit | undefined {
  const record = asRecord(raw);
  const changesRecord = record ? asRecord(record["changes"]) : undefined;
  if (!changesRecord) {
    return undefined;
  }
  const changes: Record<string, readonly LspTextEdit[]> = {};
  for (const [uri, rawEdits] of Object.entries(changesRecord)) {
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
  const record = asRecord(raw);
  if (!record || typeof record["newText"] !== "string") {
    return undefined;
  }
  const range = decodeRange(record["range"]);
  return range ? { range, newText: record["newText"] } : undefined;
}

function decodeDiagnosticArray(items: readonly unknown[]): readonly LspDiagnostic[] {
  const out: LspDiagnostic[] = [];
  for (const item of items) {
    const diagnostic = decodeDiagnostic(item);
    if (diagnostic) {
      out.push(diagnostic);
    }
  }
  return out;
}

function decodeDiagnostic(raw: unknown): LspDiagnostic | undefined {
  const record = asRecord(raw);
  if (!record || typeof record["message"] !== "string") {
    return undefined;
  }
  const range = decodeRange(record["range"]);
  if (!range) {
    return undefined;
  }
  const severity = typeof record["severity"] === "number" ? record["severity"] : 1;
  const code = typeof record["code"] === "string" ? record["code"] : "tarski";
  const source = typeof record["source"] === "string" ? record["source"] : "tarski";
  return { range, severity, code, source, message: record["message"] };
}

function decodeRange(raw: unknown): LspRange | undefined {
  const record = asRecord(raw);
  if (!record) {
    return undefined;
  }
  const start = decodePosition(record["start"]);
  const end = decodePosition(record["end"]);
  return start && end ? { start, end } : undefined;
}

function decodePosition(raw: unknown): LspPosition | undefined {
  const record = asRecord(raw);
  if (!record || typeof record["line"] !== "number" || typeof record["character"] !== "number") {
    return undefined;
  }
  return { line: record["line"], character: record["character"] };
}
