import {
  type AstNode,
  type CatchClauseNode,
  type FunctionLikeNode,
  type ImportBindingNode,
  type MemberLikeNode,
  type NamedDeclarationNode,
  type OxlintRule,
  type TypeParameterNode,
  type VariableDeclaratorNode,
} from "./ast.types.ts";
import {
  collectPatternIdentifiers,
  getMemberKey,
  isPascalCase,
  isPrimitiveLiteralInitializer,
  isStrictCamelCase,
  isTopLevelConst,
  isUpperCase,
} from "./ast.utils.ts";

export interface IdentifierCaseOptions {
  readonly allowObjectLiteralPascalCase?: boolean | undefined;
}

export const identifierCaseRule: OxlintRule<readonly [IdentifierCaseOptions?]> = {
  meta: {
    type: "suggestion",
    docs: {
      description: "Enforce repository identifier casing conventions across declarations, parameters, and members.",
    },
    schema: [
      {
        type: "object",
        properties: {
          allowObjectLiteralPascalCase: {
            type: "boolean",
          },
        },
        additionalProperties: false,
      },
    ],
  },
  create(context) {
    const allowObjectLiteralPascalCase = context.options[0]?.allowObjectLiteralPascalCase === true;

    function checkTypeLike(node: NamedDeclarationNode): void {
      if (!node.id) return;
      if (!isPascalCase(node.id.name)) {
        context.report({
          node: node.id,
          message: `Type or class '${node.id.name}' must use PascalCase without underscores.`,
        });
      }
    }

    function checkImportLocal(node: ImportBindingNode): void {
      const name = node.local.name;
      if (!isStrictCamelCase(name) && !isPascalCase(name) && !isUpperCase(name)) {
        context.report({
          node: node.local,
          message: `Import '${name}' must use strictCamelCase, PascalCase, or UPPER_CASE.`,
        });
      }
    }

    function checkParameters(params: readonly AstNode[]): void {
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

    function checkFunction(node: FunctionLikeNode): void {
      checkParameters(node.params);
    }

    function checkMember(node: AstNode): void {
      const memberLike = node as MemberLikeNode;
      if (node.type === "MethodDefinition" && memberLike.kind === "constructor") return;
      if (node.type === "Property" && node.parent?.type !== "ObjectExpression") return;

      const member = getMemberKey(node);
      if (!member) return;

      const rawName = member.name;
      const stripped = rawName.endsWith("_") ? rawName.slice(0, -1) : rawName;

      if (node.type === "PropertyDefinition" && memberLike.static && memberLike.readonly) {
        if (!isUpperCase(stripped)) {
          context.report({
            node: member.keyNode,
            message: `Static readonly property '${rawName}' must use UPPER_CASE.`,
          });
        }
        return;
      }

      if (allowObjectLiteralPascalCase && node.type === "Property" && isPascalCase(stripped)) {
        return;
      }

      if (!isStrictCamelCase(stripped)) {
        context.report({
          node: member.keyNode,
          message: `Member '${rawName}' must use strictCamelCase (with an optional trailing '_').`,
        });
      }
    }

    return {
      AccessorProperty: checkMember,
      ArrowFunctionExpression: checkFunction,
      CatchClause(node: CatchClauseNode): void {
        if (node.param) checkParameters([node.param]);
      },
      ClassDeclaration: checkTypeLike,
      ClassExpression: checkTypeLike,
      FunctionDeclaration(node: FunctionLikeNode): void {
        if (node.id && !isStrictCamelCase(node.id.name)) {
          context.report({
            node: node.id,
            message: `Function '${node.id.name}' must use strictCamelCase.`,
          });
        }
        checkParameters(node.params);
      },
      FunctionExpression: checkFunction,
      ImportDefaultSpecifier: checkImportLocal,
      ImportNamespaceSpecifier: checkImportLocal,
      ImportSpecifier: checkImportLocal,
      MethodDefinition: checkMember,
      Property: checkMember,
      PropertyDefinition: checkMember,
      TSAbstractAccessorProperty: checkMember,
      TSAbstractMethodDefinition: checkMember,
      TSAbstractPropertyDefinition: checkMember,
      TSCallSignatureDeclaration: checkFunction,
      TSConstructSignatureDeclaration: checkFunction,
      TSDeclareFunction: checkFunction,
      TSEmptyBodyFunctionExpression: checkFunction,
      TSFunctionType: checkFunction,
      TSInterfaceDeclaration: checkTypeLike,
      TSMethodSignature(node: FunctionLikeNode): void {
        checkMember(node);
        checkParameters(node.params);
      },
      TSParameterProperty: checkMember,
      TSPropertySignature: checkMember,
      TSTypeAliasDeclaration: checkTypeLike,
      TSTypeParameter(node: TypeParameterNode): void {
        const keyNode = typeof node.name === "object" ? node.name : node;
        const name = typeof node.name === "string" ? node.name : node.name.name;
        if (!isPascalCase(name)) {
          context.report({
            node: keyNode,
            message: `Type parameter '${name}' must use PascalCase.`,
          });
        }
      },
      VariableDeclarator(node: VariableDeclaratorNode): void {
        const topLevelConst = isTopLevelConst(node);
        const primitiveConst = topLevelConst && node.id.type === "Identifier" && isPrimitiveLiteralInitializer(node.init);

        for (const identifier of collectPatternIdentifiers(node.id)) {
          const rawName = identifier.name;
          const stripped = rawName.startsWith("_") ? rawName.slice(1) : rawName;

          if (primitiveConst) {
            if (!isUpperCase(stripped)) {
              context.report({
                node: identifier,
                message: `Top-level primitive constant '${rawName}' must use UPPER_CASE.`,
              });
            }
          } else if (topLevelConst) {
            if (!isStrictCamelCase(stripped) && !isUpperCase(stripped)) {
              context.report({
                node: identifier,
                message: `Top-level constant '${rawName}' must use strictCamelCase or UPPER_CASE.`,
              });
            }
          } else if (!isStrictCamelCase(stripped)) {
            context.report({
              node: identifier,
              message: `Variable '${rawName}' must use strictCamelCase (with an optional single leading '_').`,
            });
          }
        }
      },
    };
  },
};
