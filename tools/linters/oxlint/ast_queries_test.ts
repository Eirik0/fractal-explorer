import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  collectPatternIdentifiers,
  getMemberKey,
  getStaticString,
  isPrimitiveLiteralInitializer,
  isStrictCamelCase,
  isStrictPascalCase,
  isTopLevelConst,
  isTypeParameterPascalCase,
  isUpperCase,
  unwrapChain,
  unwrapTypeExpressions,
} from "./ast_queries.ts";
import {
  type AstNode,
  type IdentifierNode,
  type LiteralNode,
  type ProgramNode,
  type PropertyDefinitionNode,
  type VariableDeclarationNode,
  type VariableDeclaratorNode,
} from "./ast_types.ts";

void describe("ast_queries", () => {
  void it("validates strictCamelCase, word-cased PascalCase, type parameters, and UPPER_CASE", () => {
    assert.equal(isStrictCamelCase("create2DContext"), true);
    assert.equal(isStrictCamelCase("rgbToHex"), true);
    assert.equal(isStrictCamelCase("parseHTML"), false);
    assert.equal(isStrictCamelCase("trailing_"), false);

    assert.equal(isStrictPascalCase("Canvas2D"), true);
    assert.equal(isStrictPascalCase("XAxis"), true);
    assert.equal(isStrictPascalCase("WebGpu"), true);
    assert.equal(isStrictPascalCase("ASTNode"), false);

    assert.equal(isTypeParameterPascalCase("T"), true);
    assert.equal(isTypeParameterPascalCase("TValue"), true);
    assert.equal(isTypeParameterPascalCase("TBadURL"), false);

    assert.equal(isUpperCase("MAX_COLOR_STEPS"), true);
    assert.equal(isUpperCase("maxSteps"), false);
  });

  void it("unwraps ChainExpression, reads static strings, and extracts member keys", () => {
    const ident: IdentifierNode = { type: "Identifier", name: "renderFrame" };
    assert.equal(unwrapChain({ type: "ChainExpression", expression: ident }), ident);
    assert.equal(unwrapChain(ident), ident);
    assert.equal(
      unwrapTypeExpressions({
        type: "ParenthesizedExpression",
        expression: {
          type: "TSSatisfiesExpression",
          expression: { type: "TSAsExpression", expression: ident },
        },
      }),
      ident,
    );

    const strLit: LiteralNode = { type: "Literal", value: "href" };
    const numLit: LiteralNode = { type: "Literal", value: 42 };
    assert.equal(getStaticString(strLit), "href");
    assert.equal(getStaticString(numLit), undefined);
    assert.equal(
      getStaticString({
        type: "TemplateLiteral",
        expressions: [],
        quasis: [{ type: "TemplateElement", value: { raw: "ok", cooked: "ok" } }],
      }),
      "ok",
    );

    const propDef: PropertyDefinitionNode = {
      type: "PropertyDefinition",
      key: { type: "PrivateIdentifier", name: "state" },
    };
    assert.equal(getMemberKey(propDef)?.name, "state");

    const computedValid: PropertyDefinitionNode = {
      type: "PropertyDefinition",
      computed: true,
      key: { type: "Literal", value: "validKey" },
    };
    const computedPath: PropertyDefinitionNode = {
      type: "PropertyDefinition",
      computed: true,
      key: { type: "Literal", value: "/ws" },
    };
    assert.equal(getMemberKey(computedValid)?.name, "validKey");
    assert.equal(getMemberKey(computedPath), undefined);
  });

  void it("collects destructuring pattern identifiers and classifies primitive top-level consts", () => {
    const pattern: AstNode = {
      type: "ObjectPattern",
      properties: [
        {
          type: "Property",
          key: { type: "Identifier", name: "a" },
          value: {
            type: "AssignmentPattern",
            left: { type: "Identifier", name: "alpha" },
            right: { type: "Literal", value: 1 },
          },
        },
        {
          type: "RestElement",
          argument: {
            type: "ArrayPattern",
            elements: [undefined, { type: "Identifier", name: "beta" }],
          },
        },
      ],
    };
    assert.deepEqual(
      collectPatternIdentifiers(pattern).map(node => node.name),
      ["alpha", "beta"],
    );

    const mathInit: AstNode = {
      type: "BinaryExpression",
      operator: "*",
      left: {
        type: "MemberExpression",
        computed: false,
        object: { type: "Identifier", name: "Math" },
        property: { type: "Identifier", name: "PI" },
      },
      right: {
        type: "UnaryExpression",
        operator: "-",
        argument: { type: "Literal", value: 2 },
      },
    };
    assert.equal(isPrimitiveLiteralInitializer(mathInit), true);
    assert.equal(isPrimitiveLiteralInitializer(undefined), false);

    const program: ProgramNode = { type: "Program", body: [] };
    const decl: VariableDeclarationNode = {
      type: "VariableDeclaration",
      kind: "const",
      declarations: [],
      parent: program,
    };
    const declarator: VariableDeclaratorNode = {
      type: "VariableDeclarator",
      id: { type: "Identifier", name: "LIMIT" },
      init: { type: "Literal", value: 10 },
      parent: decl,
    };
    assert.equal(isTopLevelConst(declarator), true);
  });
});
