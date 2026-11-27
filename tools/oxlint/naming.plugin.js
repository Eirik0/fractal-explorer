const UNQUOTED_IDENTIFIER_PATTERN = /^[$A-Z_a-z][\w$]*$/u;
const STRICT_CAMEL_CASE_PATTERN = /^[a-z][a-zA-Z0-9]*$/u;
const CONSECUTIVE_UPPERCASE_PATTERN = /[A-Z]{2}/u;
const PASCAL_CASE_PATTERN = /^[A-Z][a-zA-Z0-9]*$/u;
const UPPER_CASE_PATTERN = /^[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)*$/u;

function isStrictCamelCase(name) {
  return STRICT_CAMEL_CASE_PATTERN.test(name) && !CONSECUTIVE_UPPERCASE_PATTERN.test(name);
}

function isPascalCase(name) {
  return PASCAL_CASE_PATTERN.test(name);
}

function isUpperCase(name) {
  return UPPER_CASE_PATTERN.test(name);
}

function getMemberKey(node) {
  if (node.type === "TSParameterProperty") {
    const parameter = node.parameter;
    if (parameter.type === "Identifier") {
      return { keyNode: parameter, name: parameter.name };
    }
    if (parameter.type === "AssignmentPattern" && parameter.left.type === "Identifier") {
      return { keyNode: parameter.left, name: parameter.left.name };
    }
    return undefined;
  }

  if (node.computed || !node.key) return undefined;

  if (node.key.type === "Identifier") {
    return { keyNode: node.key, name: node.key.name };
  }

  if (node.key.type === "Literal" && typeof node.key.value === "string" && UNQUOTED_IDENTIFIER_PATTERN.test(node.key.value)) {
    return { keyNode: node.key, name: node.key.value };
  }

  return undefined;
}

function collectPatternIdentifiers(pattern, result = []) {
  if (!pattern) return result;

  switch (pattern.type) {
    case "Identifier": {
      result.push(pattern);
      break;
    }
    case "AssignmentPattern": {
      collectPatternIdentifiers(pattern.left, result);
      break;
    }
    case "ArrayPattern": {
      for (const element of pattern.elements) {
        if (element) collectPatternIdentifiers(element, result);
      }
      break;
    }
    case "ObjectPattern": {
      for (const property of pattern.properties) {
        if (property.type === "Property") {
          collectPatternIdentifiers(property.value, result);
        } else if (property.type === "RestElement") {
          collectPatternIdentifiers(property.argument, result);
        }
      }
      break;
    }
    case "RestElement": {
      collectPatternIdentifiers(pattern.argument, result);
      break;
    }
  }

  return result;
}

function isPrimitiveLiteralInitializer(init) {
  if (!init) return false;
  if (init.type === "Literal") {
    const valueType = typeof init.value;
    return valueType === "string" || valueType === "number" || valueType === "boolean";
  }
  if (init.type === "TemplateLiteral") {
    return init.expressions.length === 0;
  }
  if (init.type === "UnaryExpression" && (init.operator === "-" || init.operator === "+" || init.operator === "!")) {
    return isPrimitiveLiteralInitializer(init.argument);
  }
  return false;
}

function isTopLevelConst(declaratorNode) {
  const declaration = declaratorNode.parent;
  if (declaration?.type !== "VariableDeclaration" || declaration.kind !== "const") {
    return false;
  }
  const container = declaration.parent;
  if (container?.type === "Program") return true;
  return container?.type === "ExportNamedDeclaration" && container.parent?.type === "Program";
}

const manglingUnderscoreRule = {
  meta: {
    type: "problem",
    docs: {
      description: "Require or forbid trailing underscores on class and type members for Terser property mangling.",
    },
    schema: [
      {
        type: "string",
        enum: ["require", "forbid"],
      },
    ],
  },
  create(context) {
    const mode = context.options[0] ?? "require";

    function checkMember(node) {
      if (node.type === "MethodDefinition" && node.kind === "constructor") return;
      const member = getMemberKey(node);
      if (!member) return;

      const hasTrailingUnderscore = member.name.endsWith("_");
      if (mode === "require" && !hasTrailingUnderscore) {
        context.report({
          node: member.keyNode,
          message: `Member '${member.name}' must end with a trailing underscore ('_') for Terser property mangling.`,
        });
      } else if (mode === "forbid" && hasTrailingUnderscore) {
        context.report({
          node: member.keyNode,
          message: `API member '${member.name}' must not end with a trailing underscore ('_') so wire keys are not mangled.`,
        });
      }
    }

    return {
      AccessorProperty: checkMember,
      MethodDefinition: checkMember,
      PropertyDefinition: checkMember,
      TSAbstractAccessorProperty: checkMember,
      TSAbstractMethodDefinition: checkMember,
      TSAbstractPropertyDefinition: checkMember,
      TSMethodSignature: checkMember,
      TSParameterProperty: checkMember,
      TSPropertySignature: checkMember,
    };
  },
};

const identifierCaseRule = {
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
    const options = context.options[0] ?? {};
    const allowObjectLiteralPascalCase = options.allowObjectLiteralPascalCase === true;

    function checkTypeLike(node) {
      if (!node.id) return;
      if (!isPascalCase(node.id.name)) {
        context.report({
          node: node.id,
          message: `Type or class '${node.id.name}' must use PascalCase without underscores.`,
        });
      }
    }

    function checkImportLocal(node) {
      const name = node.local.name;
      if (!isStrictCamelCase(name) && !isPascalCase(name) && !isUpperCase(name)) {
        context.report({
          node: node.local,
          message: `Import '${name}' must use strictCamelCase, PascalCase, or UPPER_CASE.`,
        });
      }
    }

    function checkParameters(params) {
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

    function checkFunction(node) {
      checkParameters(node.params);
    }

    function checkMember(node) {
      if (node.type === "MethodDefinition" && node.kind === "constructor") return;
      if (node.type === "Property" && node.parent?.type !== "ObjectExpression") return;

      const member = getMemberKey(node);
      if (!member) return;

      const rawName = member.name;
      const stripped = rawName.endsWith("_") ? rawName.slice(0, -1) : rawName;

      if (node.type === "PropertyDefinition" && node.static && node.readonly) {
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
      CatchClause(node) {
        if (node.param) checkParameters([node.param]);
      },
      ClassDeclaration: checkTypeLike,
      ClassExpression: checkTypeLike,
      FunctionDeclaration(node) {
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
      TSMethodSignature(node) {
        checkMember(node);
        checkParameters(node.params);
      },
      TSParameterProperty: checkMember,
      TSPropertySignature: checkMember,
      TSTypeAliasDeclaration: checkTypeLike,
      TSTypeParameter(node) {
        const keyNode = typeof node.name === "object" && node.name ? node.name : node;
        const name = typeof node.name === "string" ? node.name : node.name.name;
        if (!isPascalCase(name)) {
          context.report({
            node: keyNode,
            message: `Type parameter '${name}' must use PascalCase.`,
          });
        }
      },
      VariableDeclarator(node) {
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

const noTypeScriptEnumRule = {
  meta: {
    type: "problem",
    docs: {
      description: "Forbid TypeScript enums so constants inline cleanly during minification.",
    },
    schema: [],
  },
  create(context) {
    return {
      TSEnumDeclaration(node) {
        context.report({
          node,
          message: "TypeScript enums are forbidden; export primitive constants instead.",
        });
      },
    };
  },
};

const namingPlugin = {
  meta: {
    name: "naming",
  },
  rules: {
    "identifier-case": identifierCaseRule,
    "mangling-underscore": manglingUnderscoreRule,
    "no-ts-enum": noTypeScriptEnumRule,
  },
};

export default namingPlugin;
