// Test user Stop, provider disconnect and focus loss over a real loopback socket.
// The native EARSHOT_TEST build replaces the microphone and window with fixed bytes.
import assert from "node:assert/strict";

for (const reason of ["stop", "disconnect", "switch"]) {
  let opened = 0, closed = 0;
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
        EARSHOT_DISCONNECT: reason === "disconnect" ? "1" : undefined,
        EARSHOT_SWITCH: reason === "switch" ? "1" : undefined,
      },
      stdout: "inherit", stderr: "inherit",
    });
    const deadline = setTimeout(() => child.kill(), 12000);
    const status = await child.exited;
    clearTimeout(deadline);
    assert.equal(status, 0);
    assert.equal(opened, 1);
    assert.equal(closed, 1);
    assert.deepEqual(events, ["session.update", "conversation.item.create", "input_audio_buffer.append"]);
  } finally {
    server.stop(true);
  }
}
console.log("Live session shutdown fixtures passed");
