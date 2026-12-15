// Generate fixed phrases once. Safari plays the WAVs so Core Audio attributes
// them to the call app, instead of to a separate speech synthesis process.
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const prompts = [
  "Hi, it's Sam. Let's plan a weekend trip. Where would you like to go?",
  "I'll bring the blue backpack and two bottles of water. What will you pack?",
  "The train leaves at nine fifteen on Saturday morning. When should we meet at the station?",
  "Let's try talking at the same time. Count from one to five while I list our stops. Maple Street, Cedar Park, Ocean Avenue, and the ferry terminal.",
  "I found a picnic spot near the lighthouse. What should we have for lunch?",
  "The museum closes at four thirty. Would you rather visit the museum or take a walk along the beach?",
  "I'll book the tickets on Thursday. What will you take care of before we leave?",
  "Last question. What are you most looking forward to on this trip?",
];

const dir = mkdtempSync(join(tmpdir(), "earshot-test-call-"));
const files = new Map();
try {
  for (const [i, text] of prompts.entries()) {
    const path = join(dir, i + ".wav");
    const result = Bun.spawnSync(["/usr/bin/say", "-v", "Samantha", "-r", "155",
      "--file-format=WAVE", "--data-format=LEI16@22050", "-o", path, text]);
    if (!result.success) throw new Error(result.stderr.toString() || "Could not synthesize test audio");
    files.set('/voice/' + i + '.wav', await Bun.file(path).arrayBuffer());
  }
} finally {
  rmSync(dir, { recursive: true, force: true });
}

const server = Bun.serve({
  hostname: "127.0.0.1",
  port: Number(process.env.CALL_PORT ?? 47321),
  fetch(request) {
    const url = new URL(request.url);
    if (request.method !== "GET" && request.method !== "HEAD") {
      return new Response(null, { status: 405 });
    }
    const headers = {
      "Cache-Control": "no-store",
      "Content-Security-Policy": "default-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'",
      "Permissions-Policy": "microphone=(self), camera=()",
    };
    const path = url.pathname;
    if (path === "/prompts") return Response.json(prompts, { headers });
    if (path === "/" || path === "/call.js") {
      const file = path === "/" ? "index.html" : "call.js";
      return new Response(Bun.file(join(import.meta.dir, file)), { headers });
    }
    if (files.has(path)) {
      return new Response(files.get(path), { headers: { ...headers, "Content-Type": "audio/wav" } });
    }
    return new Response(null, { status: 404 });
  },
});
console.log("Earshot test call ready at " + server.url);
