import {
  type AstNode,
  type CallExpressionNode,
  type IdentifierNode,
  type MemberExpressionNode,
  type OxlintRule,
} from "./ast.types.ts";
import { getStaticString, unwrapChain } from "./ast.utils.ts";

function getCalleeMethodName(calleeNode: AstNode): string | undefined {
  const callee = unwrapChain(calleeNode);
  if (callee.type !== "MemberExpression") return undefined;
  const member = callee as MemberExpressionNode;
  if (member.computed) {
    return getStaticString(member.property);
  }
  return member.property.type === "Identifier" ? (member.property as IdentifierNode).name : undefined;
}

export const noInlineStyleAttributeRule: OxlintRule = {
  meta: {
    type: "problem",
    docs: {
      description:
        "Forbid setAttribute('style', ...) and setAttributeNS(..., 'style', ...) because strict CSP style-src 'self' blocks inline style attributes.",
    },
    schema: [],
  },
  create(context) {
    return {
      CallExpression(node: CallExpressionNode): void {
        const methodName = getCalleeMethodName(node.callee);
        let attributeArgument: AstNode | undefined = undefined;
        if (methodName === "setAttribute") {
          attributeArgument = node.arguments[0];
        } else if (methodName === "setAttributeNS") {
          attributeArgument = node.arguments[1];
        }
        if (!attributeArgument) return;

        const attributeName = getStaticString(attributeArgument);
        if (attributeName?.toLowerCase() === "style") {
          context.report({
            node,
            message:
              "Setting the inline 'style' attribute via setAttribute/setAttributeNS is blocked by strict CSP (style-src 'self'); use CSSOM element.style properties or CSS classes instead.",
          });
        }
      },
    };
  },
};
