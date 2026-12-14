export interface SourcePosition {
  readonly line: number;
  readonly column: number;
}

export interface SourceLocation {
  readonly start: SourcePosition;
  readonly end: SourcePosition;
}

export interface SourceComment {
  readonly loc: SourceLocation;
  readonly range: readonly [number, number];
}

interface AstNodeBase {
  readonly parent?: AstNode | undefined;
  readonly loc?: SourceLocation | undefined;
  readonly range?: readonly [number, number] | undefined;
}

export interface ProgramNode extends AstNodeBase {
  readonly type: "Program";
  readonly body: readonly AstNode[];
}

export interface BlockStatementNode extends AstNodeBase {
  readonly type: "BlockStatement";
  readonly body: readonly AstNode[];
}

export interface ExpressionStatementNode extends AstNodeBase {
  readonly type: "ExpressionStatement";
  readonly expression: AstNode;
}

export interface ThisExpressionNode extends AstNodeBase {
  readonly type: "ThisExpression";
}

export interface ParenthesizedExpressionNode extends AstNodeBase {
  readonly type: "ParenthesizedExpression";
  readonly expression: AstNode;
}

export interface ReturnStatementNode extends AstNodeBase {
  readonly type: "ReturnStatement";
  readonly argument?: AstNode | undefined;
}

export interface IfStatementNode extends AstNodeBase {
  readonly type: "IfStatement";
  readonly test: AstNode;
  readonly consequent: AstNode;
  readonly alternate?: AstNode | undefined;
}

export interface ConditionalExpressionNode extends AstNodeBase {
  readonly type: "ConditionalExpression";
  readonly test: AstNode;
  readonly consequent: AstNode;
  readonly alternate: AstNode;
}

export interface IdentifierNode extends AstNodeBase {
  readonly type: "Identifier";
  readonly name: string;
  readonly typeAnnotation?: TsTypeAnnotationNode | undefined;
}

export interface PrivateIdentifierNode extends AstNodeBase {
  readonly type: "PrivateIdentifier";
  readonly name: string;
}

export interface LiteralNode extends AstNodeBase {
  readonly type: "Literal";
  readonly value: string | number | bigint | boolean | RegExp | undefined;
}

export interface TemplateElementNode extends AstNodeBase {
  readonly type: "TemplateElement";
  readonly value: {
    readonly raw: string;
    readonly cooked?: string | undefined;
  };
}

export interface TemplateLiteralNode extends AstNodeBase {
  readonly type: "TemplateLiteral";
  readonly expressions: readonly AstNode[];
  readonly quasis: readonly TemplateElementNode[];
}

export interface UnaryExpressionNode extends AstNodeBase {
  readonly type: "UnaryExpression";
  readonly operator: string;
  readonly argument: AstNode;
}

export interface BinaryExpressionNode extends AstNodeBase {
  readonly type: "BinaryExpression";
  readonly operator: string;
  readonly left: AstNode;
  readonly right: AstNode;
}

export interface AssignmentExpressionNode extends AstNodeBase {
  readonly type: "AssignmentExpression";
  readonly operator: string;
  readonly left: AstNode;
  readonly right: AstNode;
}

export interface MemberExpressionNode extends AstNodeBase {
  readonly type: "MemberExpression";
  readonly object: AstNode;
  readonly property: AstNode;
  readonly computed: boolean;
}

export interface ChainExpressionNode extends AstNodeBase {
  readonly type: "ChainExpression";
  readonly expression: AstNode;
}

export interface CallExpressionNode extends AstNodeBase {
  readonly type: "CallExpression";
  readonly callee: AstNode;
  readonly arguments: readonly AstNode[];
}

export interface ObjectExpressionNode extends AstNodeBase {
  readonly type: "ObjectExpression";
  readonly properties: readonly AstNode[];
}

export interface SpreadElementNode extends AstNodeBase {
  readonly type: "SpreadElement";
  readonly argument: AstNode;
}

export interface PropertyNode extends AstNodeBase {
  readonly type: "Property";
  readonly key: AstNode;
  readonly value: AstNode;
  readonly kind?: "init" | "get" | "set" | undefined;
  readonly computed?: boolean | undefined;
  readonly method?: boolean | undefined;
  readonly shorthand?: boolean | undefined;
}

export interface AssignmentPatternNode extends AstNodeBase {
  readonly type: "AssignmentPattern";
  readonly left: AstNode;
  readonly right: AstNode;
}

export interface ArrayPatternNode extends AstNodeBase {
  readonly type: "ArrayPattern";
  readonly elements: readonly (AstNode | undefined)[];
}

export interface ObjectPatternNode extends AstNodeBase {
  readonly type: "ObjectPattern";
  readonly properties: readonly AstNode[];
}

export interface RestElementNode extends AstNodeBase {
  readonly type: "RestElement";
  readonly argument: AstNode;
}

export interface CatchClauseNode extends AstNodeBase {
  readonly type: "CatchClause";
  readonly param?: AstNode | undefined;
}

export interface VariableDeclarationNode extends AstNodeBase {
  readonly type: "VariableDeclaration";
  readonly kind: "const" | "let" | "var" | "using" | "await using";
  readonly declarations: readonly VariableDeclaratorNode[];
}

export interface VariableDeclaratorNode extends AstNodeBase {
  readonly type: "VariableDeclarator";
  readonly id: AstNode;
  readonly init?: AstNode | undefined;
}

export interface FunctionDeclarationNode extends AstNodeBase {
  readonly type: "FunctionDeclaration";
  readonly id?: IdentifierNode | undefined;
  readonly params: readonly AstNode[];
}

export interface FunctionExpressionNode extends AstNodeBase {
  readonly type: "FunctionExpression";
  readonly id?: IdentifierNode | undefined;
  readonly params: readonly AstNode[];
}

export interface ArrowFunctionExpressionNode extends AstNodeBase {
  readonly type: "ArrowFunctionExpression";
  readonly id?: IdentifierNode | undefined;
  readonly params: readonly AstNode[];
  readonly body?: AstNode | undefined;
}

export interface ClassBodyNode extends AstNodeBase {
  readonly type: "ClassBody";
  readonly body: readonly AstNode[];
}

export interface ClassDeclarationNode extends AstNodeBase {
  readonly type: "ClassDeclaration";
  readonly id?: IdentifierNode | undefined;
  readonly body: ClassBodyNode;
}

export interface ClassExpressionNode extends AstNodeBase {
  readonly type: "ClassExpression";
  readonly id?: IdentifierNode | undefined;
  readonly body: ClassBodyNode;
}

export type MemberAccessibility = "public" | "private" | "protected";

export interface PropertyDefinitionNode extends AstNodeBase {
  readonly type: "PropertyDefinition";
  readonly key: AstNode;
  readonly value?: AstNode | undefined;
  readonly computed?: boolean | undefined;
  readonly static?: boolean | undefined;
  readonly readonly?: boolean | undefined;
  readonly accessibility?: MemberAccessibility | undefined;
}

export interface AccessorPropertyNode extends AstNodeBase {
  readonly type: "AccessorProperty";
  readonly key: AstNode;
  readonly value?: AstNode | undefined;
  readonly computed?: boolean | undefined;
  readonly static?: boolean | undefined;
  readonly readonly?: boolean | undefined;
  readonly accessibility?: MemberAccessibility | undefined;
}

export interface MethodDefinitionNode extends AstNodeBase {
  readonly type: "MethodDefinition";
  readonly key: AstNode;
  readonly value: FunctionExpressionNode | TsEmptyBodyFunctionExpressionNode;
  readonly kind: "constructor" | "method" | "get" | "set";
  readonly computed?: boolean | undefined;
  readonly static?: boolean | undefined;
  readonly accessibility?: MemberAccessibility | undefined;
}

export interface StaticBlockNode extends AstNodeBase {
  readonly type: "StaticBlock";
  readonly body: readonly AstNode[];
}

export interface ImportSpecifierNode extends AstNodeBase {
  readonly type: "ImportSpecifier";
  readonly imported: IdentifierNode | LiteralNode;
  readonly local: IdentifierNode;
  readonly importKind?: "type" | "value" | undefined;
}

export interface ImportDefaultSpecifierNode extends AstNodeBase {
  readonly type: "ImportDefaultSpecifier";
  readonly local: IdentifierNode;
}

export interface ImportNamespaceSpecifierNode extends AstNodeBase {
  readonly type: "ImportNamespaceSpecifier";
  readonly local: IdentifierNode;
}

export interface ImportDeclarationNode extends AstNodeBase {
  readonly type: "ImportDeclaration";
  readonly source: LiteralNode;
  readonly specifiers: readonly ImportBindingNode[];
  readonly importKind?: "type" | "value" | undefined;
}

export interface ExportSpecifierNode extends AstNodeBase {
  readonly type: "ExportSpecifier";
  readonly local: IdentifierNode | LiteralNode;
  readonly exported: IdentifierNode | LiteralNode;
  readonly exportKind?: "type" | "value" | undefined;
}

export interface ExportNamedDeclarationNode extends AstNodeBase {
  readonly type: "ExportNamedDeclaration";
  readonly declaration?: AstNode | undefined;
  readonly specifiers: readonly ExportSpecifierNode[];
  readonly source?: LiteralNode | undefined;
  readonly exportKind?: "type" | "value" | undefined;
}

export interface ExportDefaultDeclarationNode extends AstNodeBase {
  readonly type: "ExportDefaultDeclaration";
  readonly declaration: AstNode;
}

export interface ExportAllDeclarationNode extends AstNodeBase {
  readonly type: "ExportAllDeclaration";
  readonly source: LiteralNode;
  readonly exportKind?: "type" | "value" | undefined;
}

export interface TypeAssertionExpressionNode extends AstNodeBase {
  readonly type: "TSAsExpression";
  readonly expression: AstNode;
}

export interface TypeSatisfactionExpressionNode extends AstNodeBase {
  readonly type: "TSSatisfiesExpression";
  readonly expression: AstNode;
}

export interface TypeParameterNode extends AstNodeBase {
  readonly type: "TSTypeParameter";
  readonly name: IdentifierNode | string;
}

export interface TsParameterPropertyNode extends AstNodeBase {
  readonly type: "TSParameterProperty";
  readonly parameter: AstNode;
  readonly readonly?: boolean | undefined;
  readonly accessibility?: MemberAccessibility | undefined;
}

export interface TsTypeAnnotationNode extends AstNodeBase {
  readonly type: "TSTypeAnnotation";
  readonly typeAnnotation: AstNode;
}

export interface TsInterfaceBodyNode extends AstNodeBase {
  readonly type: "TSInterfaceBody";
  readonly body: readonly AstNode[];
}

export interface TsInterfaceDeclarationNode extends AstNodeBase {
  readonly type: "TSInterfaceDeclaration";
  readonly id: IdentifierNode;
  readonly body: TsInterfaceBodyNode;
}

export interface TsTypeAliasDeclarationNode extends AstNodeBase {
  readonly type: "TSTypeAliasDeclaration";
  readonly id: IdentifierNode;
  readonly typeAnnotation: AstNode;
}

export interface TsTypeLiteralNode extends AstNodeBase {
  readonly type: "TSTypeLiteral";
  readonly members: readonly AstNode[];
}

export interface TsPropertySignatureNode extends AstNodeBase {
  readonly type: "TSPropertySignature";
  readonly key: AstNode;
  readonly computed?: boolean | undefined;
  readonly readonly?: boolean | undefined;
  readonly optional?: boolean | undefined;
  readonly typeAnnotation?: TsTypeAnnotationNode | undefined;
}

export interface TsIndexSignatureNode extends AstNodeBase {
  readonly type: "TSIndexSignature";
  readonly readonly?: boolean | undefined;
  readonly parameters: readonly AstNode[];
  readonly typeAnnotation?: TsTypeAnnotationNode | undefined;
}

export interface TsMethodSignatureNode extends AstNodeBase {
  readonly type: "TSMethodSignature";
  readonly key: AstNode;
  readonly params: readonly AstNode[];
  readonly computed?: boolean | undefined;
}

export interface TsCallSignatureDeclarationNode extends AstNodeBase {
  readonly type: "TSCallSignatureDeclaration";
  readonly params: readonly AstNode[];
}

export interface TsConstructSignatureDeclarationNode extends AstNodeBase {
  readonly type: "TSConstructSignatureDeclaration";
  readonly params: readonly AstNode[];
}

export interface TsDeclareFunctionNode extends AstNodeBase {
  readonly type: "TSDeclareFunction";
  readonly id?: IdentifierNode | undefined;
  readonly params: readonly AstNode[];
}

export interface TsEmptyBodyFunctionExpressionNode extends AstNodeBase {
  readonly type: "TSEmptyBodyFunctionExpression";
  readonly id?: IdentifierNode | undefined;
  readonly params: readonly AstNode[];
}

export interface TsFunctionTypeNode extends AstNodeBase {
  readonly type: "TSFunctionType";
  readonly params: readonly AstNode[];
}

export interface TsConstructorTypeNode extends AstNodeBase {
  readonly type: "TSConstructorType";
  readonly params: readonly AstNode[];
}

export interface TsAbstractPropertyDefinitionNode extends AstNodeBase {
  readonly type: "TSAbstractPropertyDefinition";
  readonly key: AstNode;
  readonly computed?: boolean | undefined;
  readonly readonly?: boolean | undefined;
  readonly accessibility?: MemberAccessibility | undefined;
}

export interface TsAbstractAccessorPropertyNode extends AstNodeBase {
  readonly type: "TSAbstractAccessorProperty";
  readonly key: AstNode;
  readonly computed?: boolean | undefined;
  readonly readonly?: boolean | undefined;
  readonly accessibility?: MemberAccessibility | undefined;
}

export interface TsAbstractMethodDefinitionNode extends AstNodeBase {
  readonly type: "TSAbstractMethodDefinition";
  readonly key: AstNode;
  readonly value: TsEmptyBodyFunctionExpressionNode;
  readonly kind: "method" | "get" | "set";
  readonly computed?: boolean | undefined;
  readonly accessibility?: MemberAccessibility | undefined;
}

export interface TsTypeOperatorNode extends AstNodeBase {
  readonly type: "TSTypeOperator";
  readonly operator: string;
  readonly typeAnnotation?: AstNode | undefined;
}

export interface TsArrayTypeNode extends AstNodeBase {
  readonly type: "TSArrayType";
  readonly elementType: AstNode;
}

export interface TsTupleTypeNode extends AstNodeBase {
  readonly type: "TSTupleType";
  readonly elementTypes: readonly AstNode[];
}

export interface TsTypeReferenceNode extends AstNodeBase {
  readonly type: "TSTypeReference";
  readonly typeName: AstNode;
}

export interface TsUnionTypeNode extends AstNodeBase {
  readonly type: "TSUnionType";
  readonly types: readonly AstNode[];
}

export interface TsIntersectionTypeNode extends AstNodeBase {
  readonly type: "TSIntersectionType";
  readonly types: readonly AstNode[];
}

export interface TsParenthesizedTypeNode extends AstNodeBase {
  readonly type: "TSParenthesizedType";
  readonly typeAnnotation: AstNode;
}

export interface AwaitExpressionNode extends AstNodeBase {
  readonly type: "AwaitExpression";
  readonly argument: AstNode;
}

export interface NewExpressionNode extends AstNodeBase {
  readonly type: "NewExpression";
  readonly callee: AstNode;
  readonly arguments: readonly AstNode[];
}

export interface TaggedTemplateExpressionNode extends AstNodeBase {
  readonly type: "TaggedTemplateExpression";
  readonly tag: AstNode;
}

export interface UpdateExpressionNode extends AstNodeBase {
  readonly type: "UpdateExpression";
  readonly operator: string;
  readonly argument: AstNode;
}

export interface YieldExpressionNode extends AstNodeBase {
  readonly type: "YieldExpression";
  readonly argument?: AstNode | undefined;
}

export type ImportBindingNode =
  | ImportSpecifierNode
  | ImportDefaultSpecifierNode
  | ImportNamespaceSpecifierNode;

export type NamedDeclarationNode =
  | ClassDeclarationNode
  | ClassExpressionNode
  | TsInterfaceDeclarationNode
  | TsTypeAliasDeclarationNode;

export type FunctionLikeNode =
  | ArrowFunctionExpressionNode
  | TsCallSignatureDeclarationNode
  | TsConstructSignatureDeclarationNode
  | TsConstructorTypeNode
  | TsFunctionTypeNode
  | TsMethodSignatureNode;

export type CallableContractTypeNode =
  | TsCallSignatureDeclarationNode
  | TsConstructSignatureDeclarationNode
  | TsConstructorTypeNode
  | TsFunctionTypeNode
  | TsMethodSignatureNode;

export type NamedFunctionNode =
  | FunctionDeclarationNode
  | FunctionExpressionNode
  | TsDeclareFunctionNode
  | TsEmptyBodyFunctionExpressionNode;

export type MemberLikeNode =
  | AccessorPropertyNode
  | MethodDefinitionNode
  | PropertyDefinitionNode
  | PropertyNode
  | TsAbstractAccessorPropertyNode
  | TsAbstractMethodDefinitionNode
  | TsAbstractPropertyDefinitionNode
  | TsMethodSignatureNode
  | TsPropertySignatureNode;

export type AstNode =
  | AccessorPropertyNode
  | ArrayPatternNode
  | ArrowFunctionExpressionNode
  | AssignmentExpressionNode
  | AssignmentPatternNode
  | AwaitExpressionNode
  | BinaryExpressionNode
  | BlockStatementNode
  | CallExpressionNode
  | CatchClauseNode
  | ChainExpressionNode
  | ClassBodyNode
  | ClassDeclarationNode
  | ClassExpressionNode
  | ConditionalExpressionNode
  | ExportAllDeclarationNode
  | ExportDefaultDeclarationNode
  | ExportNamedDeclarationNode
  | ExportSpecifierNode
  | ExpressionStatementNode
  | FunctionDeclarationNode
  | FunctionExpressionNode
  | IdentifierNode
  | IfStatementNode
  | ImportDeclarationNode
  | ImportDefaultSpecifierNode
  | ImportNamespaceSpecifierNode
  | ImportSpecifierNode
  | LiteralNode
  | MemberExpressionNode
  | MethodDefinitionNode
  | NewExpressionNode
  | ObjectExpressionNode
  | ObjectPatternNode
  | ParenthesizedExpressionNode
  | PrivateIdentifierNode
  | ProgramNode
  | PropertyDefinitionNode
  | PropertyNode
  | RestElementNode
  | ReturnStatementNode
  | SpreadElementNode
  | StaticBlockNode
  | TaggedTemplateExpressionNode
  | TemplateElementNode
  | TemplateLiteralNode
  | ThisExpressionNode
  | TsAbstractAccessorPropertyNode
  | TsAbstractMethodDefinitionNode
  | TsAbstractPropertyDefinitionNode
  | TsArrayTypeNode
  | TsCallSignatureDeclarationNode
  | TsConstructSignatureDeclarationNode
  | TsConstructorTypeNode
  | TsDeclareFunctionNode
  | TsEmptyBodyFunctionExpressionNode
  | TsFunctionTypeNode
  | TsIndexSignatureNode
  | TsInterfaceBodyNode
  | TsInterfaceDeclarationNode
  | TsIntersectionTypeNode
  | TsMethodSignatureNode
  | TsParameterPropertyNode
  | TsParenthesizedTypeNode
  | TsPropertySignatureNode
  | TsTupleTypeNode
  | TsTypeAliasDeclarationNode
  | TsTypeAnnotationNode
  | TsTypeLiteralNode
  | TsTypeOperatorNode
  | TsTypeReferenceNode
  | TsUnionTypeNode
  | TypeAssertionExpressionNode
  | TypeParameterNode
  | TypeSatisfactionExpressionNode
  | UnaryExpressionNode
  | UpdateExpressionNode
  | VariableDeclarationNode
  | VariableDeclaratorNode
  | YieldExpressionNode;

export interface RuleFix {
  readonly range: readonly [number, number];
  readonly text: string;
}

export interface RuleFixer {
  insertTextBeforeRange(range: readonly [number, number], text: string): RuleFix;
}

export interface SourceCode {
  readonly lines: readonly string[];
  getCommentsBefore(node: AstNode): readonly SourceComment[];
}

export interface RuleReportDescriptor {
  readonly node: AstNode;
  readonly message: string;
  readonly fix?: ((fixer: RuleFixer) => RuleFix) | undefined;
}

export interface RuleContext<TOptions extends readonly unknown[] = readonly unknown[]> {
  readonly filename: string;
  readonly options: TOptions;
  readonly sourceCode: SourceCode;
  report(descriptor: RuleReportDescriptor): void;
}

export type RuleVisitors = Readonly<Record<string, ((node: never) => void) | undefined>>;

export interface OxlintRule<TOptions extends readonly unknown[] = readonly unknown[]> {
  readonly meta: {
    readonly type: "problem" | "suggestion" | "layout";
    readonly fixable?: "code" | "whitespace" | undefined;
    readonly docs: {
      readonly description: string;
    };
    readonly schema: readonly Readonly<Record<string, unknown>>[];
  };
  create(context: RuleContext<TOptions>): RuleVisitors;
}
