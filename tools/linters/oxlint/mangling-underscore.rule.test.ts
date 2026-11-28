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
      name: "allows underscore-suffixed interface, type literal, and private identifier members in require mode",
      code: `
        interface ClientState {
          buffer_: Uint32Array;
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
      name: "ignores computed keys and quoted non-identifier keys",
      code: `
        const KEY = Symbol("k");
        interface ConfigMap {
          [KEY]: number;
          "/api": string;
        }
      `,
    },
    {
      name: "allows unmangled members in forbid mode (*api.ts)",
      options: ["forbid"],
      code: `
        export interface RenderSettings {
          type: string;
          maxIterations: number;
        }
      `,
    },
  ],
  invalid: [
    {
      name: "rejects class property without trailing underscore in require mode",
      code: "class Panel { private count = 0; }",
      errors: [{ message: /Member 'count' must end with a trailing underscore/u }],
    },
    {
      name: "rejects constructor parameter property without trailing underscore in require mode",
      code: "class Panel { constructor(private readonly worker: Worker) {} }",
      errors: [{ message: /Member 'worker' must end with a trailing underscore/u }],
    },
    {
      name: "rejects class method without trailing underscore in require mode",
      code: "class Panel { private refresh(): void {} }",
      errors: [{ message: /Member 'refresh' must end with a trailing underscore/u }],
    },
    {
      name: "rejects interface, type literal, and private identifier members without trailing underscore in require mode",
      code: "interface InternalState { ready: boolean; } type Box = { size: number; }; class Counter { #count = 0; }",
      errors: [
        { message: /Member 'ready' must end with a trailing underscore/u },
        { message: /Member 'size' must end with a trailing underscore/u },
        { message: /Member 'count' must end with a trailing underscore/u },
      ],
    },
    {
      name: "rejects underscore-suffixed interface and accessor members in forbid mode (api.ts)",
      options: ["forbid"],
      code: "export interface WirePayload { threadCount_: number; } class DTO { public get value_(): number { return 1; } }",
      errors: [
        { message: /API member 'threadCount_' must not end with a trailing underscore/u },
        { message: /API member 'value_' must not end with a trailing underscore/u },
      ],
    },
  ],
});
