import { identifierCaseRule } from "./identifier-case.rule.ts";
import { manglingUnderscoreRule } from "./mangling-underscore.rule.ts";
import { noInlineStyleAttributeRule } from "./no-inline-style-attribute.rule.ts";
import { noJavaScriptFilesRule } from "./no-js-files.rule.ts";
import { noSideEffectAssertRule } from "./no-side-effect-assert.rule.ts";
import { noTypeScriptEnumRule } from "./no-ts-enum.rule.ts";

const projectPlugin = {
  meta: {
    name: "project",
  },
  rules: {
    "identifier-case": identifierCaseRule,
    "mangling-underscore": manglingUnderscoreRule,
    "no-inline-style-attribute": noInlineStyleAttributeRule,
    "no-js-files": noJavaScriptFilesRule,
    "no-side-effect-assert": noSideEffectAssertRule,
    "no-ts-enum": noTypeScriptEnumRule,
  },
};

export default projectPlugin;
