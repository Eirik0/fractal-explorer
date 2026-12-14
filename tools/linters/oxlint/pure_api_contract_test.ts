import { pureApiContractRule } from "./pure_api_contract.ts";
import { testOxlintRule } from "./test_support.ts";

testOxlintRule("project/pure-api-contract", pureApiContractRule, {
  valid: [
    {
      name: "allows type-only imports (top-level and inline), deep-readonly interfaces/types, and exported primitive constants in contract mode",
      options: ["contract"],
      code: `
        import type { BaseHeader } from "./base_api.ts";
        import { type ClientMessage, type ColorStep } from "../protocol_api.ts";

        export const WORKER_INIT = 0;
        export const NEGATIVE_OFFSET = -1;

        export interface Envelope {
          readonly header: BaseHeader;
          readonly payload: ClientMessage;
          readonly palette: readonly ColorStep[];
          readonly bounds: readonly [number, number];
          readonly [key: string]: unknown;
        }

        export type EnvelopeList = readonly Envelope[];
        export type { ClientMessage };
      `,
    },
    {
      name: "allows explicitly typed variables, satisfies expressions, and typed helper calls in consumer mode",
      options: ["consumer"],
      code: `
        const message: WorkerMessage = { type: 0 };
        worker.postMessage(message);
        worker.postMessage({ type: 0 } satisfies WorkerMessage);
        postClientMessage(worker, { type: "7" });
        JSON.stringify(message);
        structuredClone(message);
      `,
    },
  ],
  invalid: [
    {
      name: "rejects side-effect/value imports, runtime declarations, mutable properties, mutable arrays/collections, and trailing underscores in contract mode",
      options: ["contract"],
      code: `
        import "./side_effect.ts";
        import { runtimeHelper } from "./helper.ts";

        const INTERNAL = 1;
        export const MUTABLE_LIST = [1, 2, 3];
        export function buildMessage(): void {}

        export interface BadContract {
          mutableCount: number;
          readonly legacy_: string;
          readonly items: number[];
          readonly pair: [number, number];
          readonly lookup: Map<string, number>;
          [index: number]: string;
          send(): void;
          readonly callback: (msg: string) => void;
          (msg: string): void;
          new (): BadContract;
        }

        export type SendFn = () => void;
        export type CtorFn = new () => BadContract;
      `,
      errors: [
        { message: /Pure \*_api\.ts contracts may contain only type-only imports/u },
        { message: /Pure \*_api\.ts contracts may contain only type-only imports/u },
        { message: /Pure \*_api\.ts contracts may contain only type-only imports/u },
        { message: /Pure \*_api\.ts contracts may contain only type-only imports/u },
        { message: /Pure \*_api\.ts contracts may contain only type-only imports/u },
        { message: /API property 'mutableCount' must be marked 'readonly'/u },
        { message: /API property 'legacy_' must not end with a trailing underscore/u },
        { message: /API array types must be marked 'readonly'/u },
        { message: /API tuple types must be marked 'readonly'/u },
        { message: /Mutable 'Map' collection type is forbidden/u },
        { message: /API index signature must be marked 'readonly'/u },
        {
          message:
            /Callable and constructable type signatures are forbidden in pure data \*_api\.ts contracts/u,
        },
        {
          message:
            /Callable and constructable type signatures are forbidden in pure data \*_api\.ts contracts/u,
        },
        {
          message:
            /Callable and constructable type signatures are forbidden in pure data \*_api\.ts contracts/u,
        },
        {
          message:
            /Callable and constructable type signatures are forbidden in pure data \*_api\.ts contracts/u,
        },
        {
          message:
            /Callable and constructable type signatures are forbidden in pure data \*_api\.ts contracts/u,
        },
        {
          message:
            /Callable and constructable type signatures are forbidden in pure data \*_api\.ts contracts/u,
        },
      ],
    },
    {
      name: "rejects inline untyped object literals passed directly to postMessage, JSON.stringify, and structuredClone in consumer mode",
      options: ["consumer"],
      code: `
        worker.postMessage({ type: 0 });
        worker?.postMessage({ type: 0 });
        JSON.stringify({ x: 1 });
        globalThis.JSON.stringify({ y: 2 });
        structuredClone({ z: 3 });
      `,
      errors: [
        {
          message:
            /Inline object literal passed to 'postMessage' bypasses \*_api\.ts contract checks/u,
        },
        {
          message:
            /Inline object literal passed to 'postMessage' bypasses \*_api\.ts contract checks/u,
        },
        {
          message:
            /Inline object literal passed to 'JSON\.stringify' bypasses \*_api\.ts contract checks/u,
        },
        {
          message:
            /Inline object literal passed to 'JSON\.stringify' bypasses \*_api\.ts contract checks/u,
        },
        {
          message:
            /Inline object literal passed to 'structuredClone' bypasses \*_api\.ts contract checks/u,
        },
      ],
    },
  ],
});
