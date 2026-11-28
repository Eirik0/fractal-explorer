import {
  type AstNode,
  type CallExpressionNode,
  type ChainExpressionNode,
  type IdentifierNode,
  type ImportSpecifierNode,
  type OxlintRule,
  type UnaryExpressionNode,
} from "./ast.types.ts";

const SIDE_EFFECT_NODE_TYPES = new Set([
  "AssignmentExpression",
  "AwaitExpression",
  "CallExpression",
  "NewExpression",
  "TaggedTemplateExpression",
  "UpdateExpression",
  "YieldExpression",
]);

function isSideEffectNode(node: AstNode): boolean {
  if (SIDE_EFFECT_NODE_TYPES.has(node.type)) return true;
  return node.type === "UnaryExpression" && (node as UnaryExpressionNode).operator === "delete";
}

function findSideEffectInSubtree(root: AstNode): AstNode | undefined {
  if (isSideEffectNode(root)) return root;

  for (const [key, value] of Object.entries(root)) {
    if (key === "parent" || key === "loc" || key === "range" || !value) continue;

    if (Array.isArray(value)) {
      for (const item of value) {
        if (item && typeof item === "object" && "type" in item) {
          const found = findSideEffectInSubtree(item as AstNode);
          if (found) return found;
        }
      }
    } else if (typeof value === "object" && "type" in value) {
      const found = findSideEffectInSubtree(value as AstNode);
      if (found) return found;
    }
  }

  return undefined;
}

export const noSideEffectAssertRule: OxlintRule = {
  meta: {
    type: "problem",
    docs: {
      description:
        "Forbid function calls and mutations inside assert(...) arguments because Terser strips assert() calls in production builds.",
    },
    schema: [],
  },
  create(context) {
    const assertNames = new Set<string>(["assert"]);

    return {
      ImportSpecifier(node: ImportSpecifierNode): void {
        const importedName = node.imported.type === "Identifier" ? node.imported.name : String(node.imported.value);
        if (importedName === "assert") {
          assertNames.add(node.local.name);
        }
      },
      CallExpression(node: CallExpressionNode): void {
        const callee = node.callee.type === "ChainExpression" ? (node.callee as ChainExpressionNode).expression : node.callee;
        if (callee.type !== "Identifier" || !assertNames.has((callee as IdentifierNode).name)) {
          return;
        }

        for (const argument of node.arguments) {
          const sideEffect = findSideEffectInSubtree(argument);
          if (sideEffect) {
            context.report({
              node: sideEffect,
              message:
                "Side-effecting expressions are forbidden inside assert(...) because assert calls are stripped from production builds; bind to a variable first.",
            });
          }
        }
      },
    };
  },
};
