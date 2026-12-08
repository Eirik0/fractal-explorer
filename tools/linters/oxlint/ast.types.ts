export interface AstNode {
  readonly type: string;
  readonly parent?: AstNode | undefined;
}

export interface IdentifierNode extends AstNode {
  readonly type: "Identifier";
  readonly name: string;
  readonly typeAnnotation?: AstNode | undefined;
}

export interface ObjectExpressionNode extends AstNode {
  readonly type: "ObjectExpression";
  readonly properties: readonly AstNode[];
}

export interface PrivateIdentifierNode extends AstNode {
  readonly type: "PrivateIdentifier";
  readonly name: string;
}

export interface LiteralNode extends AstNode {
  readonly type: "Literal";
  readonly value: string | number | bigint | boolean | RegExp | undefined;
}

interface TemplateElementNode extends AstNode {
  readonly type: "TemplateElement";
  readonly value: {
    readonly raw: string;
    readonly cooked?: string | undefined;
  };
}

export interface TemplateLiteralNode extends AstNode {
  readonly type: "TemplateLiteral";
  readonly expressions: readonly AstNode[];
  readonly quasis: readonly TemplateElementNode[];
}

export interface UnaryExpressionNode extends AstNode {
  readonly type: "UnaryExpression";
  readonly operator: string;
  readonly argument: AstNode;
}

export interface BinaryExpressionNode extends AstNode {
  readonly type: "BinaryExpression";
  readonly operator: string;
  readonly left: AstNode;
  readonly right: AstNode;
}

export interface AssignmentExpressionNode extends AstNode {
  readonly type: "AssignmentExpression";
  readonly operator: string;
  readonly left: AstNode;
  readonly right: AstNode;
}

export interface MemberExpressionNode extends AstNode {
  readonly type: "MemberExpression";
  readonly object: AstNode;
  readonly property: AstNode;
  readonly computed: boolean;
}

export interface TypeAssertionExpressionNode extends AstNode {
  readonly type: "TSAsExpression";
  readonly expression: AstNode;
}

export interface AssignmentPatternNode extends AstNode {
  readonly type: "AssignmentPattern";
  readonly left: AstNode;
  readonly right: AstNode;
}

export interface ArrayPatternNode extends AstNode {
  readonly type: "ArrayPattern";
  readonly elements: readonly (AstNode | undefined)[];
}

export interface RestElementNode extends AstNode {
  readonly type: "RestElement";
  readonly argument: AstNode;
}

export interface PropertyPatternNode extends AstNode {
  readonly type: "Property";
  readonly key: AstNode;
  readonly value: AstNode;
  readonly computed?: boolean | undefined;
}

export interface ObjectPatternNode extends AstNode {
  readonly type: "ObjectPattern";
  readonly properties: readonly AstNode[];
}

export interface MemberLikeNode extends AstNode {
  readonly key?: AstNode | undefined;
  readonly computed?: boolean | undefined;
  readonly kind?: string | undefined;
  readonly static?: boolean | undefined;
  readonly readonly?: boolean | undefined;
}

export interface NamedDeclarationNode extends AstNode {
  readonly id?: IdentifierNode | undefined;
}

export interface FunctionLikeNode extends AstNode {
  readonly id?: IdentifierNode | undefined;
  readonly params: readonly AstNode[];
}

export interface CatchClauseNode extends AstNode {
  readonly type: "CatchClause";
  readonly param?: AstNode | undefined;
}

export interface ImportBindingNode extends AstNode {
  readonly local: IdentifierNode;
}

export interface ImportSpecifierNode extends ImportBindingNode {
  readonly type: "ImportSpecifier";
  readonly imported: IdentifierNode | LiteralNode;
}

export interface ImportNamespaceSpecifierNode extends ImportBindingNode {
  readonly type: "ImportNamespaceSpecifier";
}

export interface ImportDeclarationNode extends AstNode {
  readonly type: "ImportDeclaration";
  readonly source: LiteralNode;
  readonly specifiers: readonly AstNode[];
}

export interface ChainExpressionNode extends AstNode {
  readonly type: "ChainExpression";
  readonly expression: AstNode;
}

export interface TypeParameterNode extends AstNode {
  readonly type: "TSTypeParameter";
  readonly name: IdentifierNode | string;
}

export interface VariableDeclarationNode extends AstNode {
  readonly type: "VariableDeclaration";
  readonly kind: "const" | "let" | "var" | "using" | "await using";
}

export interface VariableDeclaratorNode extends AstNode {
  readonly type: "VariableDeclarator";
  readonly id: AstNode;
  readonly init?: AstNode | undefined;
}

export interface CallExpressionNode extends AstNode {
  readonly type: "CallExpression";
  readonly callee: AstNode;
  readonly arguments: readonly AstNode[];
}

interface RuleReportDescriptor {
  readonly node: AstNode;
  readonly message: string;
}

export interface RuleContext<TOptions extends readonly unknown[] = readonly unknown[]> {
  readonly filename: string;
  readonly options: TOptions;
  report(descriptor: RuleReportDescriptor): void;
}

type RuleVisitors = Readonly<Record<string, ((node: never) => void) | undefined>>;

export interface OxlintRule<TOptions extends readonly unknown[] = readonly unknown[]> {
  readonly meta: {
    readonly type: "problem" | "suggestion" | "layout";
    readonly docs: {
      readonly description: string;
    };
    readonly schema: readonly Record<string, unknown>[];
  };
  create(context: RuleContext<TOptions>): RuleVisitors;
}
