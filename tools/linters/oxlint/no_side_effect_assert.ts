import { unwrapChain } from "./ast_queries.ts";
import {
  type AstNode,
  type CallExpressionNode,
  type ImportBindingNode,
  type ImportDeclarationNode,
  type OxlintRule,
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

function trackImportDeclaration(
  node: ImportDeclarationNode,
  assertNames: Set<string>,
  assertNamespaces: Set<string>,
): void {
  if (typeof node.source.value !== "string") return;
  const isProjectAssertModule = ASSERT_MODULE_PATTERN.test(node.source.value);

  for (const specifier of node.specifiers) {
    trackImportSpecifier(specifier, isProjectAssertModule, assertNames, assertNamespaces);
  }
}

function trackImportSpecifier(
  specifier: ImportBindingNode,
  isProjectAssertModule: boolean,
  assertNames: Set<string>,
  assertNamespaces: Set<string>,
): void {
  switch (specifier.type) {
    case "ImportDefaultSpecifier":
      if (!isProjectAssertModule) assertNames.delete(specifier.local.name);
      return;
    case "ImportNamespaceSpecifier":
      if (isProjectAssertModule) {
        assertNamespaces.add(specifier.local.name);
      } else {
        assertNames.delete(specifier.local.name);
      }
      return;
    case "ImportSpecifier": {
      if (!isProjectAssertModule) {
        assertNames.delete(specifier.local.name);
        return;
      }
      const importedName =
        specifier.imported.type === "Identifier"
          ? specifier.imported.name
          : String(specifier.imported.value);
      if (importedName === "assert") {
        assertNames.add(specifier.local.name);
      }
      return;
    }
  }
}

function isAssertCall(
  calleeNode: AstNode,
  assertNames: ReadonlySet<string>,
  assertNamespaces: ReadonlySet<string>,
): boolean {
  const callee = unwrapChain(calleeNode);
  if (callee.type === "Identifier") {
    return assertNames.has(callee.name);
  }
  if (callee.type === "MemberExpression") {
    const target = unwrapChain(callee.object);
    return (
      !callee.computed
      && target.type === "Identifier"
      && assertNamespaces.has(target.name)
      && callee.property.type === "Identifier"
      && callee.property.name === "assert"
    );
  }
  return false;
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

function isSideEffectNode(node: AstNode): boolean {
  if (node.type === "CallExpression") {
    return !isPureStaticPredicateCall(node);
  }
  if (SIDE_EFFECT_NODE_TYPES.has(node.type)) return true;
  return node.type === "UnaryExpression" && node.operator === "delete";
}

function isPureStaticPredicateCall(node: CallExpressionNode): boolean {
  const callee = unwrapChain(node.callee);
  if (callee.type !== "MemberExpression") return false;
  if (
    callee.computed
    || callee.object.type !== "Identifier"
    || callee.property.type !== "Identifier"
  ) {
    return false;
  }
  return PURE_STATIC_PREDICATES.has(`${callee.object.name}.${callee.property.name}`);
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

function isAstRecord(value: unknown): value is AstNode {
  if (!value || typeof value !== "object" || !("type" in value)) {
    return false;
  }
  return typeof value.type === "string";
}
