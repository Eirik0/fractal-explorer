import {
  collectPatternIdentifiers,
  getMemberKey,
  isPrimitiveLiteralInitializer,
  isStrictCamelCase,
  isStrictPascalCase,
  isTopLevelConst,
  isTypeParameterPascalCase,
  isUpperCase,
  unwrapTypeExpressions,
} from "./ast_queries.ts";
import {
  type AstNode,
  type CatchClauseNode,
  type FunctionLikeNode,
  type IdentifierNode,
  type ImportBindingNode,
  type MemberLikeNode,
  type NamedDeclarationNode,
  type NamedFunctionNode,
  type OxlintRule,
  type RuleContext,
  type TsMethodSignatureNode,
  type TypeParameterNode,
  type VariableDeclaratorNode,
} from "./ast_types.ts";

export interface IdentifierCaseOptions {
  readonly allowEstreeVisitors?: boolean;
  readonly allowObjectPropertyKeys?: boolean;
}

type DeclaratorKind = "functionConst" | "primitiveConst" | "topLevelConst" | "variable";
type IdentifierCaseContext = RuleContext<readonly [IdentifierCaseOptions?]>;

const ESTREE_PREFIX_PATTERN = /^(?:TS|JSX)/u;
const FUNCTION_EXPRESSION_TYPES = new Set(["FunctionExpression", "ArrowFunctionExpression"]);

export const identifierCaseRule: OxlintRule<readonly [IdentifierCaseOptions?]> = {
  meta: {
    type: "suggestion",
    docs: {
      description:
        "Enforce repository identifier casing conventions across declarations, parameters, and members.",
    },
    schema: [
      {
        type: "object",
        properties: {
          allowEstreeVisitors: {
            type: "boolean",
          },
          allowObjectPropertyKeys: {
            type: "boolean",
          },
        },
        additionalProperties: false,
      },
    ],
  },
  create(context) {
    const options = context.options[0];
    const visitType = bindVisitor(context, checkTypeLike);
    const visitImport = bindVisitor(context, checkImportLocal);
    const visitNamedFunction = bindVisitor(context, checkNamedFunction);

    const visitFunction = (node: FunctionLikeNode): void => {
      checkParameters(context, node.params);
    };

    const visitMember = (node: MemberLikeNode): void => {
      checkMember(context, node, options);
    };

    return {
      AccessorProperty: visitMember,
      ArrowFunctionExpression: visitFunction,
      CatchClause: (node: CatchClauseNode): void => {
        if (node.param) checkParameters(context, [node.param]);
      },
      ClassDeclaration: visitType,
      ClassExpression: visitType,
      FunctionDeclaration: visitNamedFunction,
      FunctionExpression: visitNamedFunction,
      ImportDefaultSpecifier: visitImport,
      ImportNamespaceSpecifier: visitImport,
      ImportSpecifier: visitImport,
      MethodDefinition: visitMember,
      Property: visitMember,
      PropertyDefinition: visitMember,
      TSAbstractAccessorProperty: visitMember,
      TSAbstractMethodDefinition: visitMember,
      TSAbstractPropertyDefinition: visitMember,
      TSCallSignatureDeclaration: visitFunction,
      TSConstructSignatureDeclaration: visitFunction,
      TSConstructorType: visitFunction,
      TSDeclareFunction: visitNamedFunction,
      TSEmptyBodyFunctionExpression: visitNamedFunction,
      TSFunctionType: visitFunction,
      TSInterfaceDeclaration: visitType,
      TSMethodSignature: (node: TsMethodSignatureNode): void => {
        checkMember(context, node, options);
        checkParameters(context, node.params);
      },
      TSPropertySignature: visitMember,
      TSTypeAliasDeclaration: visitType,
      TSTypeParameter: bindVisitor(context, checkTypeParameter),
      VariableDeclarator: bindVisitor(context, checkVariableDeclarator),
    };
  },
};

function bindVisitor<TNode>(
  context: RuleContext,
  check: (context: RuleContext, node: TNode) => void,
): (node: TNode) => void {
  return (node: TNode): void => {
    check(context, node);
  };
}

function checkTypeLike(context: RuleContext, node: NamedDeclarationNode): void {
  if (!node.id) return;
  if (!isStrictPascalCase(node.id.name)) {
    context.report({
      node: node.id,
      message: `Type or class '${node.id.name}' must use strict PascalCase without underscores or uppercase acronyms.`,
    });
  }
}

function checkTypeParameter(context: RuleContext, node: TypeParameterNode): void {
  const keyNode = typeof node.name === "object" ? node.name : node;
  const name = typeof node.name === "string" ? node.name : node.name.name;
  if (!isTypeParameterPascalCase(name)) {
    context.report({
      node: keyNode,
      message: `Type parameter '${name}' must use strict PascalCase (e.g., 'T' or 'TValue').`,
    });
  }
}

function checkImportLocal(context: RuleContext, node: ImportBindingNode): void {
  const name = node.local.name;
  if (!isStrictCamelCase(name) && !isStrictPascalCase(name) && !isUpperCase(name)) {
    context.report({
      node: node.local,
      message: `Import '${name}' must use strictCamelCase, PascalCase, or UPPER_CASE.`,
    });
  }
}

function checkNamedFunction(context: RuleContext, node: NamedFunctionNode): void {
  if (node.id && !isStrictCamelCase(node.id.name)) {
    context.report({
      node: node.id,
      message: `Function '${node.id.name}' must use strictCamelCase.`,
    });
  }
  checkParameters(context, node.params);
}

function checkParameters(context: RuleContext, params: readonly AstNode[]): void {
  for (const param of params) {
    for (const identifier of collectPatternIdentifiers(param)) {
      const rawName = identifier.name;
      if (rawName === "_") continue;
      const stripped = rawName.startsWith("_") ? rawName.slice(1) : rawName;
      if (!isStrictCamelCase(stripped)) {
        context.report({
          node: identifier,
          message: `Parameter '${rawName}' must use strictCamelCase (with an optional single leading '_').`,
        });
      }
    }
  }
}

function checkMember(
  context: IdentifierCaseContext,
  node: MemberLikeNode,
  options: IdentifierCaseOptions | undefined,
): void {
  if (shouldSkipMember(node, options)) return;

  const member = getMemberKey(node);
  if (!member) return;

  const rawName = member.name;
  if (options?.allowEstreeVisitors === true && isEstreeVisitorKey(node, rawName)) return;

  if (!isStrictCamelCase(rawName)) {
    context.report({
      node: member.keyNode,
      message: `Member '${rawName}' must use strictCamelCase.`,
    });
  }
}

function shouldSkipMember(
  node: MemberLikeNode,
  options: IdentifierCaseOptions | undefined,
): boolean {
  if (node.type === "MethodDefinition" && node.kind === "constructor") return true;
  if (node.type !== "Property") return false;
  if (node.parent?.type !== "ObjectExpression") return true;
  if (options?.allowObjectPropertyKeys === true) return true;
  return node.computed !== true && node.key.type === "Literal";
}

function isEstreeVisitorKey(node: MemberLikeNode, rawName: string): boolean {
  const parent = node.parent;
  return (
    node.type === "Property"
    && parent?.type === "ObjectExpression"
    && isStrictPascalCase(rawName.replace(ESTREE_PREFIX_PATTERN, ""))
    && isReturnedByCreateMethod(parent)
  );
}

function isReturnedByCreateMethod(objectNode: AstNode): boolean {
  const owner = unwrapVisitorOwner(objectNode);
  if (!owner || !FUNCTION_EXPRESSION_TYPES.has(owner.type)) return false;
  const enclosing = owner.parent;
  if (!enclosing) return false;
  if (enclosing.type !== "Property" && enclosing.type !== "MethodDefinition") return false;
  const key = getMemberKey(enclosing);
  return key?.name === "create";
}

function unwrapVisitorOwner(objectNode: AstNode): AstNode | undefined {
  let child: AstNode = objectNode;
  let parent = child.parent;
  while (parent?.type === "ConditionalExpression" && parent.test !== child) {
    child = parent;
    parent = child.parent;
  }
  if (!parent) return undefined;
  if (parent.type !== "ReturnStatement") return parent;
  let cursor = parent.parent;
  while (cursor && (cursor.type === "BlockStatement" || cursor.type === "IfStatement")) {
    cursor = cursor.parent;
  }
  return cursor;
}

function checkVariableDeclarator(context: RuleContext, node: VariableDeclaratorNode): void {
  const kind = classifyDeclarator(node);
  for (const identifier of collectPatternIdentifiers(node.id)) {
    checkDeclaratorIdentifier(context, identifier, kind);
  }
}

function classifyDeclarator(node: VariableDeclaratorNode): DeclaratorKind {
  if (!isTopLevelConst(node)) return "variable";
  if (node.id.type === "Identifier" && isPrimitiveLiteralInitializer(node.init)) {
    return "primitiveConst";
  }
  const unwrapped = unwrapTypeExpressions(node.init);
  if (unwrapped && FUNCTION_EXPRESSION_TYPES.has(unwrapped.type)) {
    return "functionConst";
  }
  return "topLevelConst";
}

function checkDeclaratorIdentifier(
  context: RuleContext,
  identifier: IdentifierNode,
  kind: DeclaratorKind,
): void {
  const rawName = identifier.name;
  if (rawName === "_") return;
  const stripped = rawName.startsWith("_") ? rawName.slice(1) : rawName;
  const message = declaratorViolationMessage(rawName, stripped, kind);
  if (message !== undefined) {
    context.report({ node: identifier, message });
  }
}

function declaratorViolationMessage(
  rawName: string,
  stripped: string,
  kind: DeclaratorKind,
): string | undefined {
  switch (kind) {
    case "primitiveConst": {
      return isUpperCase(stripped)
        ? undefined
        : `Top-level primitive constant '${rawName}' must use UPPER_CASE.`;
    }
    case "functionConst": {
      return isStrictCamelCase(stripped)
        ? undefined
        : `Top-level function constant '${rawName}' must use strictCamelCase.`;
    }
    case "topLevelConst": {
      return isStrictCamelCase(stripped) || isUpperCase(stripped)
        ? undefined
        : `Top-level constant '${rawName}' must use strictCamelCase or UPPER_CASE.`;
    }
    case "variable": {
      return isStrictCamelCase(stripped)
        ? undefined
        : `Variable '${rawName}' must use strictCamelCase (with an optional single leading '_').`;
    }
  }
}
