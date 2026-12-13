import { identifierCaseRule } from "./identifier_case.ts";
import { manglingUnderscoreRule } from "./mangling_underscore.ts";
import { noInlineStyleAttributeRule } from "./no_inline_style_attribute.ts";
import { noSideEffectAssertRule } from "./no_side_effect_assert.ts";

const projectPlugin = {
  meta: {
    name: "project",
  },
  rules: {
    "identifier-case": identifierCaseRule,
    "mangling-underscore": manglingUnderscoreRule,
    "no-inline-style-attribute": noInlineStyleAttributeRule,
    "no-side-effect-assert": noSideEffectAssertRule,
  },
};

export default projectPlugin;
