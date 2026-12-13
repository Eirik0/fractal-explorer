import { getStaticString, unwrapChain } from "./ast_queries.ts";
import {
  type AssignmentExpressionNode,
  type AstNode,
  type CallExpressionNode,
  type IdentifierNode,
  type MemberExpressionNode,
  type OxlintRule,
} from "./ast_types.ts";

function getMemberPropertyName(member: MemberExpressionNode): string | undefined {
  if (member.computed) {
    return getStaticString(member.property);
  }
  return member.property.type === "Identifier"
    ? (member.property as IdentifierNode).name
    : undefined;
}

function getCalleeMethodName(calleeNode: AstNode): string | undefined {
  const callee = unwrapChain(calleeNode);
  if (callee.type !== "MemberExpression") return undefined;
  return getMemberPropertyName(callee as MemberExpressionNode);
}

function isStyleCssTextTarget(leftNode: AstNode): boolean {
  const left = unwrapChain(leftNode);
  if (left.type !== "MemberExpression") return false;
  const outer = left as MemberExpressionNode;
  if (getMemberPropertyName(outer) !== "cssText") return false;

  const styleTarget = unwrapChain(outer.object);
  if (styleTarget.type !== "MemberExpression") return false;
  return getMemberPropertyName(styleTarget as MemberExpressionNode) === "style";
}

export const noInlineStyleAttributeRule: OxlintRule = {
  meta: {
    type: "problem",
    docs: {
      description:
        "Forbid setAttribute('style', ...), setAttributeNS(..., 'style', ...), and style.cssText assignments under strict CSP style-src 'self'.",
    },
    schema: [],
  },
  create(context) {
    return {
      AssignmentExpression(node: AssignmentExpressionNode): void {
        if (isStyleCssTextTarget(node.left)) {
          context.report({
            node,
            message:
              "Assigning raw inline CSS via 'style.cssText' is forbidden under strict CSP (style-src 'self'); assign individual CSSOM element.style properties or CSS classes instead.",
          });
        }
      },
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
