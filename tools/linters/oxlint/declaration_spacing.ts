import { getMemberKey, unwrapTypeExpressions } from "./ast_queries.ts";
import {
  type AstNode,
  type BlockStatementNode,
  type ClassBodyNode,
  type OxlintRule,
  type ProgramNode,
  type RuleContext,
  type SourceLocation,
  type VariableDeclarationNode,
} from "./ast_types.ts";

type SiblingTier = "import" | "overload" | "spaced" | "compact";

interface ClassifiedSibling {
  readonly node: AstNode;
  readonly loc: SourceLocation;
  readonly range: readonly [number, number];
  readonly tier: SiblingTier;
  readonly overloadKey: string | undefined;
}

export const declarationSpacingRule: OxlintRule = {
  meta: {
    type: "layout",
    fixable: "whitespace",
    docs: {
      description:
        "Enforce a blank line around functions, classes, methods, multi-line types, and function-valued lambdas.",
    },
    schema: [],
  },
  create(context) {
    return {
      Program(node: ProgramNode): void {
        checkSiblingList(
          context,
          node.body.flatMap(stmt => classifyProgramStatement(stmt)),
          "Separate top-level declarations, functions, and lambdas with a blank line.",
        );
      },
      BlockStatement(node: BlockStatementNode): void {
        checkSiblingList(
          context,
          node.body.flatMap(stmt => classifyBlockStatement(stmt)),
          "Separate local function and multi-line lambda declarations with a blank line.",
        );
      },
      ClassBody(node: ClassBodyNode): void {
        checkSiblingList(
          context,
          node.body.flatMap(elem => classifyClassElement(elem)),
          "Separate class methods, constructor(), multi-line fields, and lambda fields with a blank line.",
        );
      },
    };
  },
};

function checkSiblingList(
  context: RuleContext,
  items: readonly ClassifiedSibling[],
  message: string,
): void {
  for (let index = 1; index < items.length; index += 1) {
    const prev = items[index - 1];
    const curr = items[index];
    if (
      prev
      && curr
      && requiresBlankLine(prev, curr)
      && !hasBlankLineBetween(context, prev, curr)
    ) {
      reportMissingBlankLine(context, prev, curr, message);
    }
  }
}

function requiresBlankLine(prev: ClassifiedSibling, curr: ClassifiedSibling): boolean {
  if (prev.tier === "import" && curr.tier === "import") {
    return false;
  }
  if (
    prev.tier === "overload"
    && prev.overloadKey !== undefined
    && prev.overloadKey === curr.overloadKey
  ) {
    return false;
  }
  return prev.tier !== "compact" || curr.tier !== "compact";
}

function hasBlankLineBetween(
  context: RuleContext,
  prev: ClassifiedSibling,
  curr: ClassifiedSibling,
): boolean {
  const prevEndLine = prev.loc.end.line;
  const currStartLine = curr.loc.start.line;
  if (currStartLine <= prevEndLine + 1) {
    return false;
  }
  return context.sourceCode.lines
    .slice(prevEndLine, currStartLine - 1)
    .some(line => line.trim() === "");
}

function reportMissingBlankLine(
  context: RuleContext,
  prev: ClassifiedSibling,
  curr: ClassifiedSibling,
  message: string,
): void {
  const leadingComment = context.sourceCode
    .getCommentsBefore(curr.node)
    .find(comment => comment.loc.start.line > prev.loc.end.line);
  const anchorRange = leadingComment?.range ?? curr.range;
  const anchorColumn = leadingComment?.loc.start.column ?? curr.loc.start.column;
  const lineStartOffset = Math.max(0, anchorRange[0] - anchorColumn);

  context.report({
    node: curr.node,
    message,
    fix: fixer => fixer.insertTextBeforeRange([lineStartOffset, lineStartOffset], "\n"),
  });
}

function classifyProgramStatement(stmt: AstNode): readonly ClassifiedSibling[] {
  const { loc, range } = stmt;
  if (!loc || !range) return [];
  const inner = unwrapExportedDeclaration(stmt);

  if (stmt.type === "ImportDeclaration") {
    return [{ node: stmt, loc, range, tier: "import", overloadKey: undefined }];
  }
  if (inner.type === "TSDeclareFunction") {
    return [{ node: stmt, loc, range, tier: "overload", overloadKey: inner.id?.name }];
  }
  if (inner.type === "FunctionDeclaration") {
    return [{ node: stmt, loc, range, tier: "spaced", overloadKey: inner.id?.name }];
  }
  if (isSpacedTopLevelNode(inner, loc)) {
    return [{ node: stmt, loc, range, tier: "spaced", overloadKey: undefined }];
  }
  return [{ node: stmt, loc, range, tier: "compact", overloadKey: undefined }];
}

function isSpacedTopLevelNode(inner: AstNode, outerLoc: SourceLocation): boolean {
  if (inner.type === "ClassDeclaration") return true;
  if (inner.type === "VariableDeclaration") {
    return hasCallableDeclarator(inner, false);
  }
  if (inner.type === "TSInterfaceDeclaration" || inner.type === "TSTypeAliasDeclaration") {
    return outerLoc.start.line !== outerLoc.end.line;
  }
  return false;
}

function classifyBlockStatement(stmt: AstNode): readonly ClassifiedSibling[] {
  const { loc, range } = stmt;
  if (!loc || !range) return [];

  if (stmt.type === "TSDeclareFunction") {
    return [{ node: stmt, loc, range, tier: "overload", overloadKey: stmt.id?.name }];
  }
  if (stmt.type === "FunctionDeclaration") {
    return [{ node: stmt, loc, range, tier: "spaced", overloadKey: stmt.id?.name }];
  }
  if (
    stmt.type === "ClassDeclaration"
    || (stmt.type === "VariableDeclaration" && hasCallableDeclarator(stmt, true))
  ) {
    return [{ node: stmt, loc, range, tier: "spaced", overloadKey: undefined }];
  }
  return [{ node: stmt, loc, range, tier: "compact", overloadKey: undefined }];
}

function classifyClassElement(elem: AstNode): readonly ClassifiedSibling[] {
  const { loc, range } = elem;
  if (!loc || !range) return [];

  if (elem.type === "MethodDefinition") {
    const keyName = getMemberKey(elem)?.name;
    const isOverload = elem.value.type === "TSEmptyBodyFunctionExpression";
    return [
      {
        node: elem,
        loc,
        range,
        tier: isOverload ? "overload" : "spaced",
        overloadKey: keyName,
      },
    ];
  }
  if (elem.type === "StaticBlock" || isSpacedClassProperty(elem, loc)) {
    return [{ node: elem, loc, range, tier: "spaced", overloadKey: undefined }];
  }
  return [{ node: elem, loc, range, tier: "compact", overloadKey: undefined }];
}

function isSpacedClassProperty(elem: AstNode, loc: SourceLocation): boolean {
  if (elem.type !== "PropertyDefinition" && elem.type !== "AccessorProperty") {
    return false;
  }
  return loc.start.line !== loc.end.line || isCallableInitializer(elem.value, false);
}

function unwrapExportedDeclaration(stmt: AstNode): AstNode {
  if (stmt.type === "ExportNamedDeclaration" && stmt.declaration) {
    return stmt.declaration;
  }
  if (stmt.type === "ExportDefaultDeclaration") {
    return stmt.declaration;
  }
  return stmt;
}

function hasCallableDeclarator(node: VariableDeclarationNode, requireBlockBody: boolean): boolean {
  return node.declarations.some(declarator =>
    isCallableInitializer(declarator.init, requireBlockBody),
  );
}

function isCallableInitializer(rawInit: AstNode | undefined, requireBlockBody: boolean): boolean {
  const cursor = unwrapTypeExpressions(rawInit);
  if (!cursor) return false;
  if (cursor.type === "FunctionExpression") return true;
  if (cursor.type === "ArrowFunctionExpression") {
    return !requireBlockBody || cursor.body?.type === "BlockStatement";
  }
  return false;
}
