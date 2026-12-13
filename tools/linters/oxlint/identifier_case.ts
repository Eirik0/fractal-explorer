import {
  collectPatternIdentifiers,
  getMemberKey,
  isPrimitiveLiteralInitializer,
  isStrictCamelCase,
  isStrictPascalCase,
  isTopLevelConst,
  isTypeParameterPascalCase,
  isUpperCase,
} from "./ast_queries.ts";
import {
  type AstNode,
  type CatchClauseNode,
  type FunctionLikeNode,
  type IdentifierNode,
  type ImportBindingNode,
  type MemberLikeNode,
  type NamedDeclarationNode,
  type OxlintRule,
  type RuleContext,
  type TypeParameterNode,
  type VariableDeclaratorNode,
} from "./ast_types.ts";

interface IdentifierCaseOptions {
  readonly allowEstreeVisitors?: boolean;
  readonly allowObjectPropertyKeys?: boolean;
}

type IdentifierCaseContext = RuleContext<readonly [IdentifierCaseOptions?]>;

const ESTREE_PREFIX_PATTERN = /^(?:TS|JSX)/u;
const CREATE_FUNCTION_TYPES = new Set(["FunctionExpression", "ArrowFunctionExpression"]);
const CREATE_OWNER_TYPES = new Set(["Property", "MethodDefinition"]);

function unwrapVisitorOwner(objectNode: AstNode): AstNode | undefined {
  const parent = objectNode.parent;
  if (!parent) return undefined;
  if (parent.type !== "ReturnStatement") return parent;
  const block = parent.parent;
  return block?.type === "BlockStatement" ? block.parent : undefined;
}

function isReturnedByCreateMethod(objectNode: AstNode): boolean {
  const owner = unwrapVisitorOwner(objectNode);
  if (!owner || !CREATE_FUNCTION_TYPES.has(owner.type)) return false;
  const enclosing = owner.parent;
  if (!enclosing || !CREATE_OWNER_TYPES.has(enclosing.type)) return false;
  const key = getMemberKey(enclosing);
  return key?.name === "create";
}

function isEstreeVisitorKey(node: AstNode, rawName: string): boolean {
  const parent = node.parent;
  return (
    node.type === "Property"
    && parent?.type === "ObjectExpression"
    && isStrictPascalCase(rawName.replace(ESTREE_PREFIX_PATTERN, ""))
    && isReturnedByCreateMethod(parent)
  );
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

function checkNamedFunction(context: RuleContext, node: FunctionLikeNode): void {
  if (node.id && !isStrictCamelCase(node.id.name)) {
    context.report({
      node: node.id,
      message: `Function '${node.id.name}' must use strictCamelCase.`,
    });
  }
  checkParameters(context, node.params);
}

function isSkippedObjectProperty(
  node: AstNode,
  memberLike: MemberLikeNode,
  options: IdentifierCaseOptions | undefined,
): boolean {
  if (node.type !== "Property") return false;
  if (node.parent?.type !== "ObjectExpression") return true;
  if (options?.allowObjectPropertyKeys === true) return true;
  return !memberLike.computed && memberLike.key?.type === "Literal";
}

function shouldSkipMember(
  node: AstNode,
  memberLike: MemberLikeNode,
  options: IdentifierCaseOptions | undefined,
): boolean {
  if (node.type === "MethodDefinition" && memberLike.kind === "constructor") return true;
  return isSkippedObjectProperty(node, memberLike, options);
}

function checkMember(
  context: IdentifierCaseContext,
  node: AstNode,
  options: IdentifierCaseOptions | undefined,
): void {
  const memberLike = node as MemberLikeNode;
  if (shouldSkipMember(node, memberLike, options)) return;

  const member = getMemberKey(node);
  if (!member) return;

  const rawName = member.name;
  if (memberLike.static) {
    context.report({
      node: member.keyNode,
      message: `Static member '${rawName}' is forbidden; define constants or helpers at module scope.`,
    });
    return;
  }
  if (options?.allowEstreeVisitors === true && isEstreeVisitorKey(node, rawName)) return;

  const stripped = rawName.endsWith("_") ? rawName.slice(0, -1) : rawName;
  if (!isStrictCamelCase(stripped)) {
    context.report({
      node: member.keyNode,
      message: `Member '${rawName}' must use strictCamelCase (with an optional trailing '_').`,
    });
  }
}

function checkDeclaratorIdentifier(
  context: RuleContext,
  identifier: IdentifierNode,
  topLevelConst: boolean,
  primitiveConst: boolean,
): void {
  const rawName = identifier.name;
  if (rawName === "_") return;
  const stripped = rawName.startsWith("_") ? rawName.slice(1) : rawName;

  if (primitiveConst) {
    if (!isUpperCase(stripped)) {
      context.report({
        node: identifier,
        message: `Top-level primitive constant '${rawName}' must use UPPER_CASE.`,
      });
    }
    return;
  }

  if (topLevelConst) {
    if (!isStrictCamelCase(stripped) && !isUpperCase(stripped)) {
      context.report({
        node: identifier,
        message: `Top-level constant '${rawName}' must use strictCamelCase or UPPER_CASE.`,
      });
    }
    return;
  }

  if (!isStrictCamelCase(stripped)) {
    context.report({
      node: identifier,
      message: `Variable '${rawName}' must use strictCamelCase (with an optional single leading '_').`,
    });
  }
}

function checkVariableDeclarator(context: RuleContext, node: VariableDeclaratorNode): void {
  const topLevelConst = isTopLevelConst(node);
  const primitiveConst =
    topLevelConst && node.id.type === "Identifier" && isPrimitiveLiteralInitializer(node.init);
  for (const identifier of collectPatternIdentifiers(node.id)) {
    checkDeclaratorIdentifier(context, identifier, topLevelConst, primitiveConst);
  }
}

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
    const visitType = (node: NamedDeclarationNode): void => checkTypeLike(context, node);
    const visitImport = (node: ImportBindingNode): void => checkImportLocal(context, node);
    const visitFunction = (node: FunctionLikeNode): void => checkParameters(context, node.params);
    const visitNamedFunction = (node: FunctionLikeNode): void => checkNamedFunction(context, node);
    const visitMember = (node: AstNode): void => checkMember(context, node, options);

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
      TSDeclareFunction: visitNamedFunction,
      TSEmptyBodyFunctionExpression: visitNamedFunction,
      TSFunctionType: visitFunction,
      TSInterfaceDeclaration: visitType,
      TSMethodSignature: (node: FunctionLikeNode): void => {
        checkMember(context, node, options);
        checkParameters(context, node.params);
      },
      TSPropertySignature: visitMember,
      TSTypeAliasDeclaration: visitType,
      TSTypeParameter: (node: TypeParameterNode): void => checkTypeParameter(context, node),
      VariableDeclarator: (node: VariableDeclaratorNode): void =>
        checkVariableDeclarator(context, node),
    };
  },
};
