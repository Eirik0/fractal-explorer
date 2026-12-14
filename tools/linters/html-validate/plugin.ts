import { definePlugin, type Plugin } from "html-validate";

import { AttrSortedRule } from "./attr_sorted.ts";
import { NoInlineScriptRule } from "./no_inline_script.ts";
import { RequireMainRule } from "./require_main.ts";

const strictHtmlPlugin: Plugin = definePlugin({
  name: "strict-html",
  rules: {
    "strict-html/attr-sorted": AttrSortedRule,
    "strict-html/no-inline-script": NoInlineScriptRule,
    "strict-html/require-main": RequireMainRule,
  },
});

export default strictHtmlPlugin;
