import { existsSync } from "node:fs";
import process from "node:process";

import { type Browser, type LaunchOptions, type Page, chromium } from "playwright-core";

const CHROMIUM_ARGS: readonly string[] = ["--disable-dev-shm-usage"];

export async function launchHeadlessBrowser(): Promise<Browser> {
  const overridePath = process.env["E2E_BROWSER_EXECUTABLE"]?.trim();
  if (overridePath) {
    return chromium.launch(buildLaunchOptions({ executablePath: overridePath }));
  }

  const managed = inspectManagedChromium();
  if (managed.executablePath) {
    return chromium.launch(buildLaunchOptions({ executablePath: managed.executablePath }));
  }
  if (requiresManagedChromium()) {
    throw new Error(
      `Expected pinned Playwright Chromium binary when CI or PLAYWRIGHT_BROWSERS_PATH is set (${managed.diagnostic}). Run 'npx playwright-core install chromium' or verify PLAYWRIGHT_BROWSERS_PATH.`,
    );
  }

  try {
    return await chromium.launch(buildLaunchOptions({ channel: "chrome" }));
  } catch (chromeError: unknown) {
    try {
      return await chromium.launch(buildLaunchOptions({ channel: "msedge" }));
    } catch (edgeError: unknown) {
      const chromeDetail = chromeError instanceof Error ? chromeError.message : String(chromeError);
      const edgeDetail = edgeError instanceof Error ? edgeError.message : String(edgeError);
      throw new Error(
        `Unable to launch headless Chromium (chrome: ${chromeDetail}; msedge: ${edgeDetail}; set E2E_BROWSER_EXECUTABLE to override)`,
        { cause: edgeError },
      );
    }
  }
}

export async function blockServiceWorkerRegistration(page: Page): Promise<void> {
  await page.addInitScript(() => {
    // Mirror private/restricted browser contexts where register() rejects with SecurityError
    // (Playwright's built-in serviceWorkers: "block" resolves undefined instead of rejecting).
    if (typeof ServiceWorkerContainer !== "undefined") {
      ServiceWorkerContainer.prototype.register = (): Promise<ServiceWorkerRegistration> =>
        Promise.reject(new DOMException("Service Worker registration blocked", "SecurityError"));
    }
  });
}

function buildLaunchOptions(
  target: Pick<LaunchOptions, "channel" | "executablePath">,
): LaunchOptions {
  return {
    headless: true,
    args: [...CHROMIUM_ARGS],
    ...target,
  };
}

function requiresManagedChromium(): boolean {
  const rawCi = process.env["CI"]?.trim().toLowerCase() ?? "";
  const isCi = rawCi === "1" || rawCi === "true" || rawCi === "yes";
  const browsersPath = process.env["PLAYWRIGHT_BROWSERS_PATH"]?.trim() ?? "";
  return isCi || browsersPath.length > 0;
}

function inspectManagedChromium(): {
  readonly executablePath: string | undefined;
  readonly diagnostic: string;
} {
  try {
    const candidate = chromium.executablePath();
    if (candidate && existsSync(candidate)) {
      return { executablePath: candidate, diagnostic: candidate };
    }
    return {
      executablePath: undefined,
      diagnostic: candidate ? `missing at '${candidate}'` : "empty executablePath()",
    };
  } catch (error: unknown) {
    const detail = error instanceof Error ? error.message : String(error);
    return { executablePath: undefined, diagnostic: detail };
  }
}
