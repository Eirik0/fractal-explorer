import { type AstNode, type OxlintRule } from "./ast.types.ts";

export const noTypeScriptEnumRule: OxlintRule = {
  meta: {
    type: "problem",
    docs: {
      description: "Forbid TypeScript enums so constants inline cleanly during minification.",
    },
    schema: [],
  },
  create(context) {
    return {
      TSEnumDeclaration(node: AstNode): void {
        context.report({
          node,
          message: "TypeScript enums are forbidden; export primitive constants instead.",
        });
      },
    };
  },
};
