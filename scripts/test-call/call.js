const $ = id => document.getElementById(id);
const primary = $("primary");
const repeat = $("repeat");
const end = $("end");
let call;

function show(phase, line, hint) {
  $("phase").textContent = phase;
  $("line").textContent = line;
  $("hint").textContent = hint;
}

async function get(path) {
  const response = await fetch(path);
  if (!response.ok) throw new Error("Could not load " + path);
  return response;
}

async function loadScript() {
  const lines = await (await get("/prompts")).json();
  $("script").replaceChildren(...lines.map(text => {
    const li = document.createElement("li");
    li.textContent = text;
    return li;
  }));
  return lines;
}

let prompts = loadScript().catch(() => null);

function leave(message) {
  const c = call;
  if (!c) return;
  call = null;
  clearInterval(c.timer);
  c.stream?.getTracks().forEach(track => track.stop());
  c.context.close();
  document.title = "Earshot test call";
  for (const id of ["mic", "remote"]) $(id).style.transform = "scaleX(0)";
  $("micState").textContent = "Mic off";
  $("voiceState").textContent = "Stopped";
  end.hidden = repeat.hidden = true;
  primary.disabled = false;
  primary.textContent = "Join again";
  if (message) show("Call interrupted", message, "Check Safari’s microphone permission and audio settings, then rejoin.");
  else show("Call ended", "Check your transcript.", "Stop Earshot if it’s still recording. Compare the two speakers with the script below.");
}

function meter(node, element) {
  const frames = new Float32Array(node.fftSize);
  return () => {
    node.getFloatTimeDomainData(frames);
    let energy = 0;
    for (const sample of frames) energy += sample * sample;
    const rms = Math.sqrt(energy / frames.length);
    element.style.transform = "scaleX(" + Math.min(1, rms * 9) + ")";
    return rms;
  };
}

async function join() {
  if (!navigator.mediaDevices?.getUserMedia || !window.AudioContext) {
    show("Audio unavailable", "Open this page in Safari.", "Use the local address on this Mac and allow microphone access.");
    return;
  }
  primary.disabled = true;
  primary.textContent = "Joining…";
  $("clock").textContent = "00:00";
  $("round").textContent = "";
  show("Joining", "Allow microphone access.", "Once you join, wait for Earshot to detect this window.");
  const c = call = { context: new AudioContext(), index: -1 };
  end.hidden = false;
  try {
    // Resume inside the click handler to satisfy Safari's playback policy.
    await c.context.resume();
    if (call !== c) return;
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    });
    if (call !== c) {
      stream.getTracks().forEach(track => track.stop());
      return;
    }
    c.stream = stream;
    stream.getAudioTracks()[0].onended = () => {
      if (call === c) leave("Microphone disconnected.");
    };
    document.title = "Meet - Earshot test call";
    show("Connected", "Start recording in Earshot.", "Accept Earshot’s meeting prompt, then start the script here. Keep this tab in front until Earshot detects it.");
    const input = c.context.createAnalyser();
    c.context.createMediaStreamSource(stream).connect(input);
    // Only the scripted voice reaches the speakers. The microphone ends at its analyser.
    c.output = c.context.createAnalyser();
    c.output.connect(c.context.destination);
    c.mic = meter(input, $("mic"));
    c.voice = meter(c.output, $("remote"));
    c.started = performance.now();
    c.timer = setInterval(() => tick(c), 50);
    primary.textContent = "Loading audio…";
    c.lines = await prompts;
    if (!c.lines) c.lines = await loadScript();
    c.audio = await Promise.all(c.lines.map(async (_, i) => {
      const wav = await (await get("/voice/" + i + ".wav")).arrayBuffer();
      return c.context.decodeAudioData(wav);
    }));
    if (call !== c) return;
    primary.textContent = "Start script";
    primary.disabled = false;
  } catch (error) {
    if (call === c) leave(error.name === "NotAllowedError" ? "Microphone access was blocked." : error.message);
  }
}

function play(c, index) {
  c.waiting = false;
  if (c.source) {
    c.source.onended = null;
    c.source.stop();
    c.source.disconnect();
    c.source = null;
  }
  if (index === c.audio.length) {
    c.index = -1;
    primary.textContent = "Run again";
    repeat.hidden = true;
    show("Script complete", "Both voices should be in Earshot.", "Check the last reply and the counting exercise. End the call to release the microphone.");
    return;
  }
  c.index = index;
  const source = c.source = c.context.createBufferSource();
  source.buffer = c.audio[index];
  source.connect(c.output);
  $("round").textContent = (index + 1) + " / " + c.lines.length;
  show("Sam speaking", c.lines[index], index === 3 ? "Talk over Sam now. Count from one to five." : "Answer after Sam finishes, or talk over the prompt.");
  repeat.hidden = false;
  primary.textContent = index + 1 === c.audio.length ? "Finish script" : "Next prompt";
  source.onended = () => {
    if (call !== c || c.source !== source) return;
    source.disconnect();
    c.source = null;
    c.waiting = true;
    c.ready = performance.now() + 350;
    c.spoken = 0;
    c.lastVoice = c.ready;
    show("Your turn", c.lines[index], "Speak, then pause to continue. You can also advance manually.");
  };
  source.start();
}

function tick(c) {
  if (call !== c) return;
  const now = performance.now();
  const seconds = Math.floor((now - c.started) / 1000);
  $("clock").textContent = [Math.floor(seconds / 60), seconds % 60].map(n => String(n).padStart(2, "0")).join(":");
  const speaking = c.mic() > 0.012;
  c.voice();
  $("micState").textContent = speaking ? "Speaking" : "Listening";
  $("voiceState").textContent = c.source ? "Playing" : "Waiting";
  if (!c.waiting || now < c.ready) return;
  if (speaking) {
    c.spoken++;
    c.lastVoice = now;
  }
  // Allow a manual skip in noisy rooms and advance on silence if nobody answers.
  if (now - c.lastVoice >= 1400 && (c.spoken >= 5 || now - c.ready >= 12000)) {
    play(c, c.index + 1);
  }
}

primary.onclick = () => call ? play(call, call.index + 1) : join();
repeat.onclick = () => play(call, call.index);
end.onclick = () => leave();
window.addEventListener("pagehide", () => leave());
