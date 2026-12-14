import { getMemberKey, unwrapChain, unwrapTypeExpressions } from "./ast_queries.ts";
import {
  type AccessorPropertyNode,
  type ArrowFunctionExpressionNode,
  type AstNode,
  type ClassBodyNode,
  type MethodDefinitionNode,
  type OxlintRule,
  type PropertyDefinitionNode,
  type RuleContext,
  type TsAbstractAccessorPropertyNode,
  type TsAbstractMethodDefinitionNode,
  type TsAbstractPropertyDefinitionNode,
  type TsParameterPropertyNode,
} from "./ast_types.ts";

type ClassFieldNode = AccessorPropertyNode | PropertyDefinitionNode;

type TsAccessibilityMemberNode =
  | AccessorPropertyNode
  | MethodDefinitionNode
  | PropertyDefinitionNode
  | TsAbstractAccessorPropertyNode
  | TsAbstractMethodDefinitionNode
  | TsAbstractPropertyDefinitionNode;

export const classEncapsulationRule: OxlintRule = {
  meta: {
    type: "problem",
    docs: {
      description:
        "Enforce ES2022 #private encapsulation, all PropertyDefinitions above constructor() in readonly-first order, and zero static state.",
    },
    schema: [],
  },
  create(context) {
    return {
      ClassBody(node: ClassBodyNode): void {
        checkClassBody(context, node);
      },
      TSParameterProperty(node: TsParameterPropertyNode): void {
        context.report({
          node,
          message:
            "Constructor parameter properties are forbidden; declare explicit fields above constructor() using #private for internal state.",
        });
      },
    };
  },
};

function checkClassBody(context: RuleContext, bodyNode: ClassBodyNode): void {
  let seenMethodOrConstructor = false;
  let seenMutableField = false;

  for (const element of bodyNode.body) {
    if (element.type === "StaticBlock") {
      context.report({
        node: element,
        message: "Class static {} initialization blocks are forbidden; initialize at module scope.",
      });
      continue;
    }

    if (isAccessibilityBearingMember(element)) {
      checkMemberAccessibility(context, element);
    }

    if (element.type === "PropertyDefinition" || element.type === "AccessorProperty") {
      seenMutableField = checkClassField(
        context,
        element,
        seenMethodOrConstructor,
        seenMutableField,
      );
      continue;
    }

    if (element.type === "MethodDefinition") {
      seenMethodOrConstructor = true;
    }
  }
}

function isAccessibilityBearingMember(node: AstNode): node is TsAccessibilityMemberNode {
  return (
    node.type === "PropertyDefinition"
    || node.type === "AccessorProperty"
    || node.type === "MethodDefinition"
    || node.type === "TSAbstractPropertyDefinition"
    || node.type === "TSAbstractAccessorProperty"
    || node.type === "TSAbstractMethodDefinition"
  );
}

function checkMemberAccessibility(context: RuleContext, node: TsAccessibilityMemberNode): void {
  if (node.accessibility !== "private" && node.accessibility !== "protected") {
    return;
  }
  if (
    node.type === "MethodDefinition"
    && node.kind === "constructor"
    && node.accessibility === "private"
  ) {
    return;
  }
  const label = getMemberKey(node)?.name ?? "<member>";
  context.report({
    node: getMemberKey(node)?.keyNode ?? node,
    message: `TypeScript '${node.accessibility}' modifier on '${label}' is forbidden; use native ES2022 '#private' fields and methods for runtime slot encapsulation.`,
  });
}

function checkClassField(
  context: RuleContext,
  field: ClassFieldNode,
  seenMethodOrConstructor: boolean,
  seenMutableField: boolean,
): boolean {
  const member = getMemberKey(field);
  const label = member?.name ?? "<field>";
  const target = member?.keyNode ?? field;

  if (field.static === true) {
    context.report({
      node: target,
      message: `Static field '${label}' is forbidden; define constants or shared state at module scope.`,
    });
    return seenMutableField;
  }

  if (seenMethodOrConstructor) {
    context.report({
      node: target,
      message: `Field '${label}' must be declared at the top of the class body above constructor() and all methods.`,
    });
    return seenMutableField;
  }

  checkFieldCallableInitializer(context, field.value, target, label);

  if (field.readonly === true) {
    if (seenMutableField) {
      context.report({
        node: target,
        message: `Readonly field '${label}' must be declared above mutable class fields in readonly-first order.`,
      });
    }
    return seenMutableField;
  }

  return true;
}

function checkFieldCallableInitializer(
  context: RuleContext,
  rawInit: AstNode | undefined,
  target: AstNode,
  label: string,
): void {
  const init = unwrapTypeExpressions(rawInit);
  if (!init) return;
  if (
    init.type === "FunctionExpression"
    || (init.type === "ArrowFunctionExpression" && !isSingleThisMethodForwarder(init))
  ) {
    context.report({
      node: target,
      message: `Function-valued field '${label}' must be a single-statement forwarder to a class method (e.g., '() => { this.#method(); }'); move implementation bodies into methods below constructor().`,
    });
  }
}

function isSingleThisMethodForwarder(arrow: ArrowFunctionExpressionNode): boolean {
  const body = arrow.body;
  if (!body) return false;
  if (body.type !== "BlockStatement") {
    return isThisMethodCall(body);
  }
  if (body.body.length !== 1) return false;
  const sole = body.body[0];
  if (sole?.type === "ExpressionStatement") {
    return isThisMethodCall(sole.expression);
  }
  if (sole?.type === "ReturnStatement" && sole.argument) {
    return isThisMethodCall(sole.argument);
  }
  return false;
}

function isThisMethodCall(expr: AstNode): boolean {
  const target = unwrapChain(unwrapTypeExpressions(expr) ?? expr);
  if (target.type !== "CallExpression") return false;
  const callee = unwrapChain(target.callee);
  return callee.type === "MemberExpression" && callee.object.type === "ThisExpression";
}
