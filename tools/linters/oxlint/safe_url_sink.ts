import { getStaticString, unwrapChain } from "./ast_queries.ts";
import {
  type AssignmentExpressionNode,
  type AstNode,
  type CallExpressionNode,
  type MemberExpressionNode,
  type OxlintRule,
  type RuleContext,
} from "./ast_types.ts";

export interface SafeUrlSinkOptions {
  readonly allowValidatorFunctions?: readonly string[];
}

type SafeUrlContext = RuleContext<readonly [SafeUrlSinkOptions?]>;

const DEFAULT_VALIDATORS = ["validateSafeUrl", "toSafeUrl"];
const URL_PROPERTIES = new Set(["href", "src", "xlinkHref", "action", "formAction"]);
const URL_ATTRIBUTES = new Set(["href", "src", "xlink:href", "action", "formaction"]);
const GLOBAL_RECEIVERS = new Set(["window", "globalThis", "self", "document"]);
const OPEN_RECEIVERS = new Set(["window", "globalThis", "self"]);
const SAFE_LITERAL_SCHEMES = ["https://", "http://", "blob:", "#", "./", "../"];

export const safeUrlSinkRule: OxlintRule<readonly [SafeUrlSinkOptions?]> = {
  meta: {
    type: "problem",
    docs: {
      description:
        "Require allowlisted http:/https:/blob: or explicit relative URL validation before DOM and navigation URL sinks.",
    },
    schema: [
      {
        type: "object",
        properties: {
          allowValidatorFunctions: {
            type: "array",
            items: { type: "string" },
          },
        },
        additionalProperties: false,
      },
    ],
  },
  create(context) {
    const validators = new Set(context.options[0]?.allowValidatorFunctions ?? DEFAULT_VALIDATORS);

    return {
      AssignmentExpression(node: AssignmentExpressionNode): void {
        checkUrlAssignment(context, node, validators);
      },
      CallExpression(node: CallExpressionNode): void {
        checkUrlCall(context, node, validators);
      },
    };
  },
};

function checkUrlAssignment(
  context: SafeUrlContext,
  node: AssignmentExpressionNode,
  validators: ReadonlySet<string>,
): void {
  const left = unwrapChain(node.left);
  if (left.type === "Identifier" && left.name === "location") {
    reportIfUnsafeUrl(context, node, node.right, "location", validators);
    return;
  }
  if (left.type !== "MemberExpression") return;

  const propName = getMemberName(left);
  if (!propName) return;

  if (propName.toLowerCase() === "srcdoc") {
    context.report({
      node,
      message: "Assigning to 'srcdoc' is forbidden under strict HTML/CSP sink isolation.",
    });
    return;
  }
  if (propName === "location" && isGlobalReceiver(left.object)) {
    reportIfUnsafeUrl(context, node, node.right, "location", validators);
    return;
  }
  if (URL_PROPERTIES.has(propName)) {
    reportIfUnsafeUrl(context, node, node.right, `.${propName}`, validators);
  }
}

function checkUrlCall(
  context: SafeUrlContext,
  node: CallExpressionNode,
  validators: ReadonlySet<string>,
): void {
  const callee = unwrapChain(node.callee);
  if (callee.type === "Identifier") {
    if (callee.name === "open" && node.arguments[0]) {
      reportIfUnsafeUrl(context, node, node.arguments[0], "open()", validators);
    }
    return;
  }
  if (callee.type === "MemberExpression") {
    checkMemberUrlCall(context, node, callee, validators);
  }
}

function checkMemberUrlCall(
  context: SafeUrlContext,
  node: CallExpressionNode,
  callee: MemberExpressionNode,
  validators: ReadonlySet<string>,
): void {
  const method = getMemberName(callee);
  if (!method) return;

  if (method === "open") {
    if (isOpenReceiver(callee.object) && node.arguments[0]) {
      reportIfUnsafeUrl(context, node, node.arguments[0], "open()", validators);
    }
    return;
  }
  if (method === "assign" || method === "replace") {
    if (isLocationObject(callee.object)) {
      reportIfUnsafeUrl(context, node, node.arguments[0], `location.${method}()`, validators);
    }
    return;
  }
  if (method === "setAttribute" || method === "setAttributeNS") {
    checkSetAttributeUrl(context, node, method, validators);
  }
}

function checkSetAttributeUrl(
  context: SafeUrlContext,
  node: CallExpressionNode,
  method: "setAttribute" | "setAttributeNS",
  validators: ReadonlySet<string>,
): void {
  const attrArg = method === "setAttribute" ? node.arguments[0] : node.arguments[1];
  const valArg = method === "setAttribute" ? node.arguments[1] : node.arguments[2];
  if (!attrArg) return;

  const attrName = getStaticString(attrArg)?.toLowerCase();
  if (attrName === "srcdoc") {
    context.report({
      node,
      message: `Setting 'srcdoc' via ${method}() is forbidden under strict HTML/CSP sink isolation.`,
    });
    return;
  }
  if (attrName !== undefined && URL_ATTRIBUTES.has(attrName)) {
    reportIfUnsafeUrl(context, node, valArg, `${method}('${attrName}')`, validators);
  }
}

function reportIfUnsafeUrl(
  context: SafeUrlContext,
  sinkNode: AstNode,
  valueNode: AstNode | undefined,
  sinkLabel: string,
  validators: ReadonlySet<string>,
): void {
  if (isAllowedUrlExpression(valueNode, validators)) return;
  context.report({
    node: valueNode ?? sinkNode,
    message: `URL passed to '${sinkLabel}' must be an allowlisted static 'http:'/'https:'/'blob:'/relative literal, 'URL.createObjectURL(...)', or an allowlisted URL validator call.`,
  });
}

function isAllowedUrlExpression(
  valueNode: AstNode | undefined,
  validators: ReadonlySet<string>,
): boolean {
  if (!valueNode) return false;
  const unwrapped = unwrapChain(valueNode);

  const staticText = getStaticString(unwrapped);
  if (staticText !== undefined) {
    return isSafeStaticUrl(staticText);
  }

  if (unwrapped.type !== "CallExpression") return false;
  const callee = unwrapChain(unwrapped.callee);
  if (callee.type === "Identifier") {
    return validators.has(callee.name);
  }
  if (callee.type === "MemberExpression") {
    return isCreateObjectUrlCall(callee);
  }
  return false;
}

function isSafeStaticUrl(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.startsWith("//") || trimmed.startsWith("/\\")) return false;
  if (trimmed.startsWith("/")) return true;
  return SAFE_LITERAL_SCHEMES.some(prefix => trimmed.startsWith(prefix));
}

function isCreateObjectUrlCall(callee: MemberExpressionNode): boolean {
  if (getMemberName(callee) !== "createObjectURL") return false;
  const receiver = unwrapChain(callee.object);
  if (receiver.type === "Identifier") {
    return receiver.name === "URL";
  }
  if (receiver.type !== "MemberExpression") return false;
  return isOpenReceiver(receiver.object) && getMemberName(receiver) === "URL";
}

function isLocationObject(node: AstNode): boolean {
  const target = unwrapChain(node);
  if (target.type === "Identifier") {
    return target.name === "location";
  }
  if (target.type !== "MemberExpression") return false;
  return getMemberName(target) === "location" && isGlobalReceiver(target.object);
}

function isGlobalReceiver(node: AstNode): boolean {
  const target = unwrapChain(node);
  return target.type === "Identifier" && GLOBAL_RECEIVERS.has(target.name);
}

function isOpenReceiver(node: AstNode): boolean {
  const target = unwrapChain(node);
  return target.type === "Identifier" && OPEN_RECEIVERS.has(target.name);
}

function getMemberName(member: MemberExpressionNode): string | undefined {
  if (member.computed) {
    return getStaticString(member.property);
  }
  return member.property.type === "Identifier" ? member.property.name : undefined;
}
