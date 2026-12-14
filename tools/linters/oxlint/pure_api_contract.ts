import { getMemberKey, isPrimitiveLiteralInitializer, unwrapChain } from "./ast_queries.ts";
import {
  type AstNode,
  type CallExpressionNode,
  type CallableContractTypeNode,
  type ExportNamedDeclarationNode,
  type ImportDeclarationNode,
  type OxlintRule,
  type ProgramNode,
  type RuleContext,
  type TsArrayTypeNode,
  type TsIndexSignatureNode,
  type TsPropertySignatureNode,
  type TsTupleTypeNode,
  type TsTypeReferenceNode,
  type VariableDeclarationNode,
} from "./ast_types.ts";

export type PureApiContractMode = "contract" | "consumer";

type PureApiContext = RuleContext<readonly [PureApiContractMode?]>;

const DIRECT_FFI_SINKS = new Set(["postMessage", "structuredClone"]);
const MUTABLE_COLLECTION_TYPES = new Set(["Array", "Map", "Set"]);

export const pureApiContractRule: OxlintRule<readonly [PureApiContractMode?]> = {
  meta: {
    type: "problem",
    docs: {
      description:
        "Enforce side-effect-free deep-readonly *_api.ts contracts and typed FFI sink payloads.",
    },
    schema: [
      {
        type: "string",
        enum: ["contract", "consumer"],
      },
    ],
  },
  create(context) {
    const mode: PureApiContractMode = context.options[0] ?? "consumer";
    if (mode === "consumer") {
      return {
        CallExpression(node: CallExpressionNode): void {
          checkUntypedFfiCall(context, node);
        },
      };
    }

    const reportCallable = (node: CallableContractTypeNode): void => {
      context.report({
        node,
        message:
          "Callable and constructable type signatures are forbidden in pure data *_api.ts contracts; move callable interfaces to transport or domain modules.",
      });
    };

    return {
      Program(node: ProgramNode): void {
        checkContractTopLevelStatements(context, node);
      },
      TSPropertySignature(node: TsPropertySignatureNode): void {
        checkContractPropertySignature(context, node);
      },
      TSIndexSignature(node: TsIndexSignatureNode): void {
        if (node.readonly !== true) {
          context.report({
            node,
            message: "API index signature must be marked 'readonly'.",
          });
        }
      },
      TSCallSignatureDeclaration: reportCallable,
      TSConstructSignatureDeclaration: reportCallable,
      TSConstructorType: reportCallable,
      TSFunctionType: reportCallable,
      TSMethodSignature: reportCallable,
      TSArrayType(node: TsArrayTypeNode): void {
        checkReadonlyTypeOperatorParent(
          context,
          node,
          "API array types must be marked 'readonly' (use 'readonly T[]').",
        );
      },
      TSTupleType(node: TsTupleTypeNode): void {
        checkReadonlyTypeOperatorParent(
          context,
          node,
          "API tuple types must be marked 'readonly' (use 'readonly [...]').",
        );
      },
      TSTypeReference(node: TsTypeReferenceNode): void {
        if (
          node.typeName.type === "Identifier"
          && MUTABLE_COLLECTION_TYPES.has(node.typeName.name)
        ) {
          context.report({
            node,
            message: `Mutable '${node.typeName.name}' collection type is forbidden in *_api.ts contracts; use 'readonly T[]', 'ReadonlyMap', or 'ReadonlySet'.`,
          });
        }
      },
    };
  },
};

function checkUntypedFfiCall(context: PureApiContext, node: CallExpressionNode): void {
  const calleeName = getUntypedFfiCalleeName(node.callee);
  if (!calleeName) return;
  const payload = node.arguments[0];
  if (payload?.type !== "ObjectExpression") return;
  context.report({
    node: payload,
    message: `Inline object literal passed to '${calleeName}' bypasses *_api.ts contract checks; bind to an explicitly typed variable or call a typed transport helper.`,
  });
}

function getUntypedFfiCalleeName(calleeNode: AstNode): string | undefined {
  const callee = unwrapChain(calleeNode);
  if (callee.type === "Identifier") {
    return DIRECT_FFI_SINKS.has(callee.name) ? callee.name : undefined;
  }
  if (
    callee.type !== "MemberExpression"
    || callee.computed
    || callee.property.type !== "Identifier"
  ) {
    return undefined;
  }
  const propName = callee.property.name;
  if (DIRECT_FFI_SINKS.has(propName)) return propName;
  return propName === "stringify" && isJsonReceiver(callee.object) ? "JSON.stringify" : undefined;
}

function isJsonReceiver(node: AstNode): boolean {
  const target = unwrapChain(node);
  if (target.type === "Identifier") {
    return target.name === "JSON";
  }
  if (target.type !== "MemberExpression") return false;
  return (
    !target.computed && target.property.type === "Identifier" && target.property.name === "JSON"
  );
}

function checkContractTopLevelStatements(context: PureApiContext, program: ProgramNode): void {
  for (const statement of program.body) {
    if (!isAllowedContractStatement(statement)) {
      context.report({
        node: statement,
        message:
          "Pure *_api.ts contracts may contain only type-only imports, deep-readonly type/interface declarations, and exported primitive-literal constants.",
      });
    }
  }
}

function isAllowedContractStatement(statement: AstNode): boolean {
  if (statement.type === "ImportDeclaration") {
    return isTypeOnlyImport(statement);
  }
  if (statement.type === "TSInterfaceDeclaration" || statement.type === "TSTypeAliasDeclaration") {
    return true;
  }
  if (statement.type === "ExportNamedDeclaration") {
    return isAllowedContractExport(statement);
  }
  return false;
}

function isTypeOnlyImport(node: ImportDeclarationNode): boolean {
  if (node.importKind === "type") return true;
  if (node.specifiers.length === 0) return false;
  return node.specifiers.every(
    specifier => specifier.type === "ImportSpecifier" && specifier.importKind === "type",
  );
}

function isAllowedContractExport(node: ExportNamedDeclarationNode): boolean {
  if (!node.declaration) {
    if (node.exportKind === "type") return true;
    return node.specifiers.length > 0 && node.specifiers.every(spec => spec.exportKind === "type");
  }
  if (
    node.declaration.type === "TSInterfaceDeclaration"
    || node.declaration.type === "TSTypeAliasDeclaration"
  ) {
    return true;
  }
  if (node.declaration.type === "VariableDeclaration") {
    return isPrimitiveConstDeclaration(node.declaration);
  }
  return false;
}

function isPrimitiveConstDeclaration(node: VariableDeclarationNode): boolean {
  if (node.kind !== "const" || node.declarations.length === 0) return false;
  return node.declarations.every(
    declarator =>
      declarator.id.type === "Identifier" && isPrimitiveLiteralInitializer(declarator.init),
  );
}

function checkContractPropertySignature(
  context: PureApiContext,
  node: TsPropertySignatureNode,
): void {
  const member = getMemberKey(node);
  const label = member?.name ?? "<computed>";
  const targetNode = member?.keyNode ?? node;

  if (member?.name.endsWith("_")) {
    context.report({
      node: targetNode,
      message: `API property '${member.name}' must not end with a trailing underscore ('_').`,
    });
  }
  if (node.readonly !== true) {
    context.report({
      node: targetNode,
      message: `API property '${label}' must be marked 'readonly'.`,
    });
  }
}

function checkReadonlyTypeOperatorParent(
  context: PureApiContext,
  node: AstNode,
  message: string,
): void {
  const parent = node.parent;
  if (parent?.type === "TSTypeOperator" && parent.operator === "readonly") {
    return;
  }
  context.report({ node, message });
}
