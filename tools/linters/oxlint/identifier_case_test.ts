import { identifierCaseRule } from "./identifier_case.ts";
import { testOxlintRule } from "./test_support.ts";

testOxlintRule("project/identifier-case", identifierCaseRule, {
  valid: [
    {
      name: "allows strict PascalCase classes, interfaces, type aliases, axis/2D tokens, and single-word or T-prefixed type parameters",
      code: `
        interface PaletteEntry<TValue, Type, Target, K> {
          readonly value: TValue;
          readonly kind: Type;
          readonly target: Target;
          readonly key: K;
        }
        type ColorRecord = { readonly r: number; readonly g: number; readonly b: number };
        class XAxis {}
        class YAxis {}
        class Canvas2DContext {}
        function create2DContext(): void {}
        class ViewportController<TItem> {}
      `,
    },
    {
      name: "allows UPPER_CASE top-level primitive, bitwise, binary, Math, and as-const constants",
      code: `
        const MAX_STEPS = 256;
        const MASK_BITS = ~0xff;
        const FULL_CIRCLE = Math.PI * 2;
        const KIND = "0" as const;
        const DEFAULT_CX = -0.8;
        const LABEL = "Mandelbrot";
        export const ENABLED = true;
        const INITIAL_STOPS = [1, 2, 3];
        const sendResize = (): void => {};
        const formatValue = ((x: number): string => String(x)) satisfies (x: number) => string;
      `,
    },
    {
      name: "allows strictCamelCase functions, bare '_' discards, catch bindings, variables, and parameters with optional leading underscore",
      code: `
        const ignoreFirst = (_: number): number => 0;
        function computeDelta(mouseX: number, _unusedEvent: Event): number {
          const nextRow1 = mouseX + 1 + ignoreFirst(0);
          const [_, secondValue] = [1, 2];
          try {
            return nextRow1 + secondValue;
          } catch (_ignoredError) {
            return 0;
          }
        }
      `,
    },
    {
      name: "allows strictCamelCase members, #private identifiers, quoted external object keys, and allowObjectPropertyKeys",
      options: [{ allowObjectPropertyKeys: true }],
      code: `
        const terserCompress = { drop_console: true, pure_funcs: ["assert"] };
        void terserCompress;
      `,
    },
    {
      name: "allows strictCamelCase public and #private class members and static factory methods",
      code: `
        class Swatch {
          #bgColor = "#000000";
          public static fromHex(): Swatch { return new Swatch(); }
          public updateSwatch(): void {
            void this.#bgColor;
          }
        }
        const proxy = { "/ws": "ws://127.0.0.1:3000", "content_type": "application/json", changeOrigin: true };
      `,
    },
    {
      name: "allows ESTree and TypeScript AST-visitor map keys returned from create() when allowEstreeVisitors is enabled",
      options: [{ allowEstreeVisitors: true }],
      code: `
        const rule = {
          create(_context: unknown) {
            const visit = (): void => {};
            return {
              Program(): void {},
              CallExpression: visit,
              TSInterfaceDeclaration: visit,
              JSXElement: visit,
            };
          },
        };
        const arrowRule = {
          create: () => ({ TSEnumDeclaration(): void {} }),
        };
        const branchedRule = {
          create(flag: boolean) {
            if (flag) {
              return { CallExpression(): void {} };
            }
            return flag ? { Program(): void {} } : { TSPropertySignature(): void {} };
          },
        };
      `,
    },
  ],
  invalid: [
    {
      name: "rejects non-PascalCase or acronym-heavy class, interface, and type parameter names",
      code: "class render_client {} interface badInterface {} class ASTNode<HTMLItem, TBadURL> {} class XMLParser {} class UIElement {}",
      errors: [
        { message: /Type or class 'render_client' must use strict PascalCase/u },
        { message: /Type or class 'badInterface' must use strict PascalCase/u },
        { message: /Type or class 'ASTNode' must use strict PascalCase/u },
        { message: /Type parameter 'HTMLItem' must use strict PascalCase/u },
        { message: /Type parameter 'TBadURL' must use strict PascalCase/u },
        { message: /Type or class 'XMLParser' must use strict PascalCase/u },
        { message: /Type or class 'UIElement' must use strict PascalCase/u },
      ],
    },
    {
      name: "rejects non-UPPER_CASE top-level primitive, bitwise, binary, Math, and const-asserted constants",
      code: "const defaultSteps = 256; const maskBits = ~0xff; const fullTurn = Math.PI * 2; const tag = '0' as const;",
      errors: [
        { message: /Top-level primitive constant 'defaultSteps' must use UPPER_CASE/u },
        { message: /Top-level primitive constant 'maskBits' must use UPPER_CASE/u },
        { message: /Top-level primitive constant 'fullTurn' must use UPPER_CASE/u },
        { message: /Top-level primitive constant 'tag' must use UPPER_CASE/u },
      ],
    },
    {
      name: "rejects UPPER_CASE top-level arrow and function-expression constants (including type-wrapped initializers)",
      code: `
        const SEND_RESIZE = (): void => {};
        export const HANDLE_TICK = (function (): void {}) as () => void;
        const PARSE_ITEM = ((value: string): string => value) satisfies (value: string) => string;
      `,
      errors: [
        { message: /Top-level function constant 'SEND_RESIZE' must use strictCamelCase/u },
        { message: /Top-level function constant 'HANDLE_TICK' must use strictCamelCase/u },
        { message: /Top-level function constant 'PARSE_ITEM' must use strictCamelCase/u },
      ],
    },
    {
      name: "rejects consecutive uppercase acronyms in functions, function expressions, parameters, and catch clauses",
      code: `
        function parseHTML(targetURL: string): void {
          const formatJSON = function serializeXML(): void {};
          try {
            const httpURL = targetURL;
            void formatJSON;
            void httpURL;
          } catch (HTTP_ERR) {
            void HTTP_ERR;
          }
        }
      `,
      errors: [
        { message: /Function 'parseHTML' must use strictCamelCase/u },
        { message: /Parameter 'targetURL' must use strictCamelCase/u },
        { message: /Variable 'formatJSON' must use strictCamelCase/u },
        { message: /Function 'serializeXML' must use strictCamelCase/u },
        { message: /Variable 'httpURL' must use strictCamelCase/u },
        { message: /Parameter 'HTTP_ERR' must use strictCamelCase/u },
      ],
    },
    {
      name: "rejects trailing underscore suffixes and snake_case on public and #private members",
      code: "class Swatch { #bad_name = 1; #legacy_ = 2; public reset_(): void {} }",
      errors: [
        { message: /Member 'bad_name' must use strictCamelCase/u },
        { message: /Member 'legacy_' must use strictCamelCase/u },
        { message: /Member 'reset_' must use strictCamelCase/u },
      ],
    },
    {
      name: "rejects snake_case and PascalCase object literal properties",
      code: "const options = { drop_console: true }; const visitors = { CallExpression(): void {} };",
      errors: [
        { message: /Member 'drop_console' must use strictCamelCase/u },
        { message: /Member 'CallExpression' must use strictCamelCase/u },
      ],
    },
    {
      name: "rejects PascalCase keys inside create() when allowEstreeVisitors is disabled (default)",
      code: "const factory = { create() { return { CallExpression(): void {} }; } };",
      errors: [{ message: /Member 'CallExpression' must use strictCamelCase/u }],
    },
    {
      name: "still rejects non-ESTree snake_case and acronym keys inside create() visitor maps",
      options: [{ allowEstreeVisitors: true }],
      code: "const rule = { create() { return { bad_key(): void {}, HTTPClient(): void {}, TSBadACRONYM(): void {} }; } };",
      errors: [
        { message: /Member 'bad_key' must use strictCamelCase/u },
        { message: /Member 'HTTPClient' must use strictCamelCase/u },
        { message: /Member 'TSBadACRONYM' must use strictCamelCase/u },
      ],
    },
  ],
});
