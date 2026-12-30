import assert from "node:assert/strict";

import { type ConsoleMessage, type Page, type Request, type Response } from "playwright-core";

export interface PageTelemetry {
  readonly assertZeroIssues: (label: string) => Promise<void>;
}

interface SecurityPolicyViolationRecord {
  readonly violatedDirective: string;
  readonly blockedUri: string;
}

const CSP_STORAGE_KEY = "__e2eCspViolations";

export async function attachPageTelemetry(page: Page): Promise<PageTelemetry> {
  const consoleErrors: string[] = [];
  const pageErrors: string[] = [];
  const httpErrors: string[] = [];
  const failedRequests: string[] = [];

  await page.addInitScript((storageKey: string) => {
    const violations: SecurityPolicyViolationRecord[] = [];
    Object.defineProperty(globalThis, storageKey, {
      value: violations,
      configurable: true,
    });
    globalThis.addEventListener("securitypolicyviolation", event => {
      violations.push({
        violatedDirective: event.violatedDirective,
        blockedUri: event.blockedURI,
      });
    });
  }, CSP_STORAGE_KEY);

  page.on("console", (message: ConsoleMessage) => {
    if (message.type() === "error") {
      consoleErrors.push(message.text());
    }
  });

  page.on("pageerror", (error: Error) => {
    pageErrors.push(error.stack ?? error.message);
  });

  page.on("response", (response: Response) => {
    if (response.status() >= 400) {
      httpErrors.push(`${response.status().toString()} ${response.url()}`);
    }
  });

  page.on("requestfailed", (request: Request) => {
    const failure = request.failure()?.errorText ?? "unknown failure";
    // Ignore benign ERR_ABORTED cancellations triggered when coi_bootstrap reloads after SW activation.
    if (failure === "net::ERR_ABORTED") {
      return;
    }
    failedRequests.push(`${request.url()} (${failure})`);
  });

  return {
    assertZeroIssues: async (label: string): Promise<void> => {
      const cspViolations = await readCspViolations(page);
      assert.deepEqual(consoleErrors, [], `${label}: unexpected console.error messages`);
      assert.deepEqual(pageErrors, [], `${label}: unexpected uncaught pageerror exceptions`);
      assert.deepEqual(httpErrors, [], `${label}: unexpected HTTP >= 400 responses`);
      assert.deepEqual(failedRequests, [], `${label}: unexpected failed network requests`);
      assert.deepEqual(
        cspViolations,
        [],
        `${label}: unexpected Content-Security-Policy violations`,
      );
    },
  };
}

async function readCspViolations(page: Page): Promise<readonly SecurityPolicyViolationRecord[]> {
  return page.evaluate((storageKey: string): readonly SecurityPolicyViolationRecord[] => {
    const hostRecord = globalThis as Record<string, unknown>;
    const raw = hostRecord[storageKey];
    if (!Array.isArray(raw)) {
      return [];
    }
    return raw as readonly SecurityPolicyViolationRecord[];
  }, CSP_STORAGE_KEY);
}
