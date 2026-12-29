import { type ChildProcess, spawn } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { type IncomingMessage, type Server, type ServerResponse, createServer } from "node:http";
import { extname, resolve, sep } from "node:path";
import process from "node:process";

const REPO_ROOT = resolve(import.meta.dirname, "../../../..");
const SERVER_START_TIMEOUT_MS = 10_000;
const PROCESS_EXIT_TIMEOUT_MS = 5_000;
const LAUNCH_URL_PATTERN = /Listening on (http:\/\/127\.0\.0\.1:\d+\/launch\?token=[0-9a-f]{64})/u;

const MIME_TYPES: ReadonlyMap<string, string> = new Map([
  [".css", "text/css; charset=utf-8"],
  [".html", "text/html; charset=utf-8"],
  [".ico", "image/x-icon"],
  [".js", "text/javascript; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".png", "image/png"],
  [".svg", "image/svg+xml"],
  [".wasm", "application/wasm"],
  [".webmanifest", "application/manifest+json"],
  [".woff2", "font/woff2"],
]);

export interface RunningFractalServer {
  readonly launchUrl: string;
  readonly origin: string;
  readonly stop: () => Promise<void>;
}

export interface RunningStaticWebServer {
  readonly origin: string;
  readonly url: string;
  readonly stop: () => Promise<void>;
}

export async function startFractalServer(): Promise<RunningFractalServer> {
  const executablePath = resolveServerBinaryPath();
  const child = spawn(executablePath, ["--port", "0", "--no-open"], {
    cwd: REPO_ROOT,
    stdio: ["ignore", "pipe", "pipe"],
  });

  try {
    const launchUrl = await waitForLaunchUrl(child, SERVER_START_TIMEOUT_MS);
    const origin = new URL(launchUrl).origin;
    return {
      launchUrl,
      origin,
      stop: (): Promise<void> => stopChildProcess(child),
    };
  } catch (error: unknown) {
    await stopChildProcess(child);
    throw error;
  }
}

export async function startStaticWebServer(): Promise<RunningStaticWebServer> {
  const bundleRoot = resolveWebDistDirectory();
  assertWebBundleHasWasm(bundleRoot);

  const server = createServer((request, response) => {
    serveStaticFile(bundleRoot, request, response);
  });

  const port = await listenLoopback(server);
  const origin = `http://127.0.0.1:${port.toString()}`;
  return {
    origin,
    url: `${origin}/`,
    stop: (): Promise<void> => closeHttpServer(server),
  };
}

function resolveServerBinaryPath(): string {
  const overridePath = process.env["E2E_SERVER_BIN"]?.trim();
  if (overridePath) {
    if (!existsSync(overridePath)) {
      throw new Error(`E2E_SERVER_BIN does not exist: ${overridePath}`);
    }
    return overridePath;
  }
  const executableName = process.platform === "win32" ? "fractal_explorer.exe" : "fractal_explorer";
  const releasePath = resolve(REPO_ROOT, "target", "release", executableName);
  if (!existsSync(releasePath)) {
    throw new Error(
      `Missing embedded release server binary at ${releasePath}. Run 'just check-deep-browser' or build fractal_server with --release --features embed-assets.`,
    );
  }
  return releasePath;
}

function resolveWebDistDirectory(): string {
  const overrideDirectory = process.env["E2E_WEB_DIST_DIR"]?.trim();
  const directory = overrideDirectory
    ? resolve(REPO_ROOT, overrideDirectory)
    : resolve(REPO_ROOT, "target", "e2e-web-dist");
  if (!existsSync(resolve(directory, "index.html"))) {
    throw new Error(
      `Missing built Wasm web bundle at ${directory}. Run 'just check-deep-browser' to build target/e2e-web-dist.`,
    );
  }
  return directory;
}

function assertWebBundleHasWasm(bundleRoot: string): void {
  const assetsDirectory = resolve(bundleRoot, "assets");
  if (!existsSync(assetsDirectory) || !existsSync(resolve(bundleRoot, "sw.js"))) {
    throw new Error(`Web bundle at ${bundleRoot} is missing sw.js or assets/ directory`);
  }
  const files = readdirSync(assetsDirectory);
  const hasThreaded = files.some(
    name => name.startsWith("fractal_wasm_threaded-") && name.endsWith(".wasm"),
  );
  const hasSingle = files.some(
    name => name.startsWith("fractal_wasm_single-") && name.endsWith(".wasm"),
  );
  if (!hasThreaded || !hasSingle) {
    throw new Error(
      `Web bundle at ${bundleRoot} must contain both threaded and single-threaded .wasm assets`,
    );
  }
}

function waitForLaunchUrl(child: ChildProcess, timeoutMs: number): Promise<string> {
  return new Promise((resolvePromise, rejectPromise) => {
    let stdoutText = "";
    let stderrText = "";
    let settled = false;

    const finish = (outcome: { readonly url?: string; readonly error?: Error }): void => {
      if (settled) return;
      settled = true;
      globalThis.clearTimeout(timer);
      child.stdout?.removeListener("data", onStdout);
      child.stderr?.removeListener("data", onStderr);
      child.removeListener("exit", onExit);
      child.removeListener("error", onError);
      if (outcome.url) {
        resolvePromise(outcome.url);
      } else {
        rejectPromise(outcome.error ?? new Error("Server failed to start"));
      }
    };

    const onStdout = (chunk: Buffer): void => {
      stdoutText += chunk.toString("utf8");
      const match = LAUNCH_URL_PATTERN.exec(stdoutText);
      if (match?.[1]) {
        finish({ url: match[1] });
      }
    };

    const onStderr = (chunk: Buffer): void => {
      stderrText += chunk.toString("utf8");
    };

    const onExit = (code: ChildProcess["exitCode"], signal: ChildProcess["signalCode"]): void => {
      finish({
        error: new Error(
          `fractal_explorer exited before printing launch URL (code=${String(code)}, signal=${String(signal)}): ${stderrText.trim()}`,
        ),
      });
    };

    const onError = (error: Error): void => {
      finish({ error });
    };

    const timer = globalThis.setTimeout(() => {
      finish({
        error: new Error(
          `Timed out waiting for fractal_explorer launch URL after ${timeoutMs.toString()} ms. stderr: ${stderrText.trim()}`,
        ),
      });
    }, timeoutMs);

    child.stdout?.on("data", onStdout);
    child.stderr?.on("data", onStderr);
    child.once("exit", onExit);
    child.once("error", onError);
  });
}

function stopChildProcess(child: ChildProcess): Promise<void> {
  if (
    child.pid === undefined
    || typeof child.exitCode === "number"
    || typeof child.signalCode === "string"
  ) {
    return Promise.resolve();
  }
  return new Promise(resolvePromise => {
    let settled = false;

    const finish = (): void => {
      if (settled) return;
      settled = true;
      globalThis.clearTimeout(timer);
      resolvePromise();
    };

    child.once("exit", finish);
    child.kill();
    const timer = globalThis.setTimeout(() => {
      child.kill("SIGKILL");
      finish();
    }, PROCESS_EXIT_TIMEOUT_MS);
  });
}

function serveStaticFile(
  bundleRoot: string,
  request: IncomingMessage,
  response: ServerResponse,
): void {
  const rawUrl = request.url ?? "/";
  const pathname = new URL(rawUrl, "http://127.0.0.1").pathname;
  const relativePath = pathname === "/" ? "index.html" : pathname.replace(/^\/+/u, "");
  const resolvedPath = resolve(bundleRoot, relativePath);
  const rootPrefix = bundleRoot.endsWith(sep) ? bundleRoot : `${bundleRoot}${sep}`;

  if (resolvedPath !== bundleRoot && !resolvedPath.startsWith(rootPrefix)) {
    response.writeHead(403, { "Content-Type": "text/plain; charset=utf-8" });
    response.end("Forbidden");
    return;
  }
  if (!existsSync(resolvedPath)) {
    response.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
    response.end(`Not found: ${pathname}`);
    return;
  }

  const contentType =
    MIME_TYPES.get(extname(resolvedPath).toLowerCase()) ?? "application/octet-stream";
  response.writeHead(200, {
    "Content-Type": contentType,
    "Cache-Control": "no-store",
  });
  response.end(readFileSync(resolvedPath));
}

function listenLoopback(server: Server): Promise<number> {
  return new Promise((resolvePromise, rejectPromise) => {
    server.once("error", rejectPromise);
    server.listen(0, "127.0.0.1", () => {
      server.removeListener("error", rejectPromise);
      const address = server.address();
      if (!address || typeof address === "string") {
        rejectPromise(new Error("Static E2E server failed to bind an IPv4 loopback port"));
        return;
      }
      resolvePromise(address.port);
    });
  });
}

function closeHttpServer(server: Server): Promise<void> {
  return new Promise((resolvePromise, rejectPromise) => {
    server.close(error => {
      if (error) {
        rejectPromise(error);
      } else {
        resolvePromise();
      }
    });
    server.closeAllConnections();
  });
}
