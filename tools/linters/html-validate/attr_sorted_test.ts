import { describe, it } from "node:test";

import { createRuleValidator, expectInvalidHtml, expectValidHtml } from "./test_support.ts";

const validator = createRuleValidator("strict-html/attr-sorted");

void describe("strict-html/attr-sorted", () => {
  void it("allows elements with zero or one attribute", () => {
    expectValidHtml(validator, '<main><canvas id="viewport-canvas"></canvas></main>');
  });

  void it("allows canonical priority attributes followed alphabetically by aria-* and data-* attributes", () => {
    expectValidHtml(
      validator,
      '<button class="tab-button" id="general-btn" name="tab" type="button" title="General" role="tab" aria-controls="general" data-a="1" data-z="2">General</button>',
    );
    expectValidHtml(validator, '<link rel="stylesheet" href="./src/style.css" />');
    expectValidHtml(validator, '<script src="./src/main.ts" type="module"></script>');
  });

  void it("rejects priority attributes in wrong relative order", () => {
    expectInvalidHtml(
      validator,
      '<button type="button" class="tab-button">General</button>',
      /expected 'class, type'/u,
    );
    expectInvalidHtml(
      validator,
      '<link href="./src/style.css" rel="stylesheet" />',
      /expected 'rel, href'/u,
    );
  });

  void it("rejects non-priority attributes placed before priority attributes or out of alphabetical order", () => {
    expectInvalidHtml(
      validator,
      '<button data-tab-target="#general" type="button">General</button>',
      /expected 'type, data-tab-target'/u,
    );
    expectInvalidHtml(validator, '<div data-z="1" data-a="2"></div>', /expected 'data-a, data-z'/u);
  });
});
