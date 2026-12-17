// Test startup cancellation and live shutdown over a real loopback socket.
// The native EARSHOT_TEST build replaces the microphone and window with fixed bytes.
import assert from "node:assert/strict";

for (const reason of ["startup", "stop", "disconnect", "switch", "settings", "sleep", "resign", "deadline"]) {
  let opened = 0, closed = 0;
  let interruptStartup: () => void;
  const events: string[] = [];
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    fetch(request, server) {
      assert.equal(request.headers.get("authorization"), null);
      if (server.upgrade(request)) return;
      return new Response("", { status: 400 });
    },
    websocket: {
      open(ws) {
        opened++;
        ws.send(JSON.stringify({ type: "session.created" }));
      },
      message(ws, data) {
        const event = JSON.parse(String(data));
        events.push(event.type);
        if (event.type === "session.update") {
          assert.deepEqual(event.session.output_modalities, ["text"]);
          assert.deepEqual(event.session.tools, []);
          if (reason === "startup") {
            interruptStartup();
            return; // Hold the handshake open until the client cancels.
          }
          ws.send(JSON.stringify({ type: "session.updated" }));
        } else if (event.type === "conversation.item.create") {
          assert.equal(event.item.content[0].image_url, "data:image/png;base64,AQID");
        } else if (event.type === "input_audio_buffer.append") {
          assert.equal(event.audio, "YWI=");
          ws.send(JSON.stringify({ type: "response.output_text.delta", delta: "click Send" }));
          if (reason === "disconnect") setTimeout(() => ws.close(), 50);
        }
      },
      close() { closed++; },
    },
  });
  try {
    const child = Bun.spawn([Bun.argv[2], "-AskLive", "YES", "-AskOffline", "NO"], {
      env: {
        ...process.env,
        EARSHOT_LIVE_FIXTURE: String(server.port),
        EARSHOT_LIVE_END: reason,
      },
      stdin: "pipe",
      stdout: "inherit", stderr: "inherit",
    });
    interruptStartup = () => {
      child.stdin.write("!");
      child.stdin.end();
    };
    const deadline = setTimeout(() => child.kill(), 12000);
    const status = await child.exited;
    clearTimeout(deadline);
    assert.equal(status, 0, reason);
    assert.equal(opened, 1);
    assert.equal(closed, 1);
    assert.deepEqual(events, reason === "startup" ? ["session.update"] :
      ["session.update", "conversation.item.create", "input_audio_buffer.append"], reason);
  } finally {
    server.stop(true);
  }
}
console.log("Live session shutdown fixtures passed");
