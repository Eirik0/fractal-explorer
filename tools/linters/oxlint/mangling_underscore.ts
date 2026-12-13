import { getMemberKey, isPrimitiveLiteralInitializer, unwrapChain } from "./ast_queries.ts";
import {
  type AstNode,
  type CallExpressionNode,
  type IdentifierNode,
  type MemberExpressionNode,
  type MemberLikeNode,
  type ObjectExpressionNode,
  type OxlintRule,
  type PropertyPatternNode,
  type RuleContext,
  type VariableDeclarationNode,
  type VariableDeclaratorNode,
} from "./ast_types.ts";

type ManglingMode = "require" | "forbid";
type ManglingContext = RuleContext<readonly [ManglingMode?]>;

const DIRECT_FFI_SINKS = new Set(["postMessage", "structuredClone"]);

function isJsonReceiver(node: AstNode): boolean {
  const target = unwrapChain(node);
  if (target.type === "Identifier") {
    return (target as IdentifierNode).name === "JSON";
  }
  if (target.type !== "MemberExpression") return false;
  const member = target as MemberExpressionNode;
  return (
    !member.computed
    && member.property.type === "Identifier"
    && (member.property as IdentifierNode).name === "JSON"
  );
}

function getUntypedFfiCalleeName(calleeNode: AstNode): string | undefined {
  const callee = unwrapChain(calleeNode);
  if (callee.type === "Identifier") {
    const name = (callee as IdentifierNode).name;
    return DIRECT_FFI_SINKS.has(name) ? name : undefined;
  }
  if (callee.type !== "MemberExpression") return undefined;
  const member = callee as MemberExpressionNode;
  if (member.computed || member.property.type !== "Identifier") return undefined;

  const propName = (member.property as IdentifierNode).name;
  if (DIRECT_FFI_SINKS.has(propName)) return propName;
  return propName === "stringify" && isJsonReceiver(member.object) ? "JSON.stringify" : undefined;
}

function checkUntypedFfiCall(
  context: ManglingContext,
  mode: ManglingMode,
  node: CallExpressionNode,
): void {
  if (mode !== "require") return;
  const calleeName = getUntypedFfiCalleeName(node.callee);
  if (!calleeName) return;
  const payload = node.arguments[0];
  if (payload?.type !== "ObjectExpression") return;
  context.report({
    node: payload,
    message: `Inline object literal passed to '${calleeName}' bypasses *api.ts contract checks; bind to an explicitly typed variable or use 'satisfies'.`,
  });
}

function checkUntypedObjectExpression(
  context: ManglingContext,
  objectNode: ObjectExpressionNode,
): void {
  for (const property of objectNode.properties) {
    if (property.type !== "Property") continue;
    const member = getMemberKey(property);
    if (member && !member.name.endsWith("_")) {
      context.report({
        node: member.keyNode,
        message: `Property '${member.name}' on untyped object literal must end with a trailing underscore ('_') for Terser mangling, or add an explicit type annotation / 'satisfies' contract.`,
      });
    }
    const propValue = (property as PropertyPatternNode).value;
    if (propValue.type === "ObjectExpression") {
      checkUntypedObjectExpression(context, propValue as ObjectExpressionNode);
    }
  }
}

function checkUntypedObjectVariable(
  context: ManglingContext,
  mode: ManglingMode,
  node: VariableDeclaratorNode,
): void {
  if (mode !== "require" || node.init?.type !== "ObjectExpression") return;
  if (node.id.type === "Identifier" && Boolean((node.id as IdentifierNode).typeAnnotation)) return;
  checkUntypedObjectExpression(context, node.init as ObjectExpressionNode);
}

function checkMember(context: ManglingContext, mode: ManglingMode, node: AstNode): void {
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

function isExportedPrimitiveConst(node: AstNode): boolean {
  if (node.type !== "VariableDeclaration" || node.parent?.type !== "ExportNamedDeclaration") {
    return false;
  }
  const decl = node as VariableDeclarationNode & {
    readonly declarations?: readonly VariableDeclaratorNode[];
  };
  if (decl.kind !== "const" || !decl.declarations || decl.declarations.length === 0) {
    return false;
  }
  return decl.declarations.every(item => isPrimitiveLiteralInitializer(item.init));
}

function rejectRuntimeInApi(context: ManglingContext, mode: ManglingMode, node: AstNode): void {
  if (mode !== "forbid" || isExportedPrimitiveConst(node)) return;
  context.report({
    node,
    message:
      "Runtime declarations are forbidden in API contract files; move runtime code outside *api.ts.",
  });
}

export const manglingUnderscoreRule: OxlintRule<readonly [ManglingMode?]> = {
  meta: {
    type: "problem",
    docs: {
      description:
        "Require or forbid trailing underscores on class, type, and untyped object members for Terser property mangling.",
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
      CallExpression: (node: CallExpressionNode): void => checkUntypedFfiCall(context, mode, node),
      ClassDeclaration: visitRuntime,
      ClassExpression: visitRuntime,
      FunctionDeclaration: visitRuntime,
      MethodDefinition: visitMember,
      PropertyDefinition: visitMember,
      TSAbstractAccessorProperty: visitMember,
      TSAbstractMethodDefinition: visitMember,
      TSAbstractPropertyDefinition: visitMember,
      TSMethodSignature: visitMember,
      TSPropertySignature: visitMember,
      VariableDeclaration: visitRuntime,
      VariableDeclarator: (node: VariableDeclaratorNode): void =>
        checkUntypedObjectVariable(context, mode, node),
    };
  },
};
