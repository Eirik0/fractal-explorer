import { unwrapChain } from "./ast_queries.ts";
import {
  type AstNode,
  type CallExpressionNode,
  type IdentifierNode,
  type ImportBindingNode,
  type ImportDeclarationNode,
  type ImportNamespaceSpecifierNode,
  type ImportSpecifierNode,
  type MemberExpressionNode,
  type OxlintRule,
  type UnaryExpressionNode,
} from "./ast_types.ts";

const ASSERT_MODULE_PATTERN = /(?:^|\/)assert\.ts$/u;

const PURE_STATIC_PREDICATES = new Set([
  "Array.isArray",
  "Number.isFinite",
  "Number.isInteger",
  "Number.isNaN",
  "Number.isSafeInteger",
  "Object.is",
]);

const SIDE_EFFECT_NODE_TYPES = new Set([
  "AssignmentExpression",
  "AwaitExpression",
  "NewExpression",
  "TaggedTemplateExpression",
  "UpdateExpression",
  "YieldExpression",
]);

function isPureStaticPredicateCall(node: CallExpressionNode): boolean {
  const callee = unwrapChain(node.callee);
  if (callee.type !== "MemberExpression") return false;
  const member = callee as MemberExpressionNode;
  if (
    member.computed
    || member.object.type !== "Identifier"
    || member.property.type !== "Identifier"
  )
    return false;
  return PURE_STATIC_PREDICATES.has(
    `${(member.object as IdentifierNode).name}.${(member.property as IdentifierNode).name}`,
  );
}

function isSideEffectNode(node: AstNode): boolean {
  if (node.type === "CallExpression") {
    return !isPureStaticPredicateCall(node as CallExpressionNode);
  }
  if (SIDE_EFFECT_NODE_TYPES.has(node.type)) return true;
  return node.type === "UnaryExpression" && (node as UnaryExpressionNode).operator === "delete";
}

function isAstRecord(value: unknown): value is AstNode {
  return (
    Boolean(value) && typeof value === "object" && "type" in (value as Record<string, unknown>)
  );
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

function isAssertCall(
  calleeNode: AstNode,
  assertNames: ReadonlySet<string>,
  assertNamespaces: ReadonlySet<string>,
): boolean {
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

function trackImportDeclaration(
  node: ImportDeclarationNode,
  assertNames: Set<string>,
  assertNamespaces: Set<string>,
): void {
  if (typeof node.source.value !== "string") return;
  const isProjectAssertModule = ASSERT_MODULE_PATTERN.test(node.source.value);

  for (const specifier of node.specifiers) {
    if (!isProjectAssertModule) {
      assertNames.delete((specifier as ImportBindingNode).local.name);
      continue;
    }
    if (specifier.type === "ImportNamespaceSpecifier") {
      assertNamespaces.add((specifier as ImportNamespaceSpecifierNode).local.name);
    } else if (specifier.type === "ImportSpecifier") {
      const named = specifier as ImportSpecifierNode;
      const importedName =
        named.imported.type === "Identifier" ? named.imported.name : String(named.imported.value);
      if (importedName === "assert") {
        assertNames.add(named.local.name);
      }
    }
  }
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
        trackImportDeclaration(node, assertNames, assertNamespaces);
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
