/**
 * How the desktop app starts and stops its embedded backend: which server
 * runs, on which port, and what the window loads.
 *
 *   1. Read the port of the last launch and load the loopback certificate.
 *   2. Start the chosen backend ONCE: the Rust `claudius` binary, which falls
 *      back to the TS server by itself (electron/rust-server.ts), or the Next
 *      standalone server (electron/server.ts).
 *   3. With a certificate, put the HTTP/2 proxy (electron/proxy.ts) in front
 *      of it. The window loads the proxy.
 *
 * The certificate comes first because it decides who owns the STABLE port.
 * Chromium keys localStorage and IndexedDB by origin (scheme, host, port), so
 * a random port per launch is an empty storage bucket per launch, and resets
 * every preference (theme, shortcuts, dismissed banners, tab placement). With
 * a certificate the proxy takes the port and the backend sits on a random
 * internal one. Without it the window loads the backend directly, so the
 * backend takes the port, whichever backend that is.
 *
 * Every effect is an argument (`StartEffects`) and nothing here imports
 * `electron`, so tests/unit runs the sequence with fakes, and electron/smoke.ts
 * runs the same one as the app. electron/main.ts must start and stop embedded
 * servers only through here: a second start there once left the window on a
 * plain Next server and its first backend running after a quit.
 */
import { createHash, X509Certificate } from "node:crypto";
import { promises as fs } from "node:fs";
import path from "node:path";

import { startHttp2Proxy, type EmbeddedProxy } from "./proxy";
import {
  consoleLog,
  startEmbeddedBackend,
  type BackendKind,
  type BackendLog,
  type BackendOptions,
  type EmbeddedBackend,
} from "./rust-server";
import { startEmbeddedNextServer, type EmbeddedNextServer } from "./server";

/**
 * Logged once per launch, whichever backend runs. The smokes count it
 * (electron/smoke.ts, tests/electron-packaged): two means two servers.
 */
export const LISTENING_LINE = "[electron/main] embedded server listening at ";

export type ProxyCert = {
  key: Buffer;
  cert: Buffer;
  /** `sha256/<base64 of the DER>`, as Electron's `certificate.fingerprint`. */
  fingerprint: string;
};

export type StartEffects = {
  /** The port the last launch's window used; `undefined` if unknown. */
  readPort: () => Promise<number | undefined>;
  writePort: (port: number) => Promise<void>;
  /** `null`: no usable certificate, so no proxy. */
  loadCert: () => Promise<ProxyCert | null>;
  /** The Rust backend, or the TS server when the binary can't run. */
  startRust: (preferredPort?: number) => Promise<EmbeddedBackend>;
  /** The Next standalone server alone. */
  startNext: (preferredPort?: number) => Promise<EmbeddedNextServer>;
  startProxy: (o: {
    internalOrigin: string;
    publicPort?: number;
    key: Buffer;
    cert: Buffer;
  }) => Promise<EmbeddedProxy>;
  log: Pick<BackendLog, "info" | "error">;
};

export type StartedBackend = {
  /** What runs: `ts` too when Rust was chosen and fell back. */
  kind: BackendKind;
  /** What the window loads. */
  url: string;
  /** `url`'s origin. */
  origin: string;
  /** The backend itself, behind the proxy if there is one. */
  internalUrl: string;
  /** The proxy's certificate; `null` when the window loads plain http. */
  fingerprint: string | null;
};

export type StartSequence = {
  /** Start the backend. Every call returns the same start. */
  start: () => Promise<StartedBackend>;
  /**
   * Stop everything `start` started. The servers are told to stop before this
   * returns, so a quit that doesn't wait for the promise still reaches them.
   * It resolves once they are gone, and never rejects.
   */
  stop: () => Promise<void>;
  /** Whether a server is up, or still on its way down. */
  running: () => boolean;
};

/**
 * `dev`: the Rust front door in front of a running `next dev`. Plain http on
 * its own port, so there is no certificate, proxy or stored port.
 */
export function createStartSequence(
  o: { backend: BackendKind; dev?: boolean },
  fx: StartEffects,
): StartSequence {
  // Recorded as soon as each is up, so a stop during the start finds it.
  let backend: EmbeddedNextServer | null = null;
  let proxy: EmbeddedProxy | null = null;
  let starting: Promise<StartedBackend> | null = null;
  let stopping = false;
  let closing = 0;

  const closeAll = async (): Promise<void> => {
    // The proxy first: closing it drops its connections to the backend, which
    // a graceful stop would otherwise wait for. Both start closing now.
    const servers = [proxy, backend];
    proxy = null;
    backend = null;
    closing++;
    await Promise.all(
      servers.map(async (s) => {
        try {
          await s?.close();
        } catch (err) {
          fx.log.error(`[electron/main] failed to stop an embedded server: ${message(err)}`);
        }
      }),
    );
    closing--;
  };

  const checkNotStopped = () => {
    if (stopping) throw new Error("the app is quitting");
  };

  const direct = (kind: BackendKind, url: string): StartedBackend => ({
    kind,
    url,
    origin: new URL(url).origin,
    internalUrl: url,
    fingerprint: null,
  });

  const startBackend = async (preferredPort?: number) => {
    checkNotStopped();
    let kind: BackendKind = "ts";
    let server: EmbeddedNextServer;
    if (o.backend === "rust") {
      const rust = await fx.startRust(preferredPort);
      fx.log.info(`[electron/main] backend${o.dev ? " (dev)" : ""}: ${rust.describe}`);
      kind = rust.kind;
      server = rust;
    } else {
      server = await fx.startNext(preferredPort);
    }
    backend = server;
    checkNotStopped();
    return { kind, url: server.url, port: server.port };
  };

  const run = async (): Promise<StartedBackend> => {
    if (o.dev) {
      const up = await startBackend();
      return direct(up.kind, up.url);
    }

    const storedPort = await fx.readPort();
    const cert = await fx.loadCert();

    if (!cert) {
      const up = await startBackend(storedPort);
      fx.log.info(`${LISTENING_LINE}${up.url}`);
      if (up.port !== storedPort) await fx.writePort(up.port);
      fx.log.info(`[electron/main] no proxy cert, serving http directly at ${up.url}`);
      return direct(up.kind, up.url);
    }

    const up = await startBackend();
    fx.log.info(`${LISTENING_LINE}${up.url} (internal)`);
    let front: EmbeddedProxy;
    try {
      front = await fx.startProxy({
        internalOrigin: up.url,
        publicPort: storedPort,
        key: cert.key,
        cert: cert.cert,
      });
    } catch (err) {
      // Port unbindable, TLS error. The backend is already on a random port,
      // so this launch gets a fresh origin (and empty localStorage) and
      // Chromium's 6 connections per origin, but the app works.
      fx.log.error(
        `[electron/main] h2 proxy failed to start, serving http directly at ${up.url}: ${message(err)}`,
      );
      return direct(up.kind, up.url);
    }
    proxy = front;
    checkNotStopped();
    if (front.port !== storedPort) await fx.writePort(front.port);
    fx.log.info(`[electron/main] h2 proxy listening at ${front.url} (public)`);
    return {
      kind: up.kind,
      url: front.url,
      origin: new URL(front.url).origin,
      internalUrl: up.url,
      fingerprint: cert.fingerprint,
    };
  };

  return {
    start: () => {
      starting ??= run().catch(async (err) => {
        await closeAll();
        throw err;
      });
      return starting;
    },
    stop: async () => {
      stopping = true;
      await closeAll();
      // A start still under way closes what it brings up, then rejects.
      await starting?.catch(() => {});
    },
    running: () => backend != null || proxy != null || closing > 0,
  };
}

function message(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/** The real effects. `portFile: null` keeps no port between launches. */
export function startEffects(o: {
  backend: BackendOptions;
  certDir: string;
  portFile: string | null;
  log?: BackendLog;
}): StartEffects {
  const { portFile } = o;
  return {
    readPort: async () => (portFile == null ? undefined : readPersistedPort(portFile)),
    writePort: async (port) => {
      if (portFile != null) await writePersistedPort(portFile, port);
    },
    loadCert: () => loadProxyCert(o.certDir),
    startRust: (preferredPort) => startEmbeddedBackend({ ...o.backend, preferredPort }),
    startNext: (preferredPort) => startEmbeddedNextServer(o.backend.appDir, preferredPort),
    startProxy: startHttp2Proxy,
    log: o.log ?? consoleLog,
  };
}

/**
 * The port persisted by the previous launch. Undefined for any reason: file
 * missing, malformed contents, out of range. The caller then uses a
 * kernel-chosen port and writes that one back.
 */
export async function readPersistedPort(file: string): Promise<number | undefined> {
  try {
    const n = parseInt((await fs.readFile(file, "utf8")).trim(), 10);
    // Outside the user range (1024-65535) the file is stale or corrupt.
    return Number.isFinite(n) && n >= 1024 && n <= 65535 ? n : undefined;
  } catch {
    return undefined;
  }
}

/** Persist the resolved port so the next launch reads it back. Best-effort. */
export async function writePersistedPort(file: string, port: number): Promise<void> {
  try {
    await fs.writeFile(file, String(port), "utf8");
  } catch (err) {
    console.warn("[electron/main] could not persist embedded port:", err);
  }
}

/**
 * The self-signed loopback certificate (scripts/electron-gen-cert.mjs) in
 * `dir`. Null when it's missing or unreadable: the app then serves plain http,
 * so a broken certificate can't brick it. The fingerprint is in Electron's own
 * format, so main's `certificate-error` handler matches it exactly.
 */
export async function loadProxyCert(dir: string): Promise<ProxyCert | null> {
  try {
    const [key, cert] = await Promise.all([
      fs.readFile(path.join(dir, "key.pem")),
      fs.readFile(path.join(dir, "cert.pem")),
    ]);
    const der = new X509Certificate(cert).raw;
    const fingerprint = "sha256/" + createHash("sha256").update(der).digest("base64");
    return { key, cert, fingerprint };
  } catch (err) {
    console.warn(
      "[electron/main] proxy cert unavailable, falling back to http:",
      err instanceof Error ? err.message : err,
    );
    return null;
  }
}
