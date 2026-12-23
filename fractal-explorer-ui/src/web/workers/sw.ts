export const SW_COI_HEADERS: readonly (readonly [string, string])[] = [
  ["Cross-Origin-Opener-Policy", "same-origin"],
  ["Cross-Origin-Embedder-Policy", "require-corp"],
  ["Cross-Origin-Resource-Policy", "same-origin"],
];

export type FetchInvoker = (request: Request) => Promise<Response>;

export function handleServiceWorkerFetch(
  request: Request,
  scopeOrigin: string,
  fetchFn: FetchInvoker,
): Promise<Response> | undefined {
  // Guard Chromium DevTools opening with "only-if-cached" and non-same-origin mode, which throws
  // TypeError if intercepted by fetch(request).
  if (request.cache === "only-if-cached" && request.mode !== "same-origin") {
    return undefined;
  }
  const requestUrl = parseUrl(request.url);
  if (requestUrl?.origin !== scopeOrigin) {
    return undefined;
  }
  return fetchWithCrossOriginIsolation(request, fetchFn);
}

async function fetchWithCrossOriginIsolation(
  request: Request,
  fetchFn: FetchInvoker,
): Promise<Response> {
  const response = await fetchFn(request);
  if (response.status === 0 || response.type === "opaque") {
    return response;
  }
  const headers = new Headers(response.headers);
  for (const [name, value] of SW_COI_HEADERS) {
    headers.set(name, value);
  }
  const isNullBodyStatus =
    response.status === 204 || response.status === 205 || response.status === 304;
  return new Response(isNullBodyStatus ? undefined : response.body, {
    status: response.status,
    statusText: response.statusText,
    headers,
  });
}

function parseUrl(raw: string): URL | undefined {
  try {
    return new URL(raw);
  } catch {
    return undefined;
  }
}

interface SwScope {
  readonly location: { readonly origin: string };
  readonly clients: { claim(): Promise<void> };
  skipWaiting(): Promise<void>;
  fetch(request: Request): Promise<Response>;
  addEventListener(type: "install" | "activate", listener: (event: ExtendableEvent) => void): void;
  addEventListener(type: "fetch", listener: (event: FetchEvent) => void): void;
}

function isServiceWorkerScope(scope: unknown): scope is SwScope {
  if (typeof scope !== "object" || !scope) {
    return false;
  }
  return "skipWaiting" in scope && "clients" in scope;
}

const runtimeScope: unknown = globalThis;
if (isServiceWorkerScope(runtimeScope)) {
  const sw = runtimeScope;
  sw.addEventListener("install", (event: ExtendableEvent) => {
    event.waitUntil(sw.skipWaiting());
  });
  sw.addEventListener("activate", (event: ExtendableEvent) => {
    event.waitUntil(sw.clients.claim());
  });
  sw.addEventListener("fetch", (event: FetchEvent) => {
    const responsePromise = handleServiceWorkerFetch(
      event.request,
      sw.location.origin,
      (request: Request) => sw.fetch(request),
    );
    if (responsePromise !== undefined) {
      event.respondWith(responsePromise);
    }
  });
}
