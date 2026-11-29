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
} from "./ast.types.ts";
import {
  collectPatternIdentifiers,
  getMemberKey,
  isPrimitiveLiteralInitializer,
  isStrictCamelCase,
  isStrictPascalCase,
  isTopLevelConst,
  isTypeParameterPascalCase,
  isUpperCase,
} from "./ast.utils.ts";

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
    if (param.type === "TSParameterProperty") continue;
    for (const identifier of collectPatternIdentifiers(param)) {
      const rawName = identifier.name;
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

function checkMember(context: RuleContext, node: AstNode): void {
  const memberLike = node as MemberLikeNode;
  if (node.type === "MethodDefinition" && memberLike.kind === "constructor") return;
  if (node.type === "Property" && node.parent?.type !== "ObjectExpression") return;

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
  const primitiveConst = topLevelConst && node.id.type === "Identifier" && isPrimitiveLiteralInitializer(node.init);
  for (const identifier of collectPatternIdentifiers(node.id)) {
    checkDeclaratorIdentifier(context, identifier, topLevelConst, primitiveConst);
  }
}

export const identifierCaseRule: OxlintRule = {
  meta: {
    type: "suggestion",
    docs: {
      description: "Enforce repository identifier casing conventions across declarations, parameters, and members.",
    },
    schema: [],
  },
  create(context) {
    const visitType = (node: NamedDeclarationNode): void => checkTypeLike(context, node);
    const visitImport = (node: ImportBindingNode): void => checkImportLocal(context, node);
    const visitFunction = (node: FunctionLikeNode): void => checkParameters(context, node.params);
    const visitNamedFunction = (node: FunctionLikeNode): void => checkNamedFunction(context, node);
    const visitMember = (node: AstNode): void => checkMember(context, node);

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
        checkMember(context, node);
        checkParameters(context, node.params);
      },
      TSParameterProperty: visitMember,
      TSPropertySignature: visitMember,
      TSTypeAliasDeclaration: visitType,
      TSTypeParameter: (node: TypeParameterNode): void => checkTypeParameter(context, node),
      VariableDeclarator: (node: VariableDeclaratorNode): void => checkVariableDeclarator(context, node),
    };
  },
};
