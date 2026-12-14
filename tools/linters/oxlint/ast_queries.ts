import {
  type AstNode,
  type IdentifierNode,
  type MemberExpressionNode,
  type MemberLikeNode,
  type ParenthesizedExpressionNode,
  type TypeAssertionExpressionNode,
  type TypeSatisfactionExpressionNode,
  type VariableDeclaratorNode,
} from "./ast_types.ts";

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
const PRIMITIVE_LITERAL_TYPES = new Set(["string", "number", "boolean", "bigint"]);

export interface MemberKey {
  readonly keyNode: AstNode;
  readonly name: string;
}

export function isStrictCamelCase(name: string): boolean {
  const normalized = normalizeDimensionTokens(name);
  return (
    STRICT_CAMEL_CASE_PATTERN.test(normalized) && !CONSECUTIVE_UPPERCASE_PATTERN.test(normalized)
  );
}

export function isTypeParameterPascalCase(name: string): boolean {
  if (SINGLE_LETTER_TYPE_PARAM_PATTERN.test(name)) return true;
  const remainder = T_PREFIXED_TYPE_PARAM_PATTERN.test(name) ? name.slice(1) : name;
  return isStrictPascalCase(remainder);
}

export function isStrictPascalCase(name: string): boolean {
  const normalized = normalizeDimensionTokens(name);
  const candidate = AXIS_PASCAL_PREFIX_PATTERN.test(normalized) ? normalized.slice(1) : normalized;
  return PASCAL_CASE_PATTERN.test(candidate) && !CONSECUTIVE_UPPERCASE_PATTERN.test(candidate);
}

export function isUpperCase(name: string): boolean {
  return UPPER_CASE_PATTERN.test(name);
}

export function unwrapChain(node: AstNode): AstNode {
  return node.type === "ChainExpression" ? node.expression : node;
}

export function unwrapTypeExpressions(node: AstNode | undefined): AstNode | undefined {
  let cursor = node;
  while (cursor && isTypeWrapperExpression(cursor)) {
    cursor = cursor.expression;
  }
  return cursor;
}

export function getMemberKey(member: MemberLikeNode): MemberKey | undefined {
  if (member.computed === true) {
    return extractStaticStringKey(member.key);
  }
  if (member.key.type === "Identifier" || member.key.type === "PrivateIdentifier") {
    return { keyNode: member.key, name: member.key.name };
  }
  return extractStaticStringKey(member.key);
}

export function getStaticString(node: AstNode | undefined): string | undefined {
  if (!node) return undefined;
  if (node.type === "Literal") {
    return typeof node.value === "string" ? node.value : undefined;
  }
  if (node.type === "TemplateLiteral") {
    return node.expressions.length === 0 ? node.quasis[0]?.value.cooked : undefined;
  }
  return undefined;
}

export function collectPatternIdentifiers(
  pattern: AstNode | undefined,
  result: IdentifierNode[] = [],
): IdentifierNode[] {
  if (!pattern) return result;
  if (pattern.type === "Identifier") {
    result.push(pattern);
    return result;
  }
  if (pattern.type === "AssignmentPattern") {
    return collectPatternIdentifiers(pattern.left, result);
  }
  if (pattern.type === "RestElement") {
    return collectPatternIdentifiers(pattern.argument, result);
  }
  collectCompositePatternIdentifiers(pattern, result);
  return result;
}

export function isPrimitiveLiteralInitializer(init: AstNode | undefined): boolean {
  if (!init) return false;
  if (init.type === "Literal") {
    return PRIMITIVE_LITERAL_TYPES.has(typeof init.value);
  }
  if (init.type === "TemplateLiteral") {
    return init.expressions.length === 0;
  }
  if (init.type === "MemberExpression") {
    return isMathConstantMember(init);
  }
  return isCompositePrimitiveInitializer(init);
}

export function isTopLevelConst(declaratorNode: VariableDeclaratorNode): boolean {
  const declaration = declaratorNode.parent;
  if (declaration?.type !== "VariableDeclaration" || declaration.kind !== "const") {
    return false;
  }
  const container = declaration.parent;
  if (container?.type === "Program") return true;
  return container?.type === "ExportNamedDeclaration" && container.parent?.type === "Program";
}

function normalizeDimensionTokens(name: string): string {
  return name.replace(DIMENSION_TOKEN_PATTERN, match => match.toLowerCase());
}

function isTypeWrapperExpression(
  node: AstNode,
): node is
  | ParenthesizedExpressionNode
  | TypeAssertionExpressionNode
  | TypeSatisfactionExpressionNode {
  return (
    node.type === "ParenthesizedExpression"
    || node.type === "TSAsExpression"
    || node.type === "TSSatisfiesExpression"
  );
}

function extractStaticStringKey(keyNode: AstNode): MemberKey | undefined {
  const value = getStaticString(keyNode);
  if (value !== undefined && UNQUOTED_IDENTIFIER_PATTERN.test(value)) {
    return { keyNode, name: value };
  }
  return undefined;
}

function collectCompositePatternIdentifiers(pattern: AstNode, result: IdentifierNode[]): void {
  if (pattern.type === "ArrayPattern") {
    for (const element of pattern.elements) {
      if (element) collectPatternIdentifiers(element, result);
    }
    return;
  }
  if (pattern.type === "ObjectPattern") {
    collectObjectPatternProperties(pattern.properties, result);
  }
}

function collectObjectPatternProperties(
  properties: readonly AstNode[],
  result: IdentifierNode[],
): void {
  for (const property of properties) {
    if (property.type === "Property") {
      collectPatternIdentifiers(property.value, result);
    } else if (property.type === "RestElement") {
      collectPatternIdentifiers(property.argument, result);
    }
  }
}

function isCompositePrimitiveInitializer(init: AstNode): boolean {
  if (init.type === "UnaryExpression") {
    return (
      PRIMITIVE_UNARY_OPERATORS.has(init.operator) && isPrimitiveLiteralInitializer(init.argument)
    );
  }
  if (init.type === "BinaryExpression") {
    return isPrimitiveLiteralInitializer(init.left) && isPrimitiveLiteralInitializer(init.right);
  }
  if (init.type === "TSAsExpression") {
    return isPrimitiveLiteralInitializer(init.expression);
  }
  return false;
}

function isMathConstantMember(node: MemberExpressionNode): boolean {
  return (
    !node.computed
    && node.object.type === "Identifier"
    && node.object.name === "Math"
    && node.property.type === "Identifier"
    && isUpperCase(node.property.name)
  );
}
