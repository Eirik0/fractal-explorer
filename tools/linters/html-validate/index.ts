import { definePlugin, type Plugin } from "html-validate";

import { AttrSortedRule } from "./attr-sorted.rule.ts";
import { NoInlineScriptRule } from "./no-inline-script.rule.ts";
import { RequireMainRule } from "./require-main.rule.ts";

const strictHtmlPlugin: Plugin = definePlugin({
  name: "strict-html",
  rules: {
    "strict-html/attr-sorted": AttrSortedRule,
    "strict-html/no-inline-script": NoInlineScriptRule,
    "strict-html/require-main": RequireMainRule,
  },
});

export default strictHtmlPlugin;
