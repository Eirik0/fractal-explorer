import { type AstNode, type OxlintRule } from "./ast.types.ts";

const ALLOWED_TYPESCRIPT_FILE_PATTERN = /\.ts$/iu;

export const noJavaScriptFilesRule: OxlintRule = {
  meta: {
    type: "problem",
    docs: {
      description:
        "Forbid JavaScript, JSX/TSX, and .mts/.cts files so all code in the repository uses .ts.",
    },
    schema: [],
  },
  create(context) {
    return {
      Program(node: AstNode): void {
        if (!ALLOWED_TYPESCRIPT_FILE_PATTERN.test(context.filename)) {
          context.report({
            node,
            message: `File '${context.filename}' is forbidden; only TypeScript (.ts) files are allowed.`,
          });
        }
      },
    };
  },
};
