/** Injectable VS Code Extension Host boundary for zero-dependency compilation and hermetic tests. */

import type * as vscode from "./vscode.d.ts";

export interface EditorHost {
  readonly severityError: number;
  readonly severityWarning: number;
  readonly statusAlignRight: number;
  readonly quickFixKind: vscode.CodeActionKind;
  readonly sourceFixAllKind: vscode.CodeActionKind;
  parseUri(value: string, strict?: boolean): vscode.Uri;
  createPosition(line: number, character: number): vscode.Position;
  createRange(start: vscode.Position, end: vscode.Position): vscode.Range;
  createDiagnostic(range: vscode.Range, message: string, severity: number): vscode.Diagnostic;
  createWorkspaceEdit(): vscode.WorkspaceEdit;
  createCodeAction(title: string, kind?: vscode.CodeActionKind): vscode.CodeAction;
  createDocumentLink(range: vscode.Range, target?: vscode.Uri): vscode.DocumentLink;
  createRelativePattern(folder: vscode.WorkspaceFolder, pattern: string): vscode.RelativePattern;
  readonly workspace: typeof vscode.workspace;
  readonly languages: typeof vscode.languages;
  readonly window: typeof vscode.window;
  readonly commands: typeof vscode.commands;
}
