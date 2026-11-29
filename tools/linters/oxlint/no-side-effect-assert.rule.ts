import {
  type AstNode,
  type CallExpressionNode,
  type ChainExpressionNode,
  type IdentifierNode,
  type ImportDeclarationNode,
  type ImportNamespaceSpecifierNode,
  type ImportSpecifierNode,
  type MemberExpressionNode,
  type OxlintRule,
  type UnaryExpressionNode,
} from "./ast.types.ts";

const ASSERT_MODULE_PATTERN = /(?:^|\/)assert\.ts$/u;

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

function isAstRecord(value: unknown): value is AstNode {
  return Boolean(value) && typeof value === "object" && "type" in (value as Record<string, unknown>);
}

function scanChildValue(value: unknown): AstNode | undefined {
  if (Array.isArray(value)) {
    for (const item of value) {
      if (!isAstRecord(item)) continue;
      const found = findSideEffectInSubtree(item);
      if (found) return found;
    }
    return undefined;
  }
  if (isAstRecord(value)) {
    return findSideEffectInSubtree(value);
  }
  return undefined;
}

function findSideEffectInSubtree(root: AstNode): AstNode | undefined {
  if (isSideEffectNode(root)) return root;

  for (const [key, value] of Object.entries(root)) {
    if (key === "parent" || key === "loc" || key === "range" || !value) continue;
    const found = scanChildValue(value);
    if (found) return found;
  }

  return undefined;
}

function unwrapChain(node: AstNode): AstNode {
  return node.type === "ChainExpression" ? (node as ChainExpressionNode).expression : node;
}

function isAssertCall(calleeNode: AstNode, assertNames: ReadonlySet<string>, assertNamespaces: ReadonlySet<string>): boolean {
  const callee = unwrapChain(calleeNode);
  if (callee.type === "Identifier") {
    return assertNames.has((callee as IdentifierNode).name);
  }
  if (callee.type === "MemberExpression") {
    const member = callee as MemberExpressionNode;
    const target = unwrapChain(member.object);
    return (
      !member.computed
      && target.type === "Identifier"
      && assertNamespaces.has((target as IdentifierNode).name)
      && member.property.type === "Identifier"
      && (member.property as IdentifierNode).name === "assert"
    );
  }
  return false;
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
    const assertNamespaces = new Set<string>();

    return {
      ImportDeclaration(node: ImportDeclarationNode): void {
        if (typeof node.source.value !== "string" || !ASSERT_MODULE_PATTERN.test(node.source.value)) return;
        for (const specifier of node.specifiers) {
          if (specifier.type === "ImportNamespaceSpecifier") {
            assertNamespaces.add((specifier as ImportNamespaceSpecifierNode).local.name);
          }
        }
      },
      ImportSpecifier(node: ImportSpecifierNode): void {
        const importedName = node.imported.type === "Identifier" ? node.imported.name : String(node.imported.value);
        if (importedName === "assert") {
          assertNames.add(node.local.name);
        }
      },
      CallExpression(node: CallExpressionNode): void {
        if (!isAssertCall(node.callee, assertNames, assertNamespaces)) return;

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
