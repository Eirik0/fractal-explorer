import { type OxlintRule } from "./ast_types.ts";
import { classEncapsulationRule } from "./class_encapsulation.ts";
import { declarationSpacingRule } from "./declaration_spacing.ts";
import { identifierCaseRule } from "./identifier_case.ts";
import { noInlineStyleAttributeRule } from "./no_inline_style_attribute.ts";
import { noSideEffectAssertRule } from "./no_side_effect_assert.ts";
import { pureApiContractRule } from "./pure_api_contract.ts";
import { safeUrlSinkRule } from "./safe_url_sink.ts";

export interface OxlintPlugin {
  readonly meta: {
    readonly name: string;
  };
  readonly rules: Readonly<Record<string, OxlintRule<never>>>;
}

const projectPlugin: OxlintPlugin = {
  meta: {
    name: "project",
  },
  rules: {
    "class-encapsulation": classEncapsulationRule,
    "declaration-spacing": declarationSpacingRule,
    "identifier-case": identifierCaseRule,
    "no-inline-style-attribute": noInlineStyleAttributeRule,
    "no-side-effect-assert": noSideEffectAssertRule,
    "pure-api-contract": pureApiContractRule,
    "safe-url-sink": safeUrlSinkRule,
  },
};

export default projectPlugin;
