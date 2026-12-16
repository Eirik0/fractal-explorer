/** VS Code extension entrypoint adapting the ambient `vscode` module onto `RepoLintClientSession`. */

import * as vscode from "vscode";

import { RepoLintClientSession } from "./client_session.ts";
import { type EditorHost } from "./editor_host.ts";

let activeSession: RepoLintClientSession | undefined = undefined;

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  activeSession?.dispose();
  const session = new RepoLintClientSession({
    context,
    host: createEditorHost(),
  });
  activeSession = session;
  context.subscriptions.push(session);
  await session.start();
}

export function deactivate(): void {
  activeSession?.dispose();
  activeSession = undefined;
}

function createEditorHost(): EditorHost {
  return {
    severityError: vscode.DiagnosticSeverity.Error,
    severityWarning: vscode.DiagnosticSeverity.Warning,
    statusAlignRight: vscode.StatusBarAlignment.Right,
    quickFixKind: vscode.CodeActionKind.QuickFix,
    sourceFixAllKind: vscode.CodeActionKind.SourceFixAll,
    parseUri(value: string, strict?: boolean): vscode.Uri {
      return vscode.Uri.parse(value, strict);
    },
    createPosition(line: number, character: number): vscode.Position {
      return new vscode.Position(line, character);
    },
    createRange(start: vscode.Position, end: vscode.Position): vscode.Range {
      return new vscode.Range(start, end);
    },
    createDiagnostic(range: vscode.Range, message: string, severity: number): vscode.Diagnostic {
      return new vscode.Diagnostic(range, message, severity);
    },
    createWorkspaceEdit(): vscode.WorkspaceEdit {
      return new vscode.WorkspaceEdit();
    },
    createCodeAction(title: string, kind?: vscode.CodeActionKind): vscode.CodeAction {
      return new vscode.CodeAction(title, kind);
    },
    createDocumentLink(range: vscode.Range, target?: vscode.Uri): vscode.DocumentLink {
      return new vscode.DocumentLink(range, target);
    },
    createRelativePattern(folder: vscode.WorkspaceFolder, pattern: string): vscode.RelativePattern {
      return new vscode.RelativePattern(folder, pattern);
    },
    workspace: vscode.workspace,
    languages: vscode.languages,
    window: vscode.window,
    commands: vscode.commands,
  };
}
