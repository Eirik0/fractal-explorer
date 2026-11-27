import { type AstNode, type MemberLikeNode, type OxlintRule } from "./ast.types.ts";
import { getMemberKey } from "./ast.utils.ts";

export type ManglingMode = "require" | "forbid";

export const manglingUnderscoreRule: OxlintRule<readonly [ManglingMode?]> = {
  meta: {
    type: "problem",
    docs: {
      description: "Require or forbid trailing underscores on class and type members for Terser property mangling.",
    },
    schema: [
      {
        type: "string",
        enum: ["require", "forbid"],
      },
    ],
  },
  create(context) {
    const mode: ManglingMode = context.options[0] ?? "require";

    function checkMember(node: AstNode): void {
      if (node.type === "MethodDefinition" && (node as MemberLikeNode).kind === "constructor") return;
      const member = getMemberKey(node);
      if (!member) return;

      const hasTrailingUnderscore = member.name.endsWith("_");
      if (mode === "require" && !hasTrailingUnderscore) {
        context.report({
          node: member.keyNode,
          message: `Member '${member.name}' must end with a trailing underscore ('_') for Terser property mangling.`,
        });
      } else if (mode === "forbid" && hasTrailingUnderscore) {
        context.report({
          node: member.keyNode,
          message: `API member '${member.name}' must not end with a trailing underscore ('_') so wire keys are not mangled.`,
        });
      }
    }

    return {
      AccessorProperty: checkMember,
      MethodDefinition: checkMember,
      PropertyDefinition: checkMember,
      TSAbstractAccessorProperty: checkMember,
      TSAbstractMethodDefinition: checkMember,
      TSAbstractPropertyDefinition: checkMember,
      TSMethodSignature: checkMember,
      TSParameterProperty: checkMember,
      TSPropertySignature: checkMember,
    };
  },
};
