import { type Page } from "playwright-core";

export const DEFAULT_WAIT_TIMEOUT_MS = 20_000;

export async function waitForExplorerBootAndSettle(
  page: Page,
  timeoutMs: number = DEFAULT_WAIT_TIMEOUT_MS,
): Promise<void> {
  await page.waitForFunction(
    () => {
      const presetsPanel = document.querySelector("#presets-panel");
      const diagnosticsPanel = document.querySelector("#diagnostics-panel");
      const meter = document.querySelector(".status-bar-meter");
      if (!presetsPanel || !diagnosticsPanel || !meter) {
        return false;
      }
      const valueText = meter.getAttribute("aria-valuetext") ?? "";
      return valueText.startsWith("Ready") && meter.classList.contains("auto-hidden");
    },
    undefined,
    { timeout: timeoutMs },
  );
}

export async function waitForExplorerMounted(
  page: Page,
  timeoutMs: number = DEFAULT_WAIT_TIMEOUT_MS,
): Promise<void> {
  await page.waitForFunction(
    () =>
      Boolean(document.querySelector("#presets-panel"))
      && Boolean(document.querySelector("#diagnostics-panel")),
    undefined,
    { timeout: timeoutMs },
  );
}

export async function waitForDiagnosticsFieldAndSettle(
  page: Page,
  options: {
    readonly fieldSelector: string;
    readonly predicate: "changed" | "equals";
    readonly expectedValue: string;
    readonly timeoutMs?: number | undefined;
  },
): Promise<string> {
  const timeoutMs = options.timeoutMs ?? DEFAULT_WAIT_TIMEOUT_MS;
  await page.waitForFunction(
    ({
      fieldSelector,
      predicate,
      expectedValue,
    }: {
      readonly fieldSelector: string;
      readonly predicate: "changed" | "equals";
      readonly expectedValue: string;
    }) => {
      const field = document.querySelector(fieldSelector);
      const meter = document.querySelector(".status-bar-meter");
      if (!field || !meter) {
        return false;
      }
      const fieldText = field.textContent.trim();
      const matched =
        predicate === "equals"
          ? fieldText === expectedValue
          : fieldText.length > 0 && fieldText !== "\u2014" && fieldText !== expectedValue;
      const valueText = meter.getAttribute("aria-valuetext") ?? "";
      return matched && valueText.startsWith("Ready") && meter.classList.contains("auto-hidden");
    },
    {
      fieldSelector: options.fieldSelector,
      predicate: options.predicate,
      expectedValue: options.expectedValue,
    },
    { timeout: timeoutMs },
  );
  const text = (await page.locator(options.fieldSelector).textContent()) ?? "";
  return text.trim();
}

export async function waitForCrossOriginIsolationReady(
  page: Page,
  timeoutMs: number = DEFAULT_WAIT_TIMEOUT_MS,
): Promise<void> {
  await page.waitForFunction(
    () =>
      globalThis.crossOriginIsolated
      && typeof SharedArrayBuffer === "function"
      && Boolean(navigator.serviceWorker.controller),
    undefined,
    { timeout: timeoutMs },
  );
}

export async function waitForAllImagesInContainerLoaded(
  page: Page,
  containerSelector: string,
  expectedMinimumCount: number,
  timeoutMs: number = DEFAULT_WAIT_TIMEOUT_MS,
): Promise<number> {
  // Step scroll across animation frames so lazy-loaded thumbnails intersect the paint viewport and
  // initiate their network fetches before asserting naturalWidth > 0.
  await page.evaluate(
    (selector: string) =>
      new Promise<void>(resolvePromise => {
        const container = document.querySelector<HTMLElement>(selector);
        if (!container) {
          resolvePromise();
          return;
        }
        const maxScroll = Math.max(0, container.scrollHeight - container.clientHeight);
        const viewportSpan = Math.max(1, container.clientHeight);
        const steps = maxScroll > 0 ? Math.max(4, Math.ceil(maxScroll / viewportSpan)) : 0;

        const scrollStep = (step: number): void => {
          container.scrollTop = steps === 0 ? 0 : Math.round((maxScroll * step) / steps);
          globalThis.requestAnimationFrame(() => {
            if (step < steps) {
              scrollStep(step + 1);
            } else {
              container.scrollTop = 0;
              globalThis.requestAnimationFrame(() => {
                resolvePromise();
              });
            }
          });
        };

        scrollStep(0);
      }),
    containerSelector,
  );

  await page.waitForFunction(
    ({ selector, minCount }: { readonly selector: string; readonly minCount: number }) => {
      const container = document.querySelector(selector);
      if (!container) {
        return false;
      }
      const images = [...container.querySelectorAll("img")];
      return (
        images.length >= minCount
        && images.every(
          image => image.complete && image.naturalWidth > 0 && image.naturalHeight > 0,
        )
      );
    },
    { selector: containerSelector, minCount: expectedMinimumCount },
    { timeout: timeoutMs },
  );

  return page.locator(`${containerSelector} img`).count();
}
