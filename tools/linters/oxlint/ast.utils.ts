import {
  type ArrayPatternNode,
  type AssignmentPatternNode,
  type AstNode,
  type IdentifierNode,
  type LiteralNode,
  type MemberLikeNode,
  type ObjectPatternNode,
  type ParameterPropertyNode,
  type PrivateIdentifierNode,
  type PropertyPatternNode,
  type RestElementNode,
  type TemplateLiteralNode,
  type UnaryExpressionNode,
  type VariableDeclarationNode,
  type VariableDeclaratorNode,
} from "./ast.types.ts";

const UNQUOTED_IDENTIFIER_PATTERN = /^[$A-Z_a-z][\w$]*$/u;
const STRICT_CAMEL_CASE_PATTERN = /^[a-z][a-zA-Z0-9]*$/u;
const CONSECUTIVE_UPPERCASE_PATTERN = /[A-Z]{2}/u;
const PASCAL_CASE_PATTERN = /^[A-Z][a-zA-Z0-9]*$/u;
const UPPER_CASE_PATTERN = /^[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)*$/u;

export interface MemberKey {
  readonly keyNode: AstNode;
  readonly name: string;
}

export function isStrictCamelCase(name: string): boolean {
  return STRICT_CAMEL_CASE_PATTERN.test(name) && !CONSECUTIVE_UPPERCASE_PATTERN.test(name);
}

export function isPascalCase(name: string): boolean {
  return PASCAL_CASE_PATTERN.test(name);
}

export function isUpperCase(name: string): boolean {
  return UPPER_CASE_PATTERN.test(name);
}

export function getMemberKey(node: AstNode): MemberKey | undefined {
  if (node.type === "TSParameterProperty") {
    const parameter = (node as ParameterPropertyNode).parameter;
    if (parameter.type === "Identifier") {
      const identifier = parameter as IdentifierNode;
      return { keyNode: identifier, name: identifier.name };
    }
    if (parameter.type === "AssignmentPattern") {
      const assignment = parameter as AssignmentPatternNode;
      if (assignment.left.type === "Identifier") {
        const identifier = assignment.left as IdentifierNode;
        return { keyNode: identifier, name: identifier.name };
      }
    }
    return undefined;
  }

  const member = node as MemberLikeNode;
  if (member.computed || !member.key) return undefined;

  if (member.key.type === "Identifier") {
    const identifier = member.key as IdentifierNode;
    return { keyNode: identifier, name: identifier.name };
  }

  if (member.key.type === "PrivateIdentifier") {
    const identifier = member.key as PrivateIdentifierNode;
    return { keyNode: identifier, name: identifier.name };
  }

  if (member.key.type === "Literal") {
    const literal = member.key as LiteralNode;
    if (typeof literal.value === "string" && UNQUOTED_IDENTIFIER_PATTERN.test(literal.value)) {
      return { keyNode: literal, name: literal.value };
    }
  }

  return undefined;
}

export function collectPatternIdentifiers(pattern: AstNode | undefined, result: IdentifierNode[] = []): IdentifierNode[] {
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

export function isPrimitiveLiteralInitializer(init: AstNode | undefined): boolean {
  if (!init) return false;
  if (init.type === "Literal") {
    const valueType = typeof (init as LiteralNode).value;
    return valueType === "string" || valueType === "number" || valueType === "boolean" || valueType === "bigint";
  }
  if (init.type === "TemplateLiteral") {
    return (init as TemplateLiteralNode).expressions.length === 0;
  }
  if (init.type === "UnaryExpression") {
    const unary = init as UnaryExpressionNode;
    if (unary.operator === "-" || unary.operator === "+" || unary.operator === "!") {
      return isPrimitiveLiteralInitializer(unary.argument);
    }
  }
  return false;
}

export function isTopLevelConst(declaratorNode: VariableDeclaratorNode): boolean {
  const declaration = declaratorNode.parent;
  if (declaration?.type !== "VariableDeclaration" || (declaration as VariableDeclarationNode).kind !== "const") {
    return false;
  }
  const container = declaration.parent;
  if (container?.type === "Program") return true;
  return container?.type === "ExportNamedDeclaration" && container.parent?.type === "Program";
}
