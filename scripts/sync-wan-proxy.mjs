#!/usr/bin/env node
// Loopback TCP proxy used for sync WAN-interruption evidence (docs/SYNC_V2.md V2-3).
//
// It forwards a plain HTTP S3 endpoint through a configurable link:
//   --delay-ms N          delay each forwarded chunk (round-trip latency)
//   --throttle-kbps N     cap each direction at N KiB/s
//   --drop-first-put      destroy the first PUT (matching --drop-min-bytes)
//                         after --drop-after-bytes of its body reached upstream
//   --drop-put-count N    number of matching PUTs to destroy (default: 1)
//   --drop-min-bytes N    only destroy PUTs whose Content-Length is at least N
//   --drop-after-bytes N  forward this many PUT body bytes before destroying
//   --status-file PATH    write live counters for native/exit scripts
//
// Only plain HTTP is supported; point CLIPBOARD_S3_TEST_ENDPOINT at --listen.

import fs from "node:fs";
import net from "node:net";

function fail(message) {
  console.error(`[wan-proxy] ${message}`);
  process.exit(2);
}

function parseHostPort(value, label) {
  const index = value.lastIndexOf(":");
  if (index <= 0 || index === value.length - 1) {
    fail(`invalid ${label} address: ${value}`);
  }
  return {
    host: value.slice(0, index),
    port: Number.parseInt(value.slice(index + 1), 10),
  };
}

function parseArgs(argv) {
  const options = {
    listen: "127.0.0.1:9201",
    target: "127.0.0.1:9200",
    delayMs: 0,
    throttleKbps: 0,
    dropFirstPut: false,
    dropPutCount: 1,
    dropMinBytes: 0,
    dropAfterBytes: 64 * 1024,
    statusFile: "",
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const next = () => {
      if (index + 1 >= argv.length) fail(`${arg} requires a value`);
      index += 1;
      return argv[index];
    };
    switch (arg) {
      case "--listen":
        options.listen = next();
        break;
      case "--target":
        options.target = next();
        break;
      case "--delay-ms":
        options.delayMs = Number.parseInt(next(), 10);
        break;
      case "--throttle-kbps":
        options.throttleKbps = Number.parseInt(next(), 10);
        break;
      case "--drop-first-put":
        options.dropFirstPut = true;
        break;
      case "--drop-put-count":
        options.dropPutCount = Number.parseInt(next(), 10);
        break;
      case "--drop-min-bytes":
        options.dropMinBytes = Number.parseInt(next(), 10);
        break;
      case "--drop-after-bytes":
        options.dropAfterBytes = Number.parseInt(next(), 10);
        break;
      case "--status-file":
        options.statusFile = next();
        break;
      default:
        fail(`unknown argument: ${arg}`);
    }
  }
  if (!Number.isFinite(options.delayMs) || options.delayMs < 0) fail("--delay-ms must be >= 0");
  if (!Number.isFinite(options.throttleKbps) || options.throttleKbps < 0) {
    fail("--throttle-kbps must be >= 0");
  }
  if (!Number.isFinite(options.dropMinBytes) || options.dropMinBytes < 0) {
    fail("--drop-min-bytes must be >= 0");
  }
  if (!Number.isFinite(options.dropPutCount) || options.dropPutCount < 1) {
    fail("--drop-put-count must be >= 1");
  }
  if (!Number.isFinite(options.dropAfterBytes) || options.dropAfterBytes < 0) {
    fail("--drop-after-bytes must be >= 0");
  }
  return options;
}

const options = parseArgs(process.argv.slice(2));
const listen = parseHostPort(options.listen, "--listen");
const target = parseHostPort(options.target, "--target");
const rateBytesPerSecond = options.throttleKbps > 0 ? options.throttleKbps * 1024 : 0;

const state = {
  startedAt: new Date().toISOString(),
  listen: options.listen,
  target: options.target,
  delayMs: options.delayMs,
  throttleKbps: options.throttleKbps,
  dropFirstPut: options.dropFirstPut,
  dropPutCount: options.dropPutCount,
  requests: 0,
  puts: 0,
  putBytes: 0,
  clientBytes: 0,
  serverBytes: 0,
  activeConnections: 0,
  activePut: null,
  droppedPuts: 0,
  droppedPut: null,
};

let lastStatusWrite = 0;

function writeStatus(force = false) {
  if (!options.statusFile) return;
  const now = Date.now();
  if (!force && now - lastStatusWrite < 100) return;
  lastStatusWrite = now;
  state.updatedAt = new Date().toISOString();
  try {
    fs.writeFileSync(options.statusFile, JSON.stringify(state));
  } catch (error) {
    console.error(`[wan-proxy] status write failed: ${error.message}`);
  }
}

function sleep(milliseconds) {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

function makeLimiter() {
  let nextAllowed = 0;
  return async (bytes) => {
    if (options.delayMs > 0) {
      await sleep(options.delayMs);
    }
    if (rateBytesPerSecond > 0) {
      const now = performance.now();
      if (nextAllowed > now) {
        await sleep(nextAllowed - now);
      }
      nextAllowed = Math.max(nextAllowed, performance.now()) + (bytes / rateBytesPerSecond) * 1000;
    }
  };
}

function writeChunk(socket, chunk) {
  return new Promise((resolve) => {
    if (socket.destroyed) {
      resolve(false);
      return;
    }
    const onError = () => resolve(false);
    socket.once("error", onError);
    socket.write(chunk, () => {
      socket.off("error", onError);
      resolve(!socket.destroyed);
    });
  });
}

function destroyPair(client, upstream) {
  client.destroy();
  if (upstream && !upstream.destroyed) upstream.destroy();
}

async function pumpServerToClient(upstream, client) {
  const limit = makeLimiter();
  try {
    for await (const chunk of upstream) {
      state.serverBytes += chunk.length;
      await limit(chunk.length);
      if (!(await writeChunk(client, chunk))) break;
    }
  } catch {
    // Peer reset: the other pump handles teardown.
  }
}

async function pumpClientToServer(client, upstream) {
  const limit = makeLimiter();
  let pending = Buffer.alloc(0);
  let request = null;

  const finishRequest = () => {
    if (request?.method === "PUT") {
      state.activePut = null;
    }
    request = null;
  };

  const handleSegment = async (segment) => {
    pending = pending.length > 0 ? Buffer.concat([pending, segment]) : segment;
    while (pending.length > 0) {
      if (!request) {
        const headerEnd = pending.indexOf("\r\n\r\n");
        if (headerEnd === -1) return true;
        const header = pending.subarray(0, headerEnd).toString("latin1");
        const lines = header.split("\r\n");
        const [method = "", path = ""] = (lines[0] ?? "").split(" ");
        const contentLengthLine = lines.find((line) =>
          line.toLowerCase().startsWith("content-length:"),
        );
        const contentLength = contentLengthLine
          ? Number.parseInt(contentLengthLine.slice(contentLengthLine.indexOf(":") + 1).trim(), 10)
          : 0;
        const headerBytes = pending.subarray(0, headerEnd + 4);
        pending = pending.subarray(headerEnd + 4);
        state.requests += 1;
        if (method === "PUT") {
          state.puts += 1;
          console.log(`[wan-proxy] PUT ${path} content-length=${contentLength}`);
        }
        await limit(headerBytes.length);
        if (!(await writeChunk(upstream, headerBytes))) return false;
        request = {
          method,
          path,
          contentLength: Number.isFinite(contentLength) ? contentLength : 0,
          bodyForwarded: 0,
        };
        if (request.method === "PUT") {
          state.activePut = {
            path,
            contentLength: request.contentLength,
            bodyForwarded: 0,
          };
        }
        if (request.contentLength === 0) {
          finishRequest();
        }
        writeStatus();
        continue;
      }

      const available = Math.min(pending.length, request.contentLength - request.bodyForwarded);
      if (available <= 0) {
        finishRequest();
        continue;
      }
      let body = pending.subarray(0, available);
      pending = pending.subarray(available);
      const shouldDrop =
        options.dropFirstPut &&
        state.droppedPuts < options.dropPutCount &&
        request.method === "PUT" &&
        request.contentLength >= options.dropMinBytes &&
        request.bodyForwarded + body.length > options.dropAfterBytes;
      if (shouldDrop) {
        const forwardBytes = Math.max(0, options.dropAfterBytes - request.bodyForwarded);
        if (forwardBytes > 0) {
          body = body.subarray(0, forwardBytes);
          await limit(body.length);
          await writeChunk(upstream, body);
          state.putBytes += body.length;
          state.clientBytes += body.length;
          request.bodyForwarded += body.length;
          if (state.activePut) state.activePut.bodyForwarded = request.bodyForwarded;
        }
        state.droppedPuts += 1;
        state.droppedPut = {
          path: request.path,
          contentLength: request.contentLength,
          bodyForwarded: request.bodyForwarded,
          attempt: state.droppedPuts,
        };
        console.log(
          `[wan-proxy] dropped PUT ${request.path} (${state.droppedPuts}/${options.dropPutCount}) after ${request.bodyForwarded} of ${request.contentLength} body bytes`,
        );
        writeStatus(true);
        return false;
      }
      await limit(body.length);
      if (!(await writeChunk(upstream, body))) return false;
      state.putBytes += request.method === "PUT" ? body.length : 0;
      state.clientBytes += body.length;
      request.bodyForwarded += body.length;
      if (state.activePut) state.activePut.bodyForwarded = request.bodyForwarded;
      writeStatus();
      if (request.bodyForwarded >= request.contentLength) {
        finishRequest();
        writeStatus();
      }
    }
    return true;
  };

  try {
    for await (const chunk of client) {
      if (!(await handleSegment(chunk))) {
        return false;
      }
    }
    if (request) finishRequest();
    if (!upstream.destroyed) upstream.end();
    return true;
  } catch {
    return false;
  }
}

const server = net.createServer((client) => {
  state.activeConnections += 1;
  writeStatus();
  const upstream = net.connect(target.port, target.host);
  client.setNoDelay(true);
  upstream.setNoDelay(true);
  let counted = true;
  const markClosed = () => {
    if (!counted) return;
    counted = false;
    state.activeConnections = Math.max(0, state.activeConnections - 1);
    writeStatus();
  };
  client.on("close", () => {
    markClosed();
    if (!upstream.destroyed) upstream.destroy();
  });
  upstream.on("close", () => {
    markClosed();
    if (!client.destroyed) client.end();
  });
  client.on("error", () => {
    markClosed();
    if (!upstream.destroyed) upstream.destroy();
  });
  upstream.on("error", () => {
    markClosed();
    if (!client.destroyed) client.destroy();
  });

  upstream.on("connect", () => {
    void Promise.all([
      pumpClientToServer(client, upstream),
      pumpServerToClient(upstream, client),
    ]).then(([clientOpen]) => {
      if (!clientOpen) {
        destroyPair(client, upstream);
        return;
      }
      if (!upstream.destroyed) upstream.end();
    });
  });
});

server.on("error", (error) => fail(`listen failed: ${error.message}`));
server.listen(listen.port, listen.host, () => {
  console.log(`[wan-proxy] listening on ${options.listen} -> ${options.target}`);
  writeStatus(true);
});

function shutdown() {
  writeStatus(true);
  server.close(() => process.exit(0));
  setTimeout(() => process.exit(0), 500).unref();
}

process.on("SIGINT", shutdown);
process.on("SIGTERM", shutdown);
