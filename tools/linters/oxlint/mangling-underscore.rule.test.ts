import { manglingUnderscoreRule } from "./mangling-underscore.rule.ts";
import { testOxlintRule } from "./test.utils.ts";

testOxlintRule("project/mangling-underscore", manglingUnderscoreRule, {
  valid: [
    {
      name: "allows underscore-suffixed class fields, methods, accessors, and parameter properties",
      code: `
        class Renderer {
          private state_ = 0;
          public handleEvent_ = () => {};
          constructor(private readonly worker_: Worker, private count_ = 1) {}
          public get value_(): number { return this.state_; }
          public update_(): void {}
        }
      `,
    },
    {
      name: "allows underscore-suffixed interface, type literal, static computed, and private identifier members in require mode",
      code: `
        interface ClientState {
          buffer_: Uint32Array;
          ["slot_"]: number;
          reset_(): void;
        }
        type OverlaySnapshot = {
          ready_: boolean;
        };
        class Counter {
          #count_ = 0;
          public read_(): number { return this.#count_; }
        }
      `,
    },
    {
      name: "ignores symbol computed keys and non-identifier quoted keys",
      code: `
        const KEY = Symbol("k");
        interface ConfigMap {
          [KEY]: number;
          "/api": string;
        }
      `,
    },
    {
      name: "allows readonly unmangled type contracts in forbid mode (*api.ts)",
      options: ["forbid"],
      code: `
        export interface RenderSettings {
          readonly type: string;
          readonly maxIterations: number;
        }
        export type WireUnion = { readonly kind: string } | RenderSettings;
      `,
    },
  ],
  invalid: [
    {
      name: "rejects class property, method, and parameter property without trailing underscore in require mode",
      code: "class Panel { private count = 0; constructor(private readonly worker: Worker) {} private refresh(): void {} }",
      errors: [
        { message: /Member 'count' must end with a trailing underscore/u },
        { message: /Member 'worker' must end with a trailing underscore/u },
        { message: /Member 'refresh' must end with a trailing underscore/u },
      ],
    },
    {
      name: "rejects interface, type literal, static computed, and private identifier members without trailing underscore",
      code: 'interface InternalState { ready: boolean; ["slot"]: number; } type Box = { [`size`]: number; }; class Counter { #count = 0; }',
      errors: [
        { message: /Member 'ready' must end with a trailing underscore/u },
        { message: /Member 'slot' must end with a trailing underscore/u },
        { message: /Member 'size' must end with a trailing underscore/u },
        { message: /Member 'count' must end with a trailing underscore/u },
      ],
    },
    {
      name: "rejects underscore suffixes, mutable properties, and runtime declarations in forbid mode (api.ts)",
      options: ["forbid"],
      code: `
        export interface WirePayload {
          readonly threadCount_: number;
          mutableCount: number;
          readonly ["badKey_"]: string;
        }
        export const WIRE_VERSION = 1;
        export class WireHelper {}
        export function buildWire(): void {}
      `,
      errors: [
        { message: /API member 'threadCount_' must not end with a trailing underscore/u },
        { message: /API property 'mutableCount' must be marked 'readonly'/u },
        { message: /API member 'badKey_' must not end with a trailing underscore/u },
        { message: /Runtime declarations are forbidden in API contract files/u },
        { message: /Runtime declarations are forbidden in API contract files/u },
        { message: /Runtime declarations are forbidden in API contract files/u },
      ],
    },
  ],
});
