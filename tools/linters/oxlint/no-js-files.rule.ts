import { type AstNode, type OxlintRule } from "./ast.types.ts";

const ALLOWED_TYPESCRIPT_FILE_PATTERN = /\.(?:ts|mts|cts)$/iu;

export const noJavaScriptFilesRule: OxlintRule = {
  meta: {
    type: "problem",
    docs: {
      description: "Forbid JavaScript and JSX/TSX files so all code in the repository is strict TypeScript.",
    },
    schema: [],
  },
  create(context) {
    return {
      Program(node: AstNode): void {
        if (!ALLOWED_TYPESCRIPT_FILE_PATTERN.test(context.filename)) {
          context.report({
            node,
            message: `File '${context.filename}' is forbidden; only TypeScript (.ts, .mts, .cts) files are allowed.`,
          });
        }
      },
    };
  },
};
