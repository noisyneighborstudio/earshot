import { DurableObject } from "cloudflare:workers";

const APEX_DOMAIN = "earshot.tv";
const MAX_BODY_BYTES = 4 * 1024 * 1024;
const REQUEST_TIMEOUT_MS = 25_000;

const RESERVED_SLUGS = new Set([
  "www", "api", "relay", "mcp", "app", "auth", "oauth", "admin", "root",
  "mail", "smtp", "imap", "pop", "ftp", "ns1", "ns2", "dns", "cdn",
  "static", "assets", "docs", "help", "support", "status", "blog",
  "download", "downloads", "update", "updates", "release", "releases",
  "billing", "pay", "pricing", "login", "signup", "account", "accounts",
  "settings", "dashboard", "console", "dev", "staging", "prod", "test",
  "localhost", "earshot", "noisyneighbor", "security", "privacy", "terms",
  "legal", "about", "contact", "well-known", "claude", "anthropic",
  "openai", "cursor", "vscode", "windsurf", "chat", "ai", "agent", "agents",
]);

const ADJECTIVES = [
  "amber", "brisk", "cedar", "clear", "cobalt", "coral", "crisp", "dusk",
  "ember", "fern", "flint", "frost", "glade", "gold", "harbor", "hazel",
  "indigo", "ivory", "jade", "larch", "linden", "maple", "meadow", "mist",
  "moss", "ochre", "olive", "opal", "pebble", "pine", "plume", "quartz",
  "river", "sage", "sierra", "silver", "slate", "solar", "spruce", "stone",
  "swift", "terra", "timber", "topaz", "velvet", "verge", "willow", "zephyr",
];

const NOUNS = [
  "arch", "atlas", "beacon", "brook", "cairn", "canyon", "chord", "cliff",
  "cloud", "comet", "cove", "crest", "delta", "drift", "echo", "field",
  "fjord", "flame", "ford", "forge", "grove", "haven", "heath", "hollow",
  "isle", "knoll", "lagoon", "lantern", "lodge", "mesa", "moor", "orbit",
  "peak", "pier", "plains", "point", "pond", "prism", "pulse", "ridge",
  "shore", "signal", "sound", "spark", "spire", "trail", "vale", "wave",
];

function validateSlug(raw) {
  const slug = String(raw || "").trim().toLowerCase();
  if (!slug) return { ok: false, slug: "", reason: "Subdomain cannot be empty." };
  if (slug.length < 3 || slug.length > 40) {
    return { ok: false, slug, reason: "Subdomain must be 3 to 40 characters." };
  }
  if (!/^[a-z0-9](?:[a-z0-9-]*[a-z0-9])$/.test(slug) || slug.includes("--")) {
    return {
      ok: false,
      slug,
      reason: "Use lowercase letters, numbers, and single hyphens only.",
    };
  }
  if (RESERVED_SLUGS.has(slug)) {
    return { ok: false, slug, reason: `"${slug}" is reserved.` };
  }
  return { ok: true, slug };
}

function randomBytes(len) {
  const buf = new Uint8Array(len);
  crypto.getRandomValues(buf);
  return buf;
}

function toHex(bytes) {
  let out = "";
  for (let i = 0; i < bytes.length; i++) {
    out += bytes[i].toString(16).padStart(2, "0");
  }
  return out;
}

function toBase64Url(bytes) {
  return bytesToBase64(bytes)
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/g, "");
}

function bytesToBase64(bytes) {
  if (!bytes || bytes.length === 0) return "";
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    const sub = bytes.subarray(i, Math.min(i + chunk, bytes.length));
    binary += String.fromCharCode(...sub);
  }
  return btoa(binary);
}

function base64ToBytes(b64) {
  if (!b64) return new Uint8Array(0);
  const binary = atob(b64);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

async function sha256Hex(text) {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(text),
  );
  return toHex(new Uint8Array(digest));
}

function constantTimeEq(a, b) {
  if (typeof a !== "string" || typeof b !== "string" || a.length !== b.length) {
    return false;
  }
  let diff = 0;
  for (let i = 0; i < a.length; i++) {
    diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  }
  return diff === 0;
}

function generateFriendlySlug() {
  const r = randomBytes(4);
  const adj = ADJECTIVES[r[0] % ADJECTIVES.length];
  const noun = NOUNS[r[1] % NOUNS.length];
  const suffix = ((r[2] << 8) | r[3]).toString(16).padStart(4, "0");
  return `${adj}-${noun}-${suffix}`;
}

function corsHeaders() {
  return {
    "Access-Control-Allow-Origin": "*",
    "Access-Control-Allow-Methods": "GET, POST, DELETE, OPTIONS",
    "Access-Control-Allow-Headers":
      "Authorization, Content-Type, Accept, Mcp-Session-Id, MCP-Protocol-Version, X-Earshot-Tunnel-Secret",
    "Access-Control-Expose-Headers": "Mcp-Session-Id, WWW-Authenticate",
  };
}

function jsonResp(data, status = 200, extraHeaders = {}) {
  return new Response(JSON.stringify(data), {
    status,
    headers: {
      "Content-Type": "application/json",
      "Cache-Control": "no-store",
      ...corsHeaders(),
      ...extraHeaders,
    },
  });
}

function extractSubdomain(hostname) {
  const host = hostname.toLowerCase().split(":")[0];
  if (host === APEX_DOMAIN || host === `www.${APEX_DOMAIN}`) return null;
  const suffix = `.${APEX_DOMAIN}`;
  if (!host.endsWith(suffix)) return null;
  const sub = host.slice(0, -suffix.length);
  if (!sub || sub.includes(".")) return null;
  return sub;
}

function landingHtml() {
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>NN Earshot — Remote MCP Relay</title>
<style>
  :root { color-scheme: dark; }
  body {
    margin: 0; min-height: 100vh; display: flex; align-items: center; justify-content: center;
    background: radial-gradient(circle at top, #1b1d27 0%, #0d0e13 65%);
    color: #f3f4f6; font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif;
    padding: 24px;
  }
  .card {
    max-width: 460px; width: 100%; background: rgba(24,26,34,0.92);
    border: 1px solid rgba(255,255,255,0.1); border-radius: 18px; padding: 30px;
    box-shadow: 0 24px 60px rgba(0,0,0,0.45);
  }
  h1 { margin: 0 0 8px; font-size: 20px; letter-spacing: -0.02em; }
  p { margin: 0 0 14px; font-size: 13.5px; line-height: 1.55; color: #a1a1aa; }
  code {
    background: rgba(255,255,255,0.08); padding: 2px 6px; border-radius: 6px;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12.5px; color: #e4e4e7;
  }
  .pill {
    display: inline-flex; align-items: center; gap: 7px; font-size: 12px; font-weight: 600;
    color: #34d399; background: rgba(52,211,153,0.12); border: 1px solid rgba(52,211,153,0.28);
    padding: 4px 10px; border-radius: 999px; margin-bottom: 16px;
  }
  .dot { width: 7px; height: 7px; border-radius: 50%; background: #34d399; }
</style>
</head>
<body>
  <div class="card">
    <div class="pill"><span class="dot"></span>Relay Online</div>
    <h1>NN Earshot Remote MCP</h1>
    <p>This relay connects cloud agents like Claude Duet to your local NN Earshot app on macOS over an encrypted tunnel.</p>
    <p>Meeting notes, transcripts, and OAuth tokens stay strictly on your Mac — nothing is stored in the cloud.</p>
    <p>Open <strong>NN Earshot → Settings → Agents</strong> and turn on <strong>Remote MCP</strong> to claim your personal <code>https://&lt;name&gt;.earshot.tv/mcp</code> URL.</p>
  </div>
</body>
</html>`;
}

function offlineHtml(slug) {
  const safe = slug.replace(/[^a-z0-9-]/g, "");
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>NN Earshot — Offline</title>
<style>
  :root { color-scheme: dark; }
  body {
    margin: 0; min-height: 100vh; display: flex; align-items: center; justify-content: center;
    background: #0d0e13; color: #f3f4f6;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif; padding: 24px;
  }
  .card {
    max-width: 420px; width: 100%; background: rgba(24,26,34,0.92);
    border: 1px solid rgba(255,255,255,0.1); border-radius: 16px; padding: 28px;
  }
  h1 { margin: 0 0 8px; font-size: 18px; }
  p { margin: 0; font-size: 13px; line-height: 1.5; color: #a1a1aa; }
  code { color: #e4e4e7; font-family: ui-monospace, Menlo, monospace; }
</style>
</head>
<body>
  <div class="card">
    <h1>NN Earshot is offline</h1>
    <p><code>${safe}.earshot.tv</code> is not currently connected. Open <strong>NN Earshot</strong> on your Mac and verify Remote MCP is enabled in <strong>Settings → Agents</strong>.</p>
  </div>
</body>
</html>`;
}

export class TunnelDO extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.pending = new Map();
    this.ctx.setWebSocketAutoResponse(
      new WebSocketRequestResponsePair('{"type":"ping"}', '{"type":"pong"}'),
    );
  }

  async fetch(request) {
    const url = new URL(request.url);
    const path = url.pathname;

    // Internal control endpoints called by the top-level Worker
    if (path === "/_internal/check" && request.method === "GET") {
      const record = await this.ctx.storage.get("tunnel");
      const online = this.ctx.getWebSockets("tunnel").length > 0;
      return jsonResp({ claimed: Boolean(record), online });
    }

    if (path === "/_internal/claim" && request.method === "POST") {
      const body = await request.json().catch(() => ({}));
      const slug = String(body.slug || "");
      const providedSecret = String(body.secret || "");
      const existing = await this.ctx.storage.get("tunnel");

      if (existing) {
        if (providedSecret) {
          const hash = await sha256Hex(providedSecret);
          if (constantTimeEq(hash, existing.secret_hash)) {
            return jsonResp({
              ok: true,
              reclaimed: true,
              slug,
              url: `https://${slug}.${APEX_DOMAIN}`,
              mcp_url: `https://${slug}.${APEX_DOMAIN}/mcp`,
              tunnel_secret: providedSecret,
            });
          }
        }
        return jsonResp(
          {
            ok: false,
            error: "slug_taken",
            message: `Subdomain "${slug}" is already claimed.`,
          },
          409,
        );
      }

      const secret = `esht_${toBase64Url(randomBytes(32))}`;
      const secretHash = await sha256Hex(secret);
      await this.ctx.storage.put("tunnel", {
        slug,
        secret_hash: secretHash,
        created_at: Date.now(),
      });
      return jsonResp(
        {
          ok: true,
          slug,
          url: `https://${slug}.${APEX_DOMAIN}`,
          mcp_url: `https://${slug}.${APEX_DOMAIN}/mcp`,
          tunnel_secret: secret,
        },
        201,
      );
    }

    if (path === "/_internal/release" && request.method === "DELETE") {
      const existing = await this.ctx.storage.get("tunnel");
      if (!existing) {
        return jsonResp({ ok: true, released: false });
      }
      const auth = request.headers.get("authorization") || "";
      const token = auth.toLowerCase().startsWith("bearer ")
        ? auth.slice(7).trim()
        : (request.headers.get("x-earshot-tunnel-secret") || "").trim();
      if (!token) {
        return jsonResp({ ok: false, error: "unauthorized" }, 401);
      }
      const hash = await sha256Hex(token);
      if (!constantTimeEq(hash, existing.secret_hash)) {
        return jsonResp({ ok: false, error: "forbidden" }, 403);
      }
      for (const ws of this.ctx.getWebSockets("tunnel")) {
        try {
          ws.close(1000, "released");
        } catch {}
      }
      await this.ctx.storage.delete("tunnel");
      return jsonResp({ ok: true, released: true });
    }

    // Outbound tunnel WebSocket connection from the user's Mac
    if (path === "/_earshot/tunnel") {
      if (request.headers.get("upgrade")?.toLowerCase() !== "websocket") {
        return new Response("Expected WebSocket upgrade", { status: 426 });
      }
      const existing = await this.ctx.storage.get("tunnel");
      if (!existing) {
        return jsonResp({ error: "tunnel_not_found" }, 404);
      }
      const secret = (
        request.headers.get("x-earshot-tunnel-secret") ||
        (request.headers.get("authorization") || "").replace(/^Bearer\s+/i, "")
      ).trim();
      if (!secret) {
        return jsonResp({ error: "missing_secret" }, 401);
      }
      const hash = await sha256Hex(secret);
      if (!constantTimeEq(hash, existing.secret_hash)) {
        return jsonResp({ error: "invalid_secret" }, 401);
      }

      // Accept new socket first, then close any stale socket from before Mac sleep/restart
      const previous = this.ctx.getWebSockets("tunnel");
      const pair = new WebSocketPair();
      const [client, server] = Object.values(pair);
      this.ctx.acceptWebSocket(server, ["tunnel"]);
      for (const old of previous) {
        try {
          old.close(1000, "replaced");
        } catch {}
      }
      try {
        server.send(JSON.stringify({ type: "ready", slug: existing.slug }));
      } catch {}

      return new Response(null, { status: 101, webSocket: client });
    }

    // External HTTPS traffic -> forward through the Mac's tunnel WebSocket
    const slug = request.headers.get("x-earshot-slug") || "";
    const sockets = this.ctx.getWebSockets("tunnel");
    if (sockets.length === 0) {
      if (request.method === "OPTIONS") {
        return new Response(null, { status: 204, headers: corsHeaders() });
      }
      const accept = (request.headers.get("accept") || "").toLowerCase();
      if (request.method === "GET" && accept.includes("text/html") && path === "/") {
        return new Response(offlineHtml(slug), {
          status: 503,
          headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" },
        });
      }
      return jsonResp(
        {
          error: "earshot_offline",
          message: "This Mac's NN Earshot app is currently offline or asleep.",
        },
        503,
      );
    }

    const ws = sockets[sockets.length - 1];
    let bodyBytes = new Uint8Array(0);
    if (request.method !== "GET" && request.method !== "HEAD") {
      const ab = await request.arrayBuffer();
      if (ab.byteLength > MAX_BODY_BYTES) {
        return jsonResp({ error: "payload_too_large" }, 413);
      }
      bodyBytes = new Uint8Array(ab);
    }

    const forwardHeaders = [];
    const allow = new Set([
      "authorization",
      "content-type",
      "accept",
      "mcp-session-id",
      "mcp-protocol-version",
      "origin",
      "user-agent",
    ]);
    for (const [k, v] of request.headers.entries()) {
      const kl = k.toLowerCase();
      if (allow.has(kl)) {
        forwardHeaders.push([kl, v]);
      }
    }
    const publicHost = `${slug}.${APEX_DOMAIN}`;
    forwardHeaders.push(["host", publicHost]);
    forwardHeaders.push(["x-forwarded-proto", "https"]);
    forwardHeaders.push(["x-forwarded-host", publicHost]);

    const id = crypto.randomUUID();
    const envelope = {
      type: "req",
      id,
      method: request.method,
      path: `${url.pathname}${url.search}`,
      headers: forwardHeaders,
      body_b64: bytesToBase64(bodyBytes),
    };

    const resPromise = new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error("timeout"));
      }, REQUEST_TIMEOUT_MS);
      this.pending.set(id, { resolve, reject, timer });
    });

    try {
      ws.send(JSON.stringify(envelope));
    } catch (err) {
      const p = this.pending.get(id);
      if (p) {
        clearTimeout(p.timer);
        this.pending.delete(id);
      }
      return jsonResp(
        { error: "tunnel_send_failed", message: String(err?.message || err) },
        502,
      );
    }

    let msg;
    try {
      msg = await resPromise;
    } catch (err) {
      const status = err?.message === "timeout" ? 504 : 503;
      return jsonResp(
        {
          error: err?.message === "timeout" ? "tunnel_timeout" : "earshot_offline",
          message:
            err?.message === "timeout"
              ? "NN Earshot on your Mac did not respond in time."
              : "Tunnel disconnected while handling request.",
        },
        status,
      );
    }

    const respHeaders = new Headers();
    if (Array.isArray(msg.headers)) {
      for (const pair of msg.headers) {
        if (Array.isArray(pair) && pair.length === 2) {
          const k = String(pair[0]);
          const kl = k.toLowerCase();
          if (kl === "content-length" || kl === "transfer-encoding" || kl === "connection") {
            continue;
          }
          respHeaders.append(k, String(pair[1]));
        }
      }
    }

    if (msg.sse) {
      respHeaders.set("Content-Type", "text/event-stream");
      respHeaders.set("Cache-Control", "no-cache");
      const encoder = new TextEncoder();
      const stream = new ReadableStream({
        start(controller) {
          controller.enqueue(encoder.encode(": earshot stream connected\n\n"));
        },
      });
      return new Response(stream, {
        status: Number(msg.status) || 200,
        headers: respHeaders,
      });
    }

    const respBody = base64ToBytes(msg.body_b64 || "");
    const status = Number(msg.status) || 200;
    if (status === 204 || status === 202 || status === 304) {
      return new Response(respBody.length > 0 ? respBody : null, {
        status,
        headers: respHeaders,
      });
    }
    return new Response(respBody, { status, headers: respHeaders });
  }

  async webSocketMessage(_ws, message) {
    if (typeof message !== "string") return;
    let parsed;
    try {
      parsed = JSON.parse(message);
    } catch {
      return;
    }
    if (parsed?.type === "res" && typeof parsed.id === "string") {
      const entry = this.pending.get(parsed.id);
      if (entry) {
        clearTimeout(entry.timer);
        this.pending.delete(parsed.id);
        entry.resolve(parsed);
      }
    }
  }

  async webSocketClose(ws) {
    try {
      ws.close();
    } catch {}
    if (this.ctx.getWebSockets("tunnel").length === 0) {
      for (const [id, entry] of this.pending.entries()) {
        clearTimeout(entry.timer);
        entry.reject(new Error("disconnected"));
        this.pending.delete(id);
      }
    }
  }

  async webSocketError(ws) {
    await this.webSocketClose(ws);
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const sub = extractSubdomain(url.hostname);

    // Subdomain traffic: route to that user's TunnelDO
    if (sub) {
      const check = validateSlug(sub);
      if (!check.ok) {
        return jsonResp({ error: "invalid_subdomain", message: check.reason }, 404);
      }
      const id = env.TUNNEL_DO.idFromName(check.slug);
      const stub = env.TUNNEL_DO.get(id);
      const forwarded = new Request(request, {
        headers: (() => {
          const h = new Headers(request.headers);
          h.set("x-earshot-slug", check.slug);
          return h;
        })(),
      });
      return stub.fetch(forwarded);
    }

    // Apex domain (earshot.tv) control plane & landing page
    if (request.method === "OPTIONS") {
      return new Response(null, { status: 204, headers: corsHeaders() });
    }

    if (url.pathname === "/health" && request.method === "GET") {
      return jsonResp({ ok: true, service: "earshot-relay", domain: APEX_DOMAIN });
    }

    if (url.pathname === "/api/tunnels/check" && request.method === "GET") {
      const raw = url.searchParams.get("slug") || "";
      const v = validateSlug(raw);
      if (!v.ok) {
        return jsonResp({
          slug: v.slug,
          valid: false,
          available: false,
          reason: v.reason,
        });
      }
      const stub = env.TUNNEL_DO.get(env.TUNNEL_DO.idFromName(v.slug));
      const res = await stub.fetch("https://internal/_internal/check");
      const info = await res.json();
      return jsonResp({
        slug: v.slug,
        valid: true,
        available: !info.claimed,
        online: Boolean(info.online),
        reason: info.claimed ? "Already claimed" : "",
      });
    }

    if (url.pathname === "/api/tunnels/claim" && request.method === "POST") {
      const body = await request.json().catch(() => ({}));
      const requested = String(body.slug || "").trim().toLowerCase();
      const existingSecret = String(body.secret || "").trim();

      if (requested) {
        const v = validateSlug(requested);
        if (!v.ok) {
          return jsonResp({ ok: false, error: "invalid_slug", message: v.reason }, 400);
        }
        const stub = env.TUNNEL_DO.get(env.TUNNEL_DO.idFromName(v.slug));
        return stub.fetch("https://internal/_internal/claim", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ slug: v.slug, secret: existingSecret }),
        });
      }

      // Auto-generate an unclaimed friendly slug
      for (let attempt = 0; attempt < 6; attempt++) {
        const candidate = generateFriendlySlug();
        const stub = env.TUNNEL_DO.get(env.TUNNEL_DO.idFromName(candidate));
        const res = await stub.fetch("https://internal/_internal/claim", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ slug: candidate }),
        });
        if (res.status === 201) {
          return res;
        }
      }
      return jsonResp(
        { ok: false, error: "allocation_failed", message: "Could not allocate a subdomain." },
        503,
      );
    }

    if (url.pathname.startsWith("/api/tunnels/") && request.method === "DELETE") {
      const raw = decodeURIComponent(url.pathname.slice("/api/tunnels/".length));
      const v = validateSlug(raw);
      if (!v.ok) {
        return jsonResp({ ok: false, error: "invalid_slug", message: v.reason }, 400);
      }
      const stub = env.TUNNEL_DO.get(env.TUNNEL_DO.idFromName(v.slug));
      return stub.fetch("https://internal/_internal/release", {
        method: "DELETE",
        headers: {
          authorization: request.headers.get("authorization") || "",
          "x-earshot-tunnel-secret": request.headers.get("x-earshot-tunnel-secret") || "",
        },
      });
    }

    if (url.pathname === "/" && request.method === "GET") {
      return new Response(landingHtml(), {
        status: 200,
        headers: { "Content-Type": "text/html; charset=utf-8" },
      });
    }

    return jsonResp({ error: "not_found" }, 404);
  },
};
