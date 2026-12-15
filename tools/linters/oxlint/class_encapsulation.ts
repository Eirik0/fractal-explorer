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

const FIELD_BAND_PUBLIC_READONLY = 0;
const FIELD_BAND_PRIVATE_READONLY = 1;
const FIELD_BAND_PUBLIC_MUTABLE = 2;
const FIELD_BAND_PRIVATE_MUTABLE = 3;

const METHOD_BAND_STATIC = 0;
const METHOD_BAND_CONSTRUCTOR = 1;
const METHOD_BAND_PUBLIC = 2;
const METHOD_BAND_PRIVATE = 3;

interface ClassOrderState {
  maxFieldBand: number;
  maxMethodBand: number;
  seenMethodOrConstructor: boolean;
}

export const classEncapsulationRule: OxlintRule = {
  meta: {
    type: "problem",
    docs: {
      description:
        "Enforce ES2022 #private encapsulation, 4-band PropertyDefinitions above constructor(), constructor-first method ordering, and zero static state.",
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
  const state: ClassOrderState = {
    maxFieldBand: -1,
    maxMethodBand: -1,
    seenMethodOrConstructor: false,
  };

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
      checkClassField(context, element, state);
      continue;
    }

    if (element.type === "MethodDefinition") {
      state.seenMethodOrConstructor = true;
      checkClassMethodOrder(context, element, state);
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
  state: ClassOrderState,
): void {
  const member = getMemberKey(field);
  const label = member?.name ?? "<field>";
  const target = member?.keyNode ?? field;

  if (field.static === true) {
    context.report({
      node: target,
      message: `Static field '${label}' is forbidden; define constants or shared state at module scope.`,
    });
    return;
  }

  if (state.seenMethodOrConstructor) {
    context.report({
      node: target,
      message: `Field '${label}' must be declared at the top of the class body above constructor() and all methods.`,
    });
    return;
  }

  checkFieldCallableInitializer(context, field.value, target, label);

  const band = classifyFieldBand(field);
  if (band < state.maxFieldBand) {
    context.report({
      node: target,
      message: formatFieldOrderMessage(label, band, state.maxFieldBand),
    });
    return;
  }
  state.maxFieldBand = band;
}

function classifyFieldBand(field: ClassFieldNode): number {
  const isPrivate =
    field.key.type === "PrivateIdentifier"
    || field.accessibility === "private"
    || field.accessibility === "protected";
  if (field.readonly === true) {
    return isPrivate ? FIELD_BAND_PRIVATE_READONLY : FIELD_BAND_PUBLIC_READONLY;
  }
  return isPrivate ? FIELD_BAND_PRIVATE_MUTABLE : FIELD_BAND_PUBLIC_MUTABLE;
}

function formatFieldOrderMessage(label: string, band: number, maxBand: number): string {
  if (band <= FIELD_BAND_PRIVATE_READONLY && maxBand >= FIELD_BAND_PUBLIC_MUTABLE) {
    return `Readonly field '${label}' must be declared above mutable class fields in readonly-first order.`;
  }
  if (band === FIELD_BAND_PUBLIC_READONLY) {
    return `Public readonly field '${label}' must precede '#private' readonly fields (public readonly -> #private readonly -> public mutable -> #private mutable).`;
  }
  return `Public mutable field '${label}' must precede '#private' mutable fields (public readonly -> #private readonly -> public mutable -> #private mutable).`;
}

function checkClassMethodOrder(
  context: RuleContext,
  method: MethodDefinitionNode,
  state: ClassOrderState,
): void {
  const member = getMemberKey(method);
  const label = method.kind === "constructor" ? "constructor" : (member?.name ?? "<method>");
  const target = member?.keyNode ?? method;
  const band = classifyMethodBand(method);

  if (band < state.maxMethodBand) {
    context.report({
      node: target,
      message: `Method '${label}' is out of order; order class callables as static factories -> constructor() -> public methods -> #private methods.`,
    });
    return;
  }
  state.maxMethodBand = band;
}

function classifyMethodBand(method: MethodDefinitionNode): number {
  if (method.kind === "constructor") {
    return METHOD_BAND_CONSTRUCTOR;
  }
  if (
    method.key.type === "PrivateIdentifier"
    || method.accessibility === "private"
    || method.accessibility === "protected"
  ) {
    return METHOD_BAND_PRIVATE;
  }
  return method.static === true ? METHOD_BAND_STATIC : METHOD_BAND_PUBLIC;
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
