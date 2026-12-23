/** Prebuilt `tarski` binary discovery, freshness tracking, and lock-free shadow-copy staging. */

import * as fs from "node:fs";
import * as path from "node:path";

const SHADOW_FILE_PREFIX: string = "tarski_shadow_";
const EXECUTABLE_MODE: number = 0o755;

export interface ResolvedBinary {
  readonly sourcePath: string;
  readonly mtimeMs: number;
  readonly size: number;
}

export interface StagedShadowBinary {
  readonly source: ResolvedBinary;
  readonly shadowPath: string;
}

export class ShadowBinaryManager {
  readonly #shadowDir: string;
  readonly #platform: NodeJS.Platform;
  #activeShadow: StagedShadowBinary | undefined = undefined;
  #sequence: number = 0;

  constructor(shadowDir: string, platform: NodeJS.Platform = process.platform) {
    this.#shadowDir = shadowDir;
    this.#platform = platform;
  }

  public stage(source: ResolvedBinary): StagedShadowBinary {
    fs.mkdirSync(this.#shadowDir, { recursive: true });
    this.releaseActiveShadow();
    this.#sweepStaleShadows();

    this.#sequence += 1;
    const extension = this.#platform === "win32" ? ".exe" : "";
    const stamp = Math.trunc(source.mtimeMs);
    const fileName = `${SHADOW_FILE_PREFIX}${String(process.pid)}_${String(stamp)}_${String(this.#sequence)}${extension}`;
    const shadowPath = path.join(this.#shadowDir, fileName);

    fs.copyFileSync(source.sourcePath, shadowPath);
    if (this.#platform !== "win32") {
      fs.chmodSync(shadowPath, EXECUTABLE_MODE);
    }

    const staged: StagedShadowBinary = { source, shadowPath };
    this.#activeShadow = staged;
    return staged;
  }

  public hasSourceChanged(workspaceRoot: string, configuredPath: string): boolean {
    const latest = resolvePrebuiltBinary(workspaceRoot, configuredPath, this.#platform);
    const current = this.#activeShadow?.source;
    if (!current || !latest) {
      return current !== latest;
    }
    return (
      latest.sourcePath !== current.sourcePath
      || latest.mtimeMs !== current.mtimeMs
      || latest.size !== current.size
    );
  }

  public releaseActiveShadow(): void {
    const previous = this.#activeShadow;
    this.#activeShadow = undefined;
    if (previous) {
      tryUnlink(previous.shadowPath);
    }
  }

  #sweepStaleShadows(): void {
    let entries: string[] = [];
    try {
      entries = fs.readdirSync(this.#shadowDir);
    } catch {
      return;
    }
    for (const entry of entries) {
      if (entry.startsWith(SHADOW_FILE_PREFIX)) {
        tryUnlink(path.join(this.#shadowDir, entry));
      }
    }
  }
}

export function resolvePrebuiltBinary(
  workspaceRoot: string,
  configuredPath: string,
  platform: NodeJS.Platform = process.platform,
): ResolvedBinary | undefined {
  const trimmed = configuredPath.trim();
  if (trimmed.length > 0) {
    const explicitBase = path.isAbsolute(trimmed) ? trimmed : path.join(workspaceRoot, trimmed);
    return statBinaryWithExeFallback(explicitBase, platform);
  }

  const binName = platform === "win32" ? "tarski.exe" : "tarski";
  const releasePath = path.join(workspaceRoot, "tools", "tarski", "target", "release", binName);
  const debugPath = path.join(workspaceRoot, "tools", "tarski", "target", "debug", binName);

  const releaseBin = statRegularFile(releasePath);
  const debugBin = statRegularFile(debugPath);
  if (releaseBin && debugBin) {
    return debugBin.mtimeMs > releaseBin.mtimeMs ? debugBin : releaseBin;
  }
  return releaseBin ?? debugBin;
}

function statBinaryWithExeFallback(
  candidatePath: string,
  platform: NodeJS.Platform,
): ResolvedBinary | undefined {
  const direct = statRegularFile(candidatePath);
  if (direct) {
    return direct;
  }
  if (platform === "win32" && !candidatePath.toLowerCase().endsWith(".exe")) {
    return statRegularFile(`${candidatePath}.exe`);
  }
  return undefined;
}

function statRegularFile(filePath: string): ResolvedBinary | undefined {
  try {
    const st = fs.statSync(filePath);
    if (!st.isFile()) {
      return undefined;
    }
    return {
      sourcePath: filePath,
      mtimeMs: st.mtimeMs,
      size: st.size,
    };
  } catch {
    return undefined;
  }
}

function tryUnlink(filePath: string): void {
  try {
    fs.unlinkSync(filePath);
  } catch {
    // Ignore locked shadow copies owned by concurrent editor windows on Windows.
  }
}
