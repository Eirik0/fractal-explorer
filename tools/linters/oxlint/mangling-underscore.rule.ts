import { type AstNode, type MemberLikeNode, type OxlintRule, type RuleContext } from "./ast.types.ts";
import { getMemberKey } from "./ast.utils.ts";

export type ManglingMode = "require" | "forbid";

function checkMember(context: RuleContext<readonly [ManglingMode?]>, mode: ManglingMode, node: AstNode): void {
  const memberLike = node as MemberLikeNode;
  if (node.type === "MethodDefinition" && memberLike.kind === "constructor") return;
  const member = getMemberKey(node);
  if (!member) return;

  const hasTrailingUnderscore = member.name.endsWith("_");
  if (mode === "require" && !hasTrailingUnderscore) {
    context.report({
      node: member.keyNode,
      message: `Member '${member.name}' must end with a trailing underscore ('_') for Terser property mangling.`,
    });
    return;
  }

  if (mode === "forbid") {
    if (hasTrailingUnderscore) {
      context.report({
        node: member.keyNode,
        message: `API member '${member.name}' must not end with a trailing underscore ('_') so wire keys are not mangled.`,
      });
    }
    if (node.type === "TSPropertySignature" && memberLike.readonly !== true) {
      context.report({
        node: member.keyNode,
        message: `API property '${member.name}' must be marked 'readonly'.`,
      });
    }
  }
}

function rejectRuntimeInApi(context: RuleContext<readonly [ManglingMode?]>, mode: ManglingMode, node: AstNode): void {
  if (mode !== "forbid") return;
  context.report({
    node,
    message: "Runtime declarations are forbidden in API contract files; move runtime code outside *api.ts.",
  });
}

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
    const visitMember = (node: AstNode): void => checkMember(context, mode, node);
    const visitRuntime = (node: AstNode): void => rejectRuntimeInApi(context, mode, node);

    return {
      AccessorProperty: visitMember,
      ClassDeclaration: visitRuntime,
      ClassExpression: visitRuntime,
      FunctionDeclaration: visitRuntime,
      MethodDefinition: visitMember,
      PropertyDefinition: visitMember,
      TSAbstractAccessorProperty: visitMember,
      TSAbstractMethodDefinition: visitMember,
      TSAbstractPropertyDefinition: visitMember,
      TSMethodSignature: visitMember,
      TSParameterProperty: visitMember,
      TSPropertySignature: visitMember,
      VariableDeclaration: visitRuntime,
    };
  },
};
