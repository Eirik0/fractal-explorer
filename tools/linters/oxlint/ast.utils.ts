import {
  type ArrayPatternNode,
  type AssignmentPatternNode,
  type AstNode,
  type BinaryExpressionNode,
  type ChainExpressionNode,
  type IdentifierNode,
  type LiteralNode,
  type MemberExpressionNode,
  type MemberLikeNode,
  type ObjectPatternNode,
  type PrivateIdentifierNode,
  type PropertyPatternNode,
  type RestElementNode,
  type TemplateLiteralNode,
  type TypeAssertionExpressionNode,
  type UnaryExpressionNode,
  type VariableDeclarationNode,
  type VariableDeclaratorNode,
} from "./ast.types.ts";

const UNQUOTED_IDENTIFIER_PATTERN = /^[$A-Z_a-z][\w$]*$/u;
const STRICT_CAMEL_CASE_PATTERN = /^[a-z][a-zA-Z0-9]*$/u;
const CONSECUTIVE_UPPERCASE_PATTERN = /[A-Z]{2}/u;
const DIMENSION_TOKEN_PATTERN = /(?<=[a-z])[234]D(?=[A-Z][a-z]|$)/gu;
const AXIS_PASCAL_PREFIX_PATTERN = /^[XYZ][A-Z][a-z0-9]/u;
const PASCAL_CASE_PATTERN = /^[A-Z][a-zA-Z0-9]*$/u;
const SINGLE_LETTER_TYPE_PARAM_PATTERN = /^[A-Z]$/u;
const T_PREFIXED_TYPE_PARAM_PATTERN = /^T[A-Z]/u;
const UPPER_CASE_PATTERN = /^[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)*$/u;
const PRIMITIVE_UNARY_OPERATORS = new Set(["-", "+", "!", "~"]);

export interface MemberKey {
  readonly keyNode: AstNode;
  readonly name: string;
}

function normalizeDimensionTokens(name: string): string {
  return name.replace(DIMENSION_TOKEN_PATTERN, match => match.toLowerCase());
}

export function isStrictCamelCase(name: string): boolean {
  const normalized = normalizeDimensionTokens(name);
  return (
    STRICT_CAMEL_CASE_PATTERN.test(normalized) && !CONSECUTIVE_UPPERCASE_PATTERN.test(normalized)
  );
}

export function isStrictPascalCase(name: string): boolean {
  const normalized = normalizeDimensionTokens(name);
  const candidate = AXIS_PASCAL_PREFIX_PATTERN.test(normalized) ? normalized.slice(1) : normalized;
  return PASCAL_CASE_PATTERN.test(candidate) && !CONSECUTIVE_UPPERCASE_PATTERN.test(candidate);
}

export function isTypeParameterPascalCase(name: string): boolean {
  if (SINGLE_LETTER_TYPE_PARAM_PATTERN.test(name)) return true;
  const remainder = T_PREFIXED_TYPE_PARAM_PATTERN.test(name) ? name.slice(1) : name;
  return isStrictPascalCase(remainder);
}

export function isUpperCase(name: string): boolean {
  return UPPER_CASE_PATTERN.test(name);
}

export function unwrapChain(node: AstNode): AstNode {
  return node.type === "ChainExpression" ? (node as ChainExpressionNode).expression : node;
}

export function getStaticString(node: AstNode | undefined): string | undefined {
  if (!node) return undefined;
  if (node.type === "Literal") {
    const literal = node as LiteralNode;
    return typeof literal.value === "string" ? literal.value : undefined;
  }
  if (node.type === "TemplateLiteral") {
    const template = node as TemplateLiteralNode;
    return template.expressions.length === 0 ? template.quasis[0]?.value.cooked : undefined;
  }
  return undefined;
}

function extractStaticStringKey(keyNode: AstNode): MemberKey | undefined {
  const value = getStaticString(keyNode);
  if (value !== undefined && UNQUOTED_IDENTIFIER_PATTERN.test(value)) {
    return { keyNode, name: value };
  }
  return undefined;
}

export function getMemberKey(node: AstNode): MemberKey | undefined {
  const member = node as MemberLikeNode;
  if (!member.key) return undefined;
  if (member.computed) {
    return extractStaticStringKey(member.key);
  }

  if (member.key.type === "Identifier") {
    const identifier = member.key as IdentifierNode;
    return { keyNode: identifier, name: identifier.name };
  }
  if (member.key.type === "PrivateIdentifier") {
    const identifier = member.key as PrivateIdentifierNode;
    return { keyNode: identifier, name: identifier.name };
  }
  return extractStaticStringKey(member.key);
}

export function collectPatternIdentifiers(
  pattern: AstNode | undefined,
  result: IdentifierNode[] = [],
): IdentifierNode[] {
  if (!pattern) return result;

  switch (pattern.type) {
    case "Identifier": {
      result.push(pattern as IdentifierNode);
      break;
    }
    case "AssignmentPattern": {
      collectPatternIdentifiers((pattern as AssignmentPatternNode).left, result);
      break;
    }
    case "ArrayPattern": {
      for (const element of (pattern as ArrayPatternNode).elements) {
        if (element) collectPatternIdentifiers(element, result);
      }
      break;
    }
    case "ObjectPattern": {
      for (const property of (pattern as ObjectPatternNode).properties) {
        if (property.type === "Property") {
          collectPatternIdentifiers((property as PropertyPatternNode).value, result);
        } else if (property.type === "RestElement") {
          collectPatternIdentifiers((property as RestElementNode).argument, result);
        }
      }
      break;
    }
    case "RestElement": {
      collectPatternIdentifiers((pattern as RestElementNode).argument, result);
      break;
    }
  }

  return result;
}

function isMathConstantMember(node: MemberExpressionNode): boolean {
  return (
    !node.computed
    && node.object.type === "Identifier"
    && (node.object as IdentifierNode).name === "Math"
    && node.property.type === "Identifier"
    && isUpperCase((node.property as IdentifierNode).name)
  );
}

export function isPrimitiveLiteralInitializer(init: AstNode | undefined): boolean {
  if (!init) return false;

  switch (init.type) {
    case "Literal": {
      const valueType = typeof (init as LiteralNode).value;
      return (
        valueType === "string"
        || valueType === "number"
        || valueType === "boolean"
        || valueType === "bigint"
      );
    }
    case "TemplateLiteral": {
      return (init as TemplateLiteralNode).expressions.length === 0;
    }
    case "UnaryExpression": {
      const unary = init as UnaryExpressionNode;
      return (
        PRIMITIVE_UNARY_OPERATORS.has(unary.operator)
        && isPrimitiveLiteralInitializer(unary.argument)
      );
    }
    case "BinaryExpression": {
      const binary = init as BinaryExpressionNode;
      return (
        isPrimitiveLiteralInitializer(binary.left) && isPrimitiveLiteralInitializer(binary.right)
      );
    }
    case "MemberExpression": {
      return isMathConstantMember(init as MemberExpressionNode);
    }
    case "TSAsExpression": {
      return isPrimitiveLiteralInitializer((init as TypeAssertionExpressionNode).expression);
    }
    default: {
      return false;
    }
  }
}

export function isTopLevelConst(declaratorNode: VariableDeclaratorNode): boolean {
  const declaration = declaratorNode.parent;
  if (
    declaration?.type !== "VariableDeclaration"
    || (declaration as VariableDeclarationNode).kind !== "const"
  ) {
    return false;
  }
  const container = declaration.parent;
  if (container?.type === "Program") return true;
  return container?.type === "ExportNamedDeclaration" && container.parent?.type === "Program";
}
