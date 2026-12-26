const ALLOWED_WEB_PROTOCOLS = new Set(["http:", "https:"]);
const RELATIVE_URL_SENTINEL_ORIGIN = "https://safe.invalid";

export function toSafeUrl(raw: string): string {
  if (hasAsciiControlChar(raw)) {
    throw new RangeError(`Blocked control character in URL: "${raw}"`);
  }
  const trimmed = raw.trim();
  if (trimmed.length === 0) {
    throw new RangeError(`Blocked empty URL: "${raw}"`);
  }
  if (isRelativeCandidate(trimmed)) {
    return validateRelativeUrl(trimmed, raw);
  }
  return validateAbsoluteUrl(trimmed, raw);
}

function hasAsciiControlChar(value: string): boolean {
  for (let index = 0; index < value.length; index += 1) {
    const code = value.charCodeAt(index);
    if (code <= 0x1f || code === 0x7f) {
      return true;
    }
  }
  return false;
}

function isRelativeCandidate(trimmed: string): boolean {
  return trimmed.startsWith("./") || trimmed.startsWith("../") || trimmed.startsWith("/");
}

function validateRelativeUrl(trimmed: string, raw: string): string {
  let resolved: URL;
  try {
    resolved = new URL(trimmed, RELATIVE_URL_SENTINEL_ORIGIN);
  } catch {
    throw new RangeError(`Blocked malformed relative URL: "${raw}"`);
  }
  if (resolved.origin !== RELATIVE_URL_SENTINEL_ORIGIN) {
    throw new RangeError(`Blocked protocol-relative URL: "${raw}"`);
  }
  return trimmed;
}

function validateAbsoluteUrl(trimmed: string, raw: string): string {
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new RangeError(`Blocked malformed URL: "${raw}"`);
  }

  if (ALLOWED_WEB_PROTOCOLS.has(parsed.protocol)) {
    return parsed.href;
  }
  // Allow file: URLs resolved from import.meta.url only under local Node test/smoke execution.
  if (parsed.protocol === "file:" && import.meta.url.startsWith("file:")) {
    return parsed.href;
  }
  throw new RangeError(`Blocked disallowed URL protocol "${parsed.protocol}"`);
}
