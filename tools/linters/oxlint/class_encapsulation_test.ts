import { classEncapsulationRule } from "./class_encapsulation.ts";
import { testOxlintRule } from "./test_support.ts";

testOxlintRule("project/class-encapsulation", classEncapsulationRule, {
  valid: [
    {
      name: "allows #private fields and methods with all PropertyDefinitions above constructor() in readonly-first order",
      code: `
        export class OverlayRenderer {
          public readonly id: string;
          readonly #context: CanvasRenderingContext2D;
          readonly #drawTick = (): void => {
            this.#paint();
          };
          #pendingFrameId: number | undefined;
          #dirty = false;

          constructor(id: string, context: CanvasRenderingContext2D) {
            this.id = id;
            this.#context = context;
          }

          public schedule(): void {
            void this.#drawTick;
          }

          #paint(): void {
            this.#pendingFrameId = undefined;
            this.#dirty = false;
            void this.#context;
            void this.#pendingFrameId;
            void this.#dirty;
          }
        }
      `,
    },
    {
      name: "allows private constructor() paired with a static factory method on a stateful class",
      code: `
        export class SessionToken {
          readonly #raw: string;

          private constructor(raw: string) {
            this.#raw = raw;
          }

          public static mint(raw: string): SessionToken {
            return new SessionToken(raw);
          }

          public isMatch(candidate: string): boolean {
            return this.#raw === candidate;
          }
        }
      `,
    },
  ],
  invalid: [
    {
      name: "rejects TypeScript private/protected modifiers (except private constructor) and parameter properties",
      code: `
        class BadModifiers {
          private count = 0;
          protected label = "a";
          constructor(public readonly name: string) {}
          private reset(): void {
            this.count = 0;
            void this.label;
          }
        }
      `,
      errors: [
        { message: /TypeScript 'private' modifier on 'count' is forbidden/u },
        { message: /TypeScript 'protected' modifier on 'label' is forbidden/u },
        { message: /Constructor parameter properties are forbidden/u },
        { message: /TypeScript 'private' modifier on 'reset' is forbidden/u },
      ],
    },
    {
      name: "rejects fields declared below constructor() or methods and readonly fields placed after mutable fields",
      code: `
        class BadOrder {
          #mutableFirst = 0;
          readonly #lateReadonly = 1;

          constructor() {
            void this.#mutableFirst;
            void this.#lateReadonly;
          }

          public tick(): void {}

          readonly #belowMethod = (): void => {};
        }
      `,
      errors: [
        { message: /Readonly field 'lateReadonly' must be declared above mutable class fields/u },
        {
          message:
            /Field 'belowMethod' must be declared at the top of the class body above constructor\(\) and all methods/u,
        },
      ],
    },
    {
      name: "rejects static fields and static {} initialization blocks",
      code: `
        class BadStatics {
          public static readonly VERSION = 1;
          static #secret = 2;
          static {
            void BadStatics.#secret;
          }
        }
      `,
      errors: [
        { message: /Static field 'VERSION' is forbidden/u },
        { message: /Static field 'secret' is forbidden/u },
        { message: /Class static \{\} initialization blocks are forbidden/u },
      ],
    },
    {
      name: "rejects multi-statement arrow-function fields and function-expression fields above constructor()",
      code: `
        class HeavyCallbacks {
          readonly #multiLine = (): void => {
            const step = 1;
            this.#run(step);
          };
          readonly #fnExpr = function (): void {};

          constructor() {
            void this.#multiLine;
            void this.#fnExpr;
          }

          #run(_step: number): void {}
        }
      `,
      errors: [
        {
          message:
            /Function-valued field 'multiLine' must be a single-statement forwarder to a class method/u,
        },
        {
          message:
            /Function-valued field 'fnExpr' must be a single-statement forwarder to a class method/u,
        },
      ],
    },
  ],
});
