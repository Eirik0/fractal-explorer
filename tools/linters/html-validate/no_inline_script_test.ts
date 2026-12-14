import { describe, it } from "node:test";

import { createRuleValidator, expectInvalidHtml, expectValidHtml } from "./test_support.ts";

const validator = createRuleValidator("strict-html/no-inline-script");

void describe("strict-html/no-inline-script", () => {
  void it("allows external module scripts with empty body", () => {
    expectValidHtml(validator, '<script src="./src/main.ts" type="module"></script>');
  });

  void it("ignores non-script elements", () => {
    expectValidHtml(validator, "<div>console.log(1);</div>");
  });

  void it("rejects inline scripts without a non-empty src", () => {
    expectInvalidHtml(
      validator,
      "<script>console.log(1);</script>",
      /Inline <script> content is forbidden/u,
    );
    expectInvalidHtml(
      validator,
      '<script type="module"></script>',
      /Inline <script> content is forbidden/u,
    );
    expectInvalidHtml(
      validator,
      '<script src="   " type="module"></script>',
      /Inline <script> content is forbidden/u,
    );
  });

  void it("rejects scripts that specify both src and inline body content", () => {
    expectInvalidHtml(
      validator,
      '<script src="./src/main.ts">console.log(1);</script>',
      /Inline <script> content is forbidden/u,
    );
  });

  void it("rejects inline style elements and inline event handler attributes", () => {
    expectInvalidHtml(
      validator,
      "<style>body { margin: 0; }</style>",
      /Inline <style> elements are forbidden/u,
    );
    expectInvalidHtml(
      validator,
      '<button type="button" onclick="alert(1)">Run</button>',
      /Inline event handler attribute 'onclick' is forbidden/u,
    );
  });
});
