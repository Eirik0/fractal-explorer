import * as assert from "node:assert/strict";
import { test } from "node:test";

import {
  decodeCodeActionList,
  decodeDocumentLinkList,
  decodeInitializeWatchGlobs,
  decodePublishDiagnostics,
} from "./lsp_codec.ts";

void test("decodes valid publishDiagnostics, codeActions, and documentLinks while rejecting malformed items", () => {
  assert.equal(decodePublishDiagnostics("bad"), undefined);

  const pub = decodePublishDiagnostics({
    uri: "file:///C:/repo/src/lib.rs",
    version: 3,
    diagnostics: [
      {
        range: { start: { line: 1, character: 2 }, end: { line: 1, character: 8 } },
        severity: 1,
        code: "rust-derive-sorted",
        source: "repo_lint",
        message: "sort derives",
      },
      { malformed: true },
    ],
  });
  assert.ok(pub);
  assert.equal(pub.uri, "file:///C:/repo/src/lib.rs");
  assert.equal(pub.version, 3);
  assert.equal(pub.diagnostics.length, 1);
  assert.equal(pub.diagnostics[0]?.code, "rust-derive-sorted");

  const actions = decodeCodeActionList([
    {
      title: "Fix `rust-derive-sorted` (repo_lint)",
      kind: "quickfix",
      isPreferred: true,
      edit: {
        changes: {
          "file:///C:/repo/src/lib.rs": [
            {
              range: { start: { line: 0, character: 9 }, end: { line: 0, character: 25 } },
              newText: "Clone, Serialize",
            },
          ],
        },
      },
    },
  ]);
  assert.equal(actions.length, 1);
  const firstAction = actions[0];
  assert.ok(firstAction);
  assert.equal(firstAction.isPreferred, true);
  assert.equal(
    firstAction.edit?.changes["file:///C:/repo/src/lib.rs"]?.[0]?.newText,
    "Clone, Serialize",
  );

  const links = decodeDocumentLinkList([
    {
      range: { start: { line: 2, character: 16 }, end: { line: 2, character: 35 } },
      target: "file:///C:/repo/docs/proofs/math_01.md#L12",
      tooltip: "Theorem",
    },
  ]);
  assert.equal(links.length, 1);
  assert.equal(links[0]?.target, "file:///C:/repo/docs/proofs/math_01.md#L12");

  assert.deepEqual(decodeInitializeWatchGlobs({}), []);
  assert.deepEqual(
    decodeInitializeWatchGlobs({
      capabilities: {
        experimental: { watchGlobs: ["repo_lint.toml", " docs/proofs/**/*.md ", 42, ""] },
      },
    }),
    ["repo_lint.toml", "docs/proofs/**/*.md"],
  );
});
