// The waveform and examples are illustrations. No audio input is requested.
const canvas = document.querySelector('canvas')
const ctx = canvas.getContext('2d')
const demo = document.querySelector('#demo')
const buttons = [...demo.querySelectorAll('.modes button')]
const windows = demo.querySelectorAll('.window')
const captions = demo.querySelectorAll('.controls p')
const toggle = demo.querySelector('.controls button')
const dictated = document.querySelector('#dictated')
const phrase = dictated.textContent.trim()
const words = phrase.split(' ')
const call = demo.querySelector('.call')
const summary = document.querySelector('#summary')
const reduced = matchMedia('(prefers-reduced-motion: reduce)')
let paused = reduced.matches
let mode = 0
let elapsed = 0
let phase = 0
let width, height, paint

function resize() {
  const scale = Math.min(devicePixelRatio, 2)
  width = canvas.clientWidth
  height = canvas.clientHeight
  canvas.width = width * scale
  canvas.height = height * scale
  ctx.scale(scale, scale)
  paint = ctx.createLinearGradient(0, 0, width, 0)
  paint.addColorStop(0, '#ffc49060')
  paint.addColorStop(0.24, '#ff672c')
  paint.addColorStop(0.7, '#f65823')
  paint.addColorStop(1, '#fc9c5f')
  wave()
}

function wave() {
  ctx.clearRect(0, 0, width, height)
  ctx.fillStyle = paint
  const step = width < 530 ? 6 : 9
  const line = step * 0.5
  const bell = (x) => Math.exp(-x * x)
  ctx.beginPath()
  for (let x = line; x < width; x += step) {
    const t = x / width
    const envelope =
      0.13 * bell((t - 0.09) * 29) +
      0.55 * bell((t - 0.21) * 18) +
      0.29 * bell((t - 0.32) * 25) +
      0.4 * bell((t - 0.73) * 24) +
      0.72 * bell((t - 0.84) * 19) +
      0.25 * bell((t - 0.96) * 28)
    const amp = 0.63 + 0.23 * Math.sin(t * 91 + phase) + 0.14 * Math.sin(t * 232 - phase * 2)
    const h = line + height * (envelope + 0.09 * Math.min(t * 10, 1)) * amp
    ctx.roundRect(x, (height - h) / 2, line, h, line / 2)
  }
  ctx.fill()
}

// Native geometry and motion come from macos_hud_draw.rs and hud_anim.rs.
// Choreograph the camera separately, so zooming never reflows a transcript.
const focusLayer = demo.querySelector('.focus')
const hud = demo.querySelector('.hud')
const speech = hud.querySelector('.speech')
const drawer = hud.querySelector('.drawer')
const spinner = hud.querySelector('.spinner')
const bars = [...hud.querySelectorAll('.meter i')]
const pointer = demo.querySelector('.pointer')
const action = hud.querySelector('.record-action')
const recordDot = hud.querySelector('.record-dot')
const callTitle = hud.querySelector('.call-info strong')
const callDetail = hud.querySelector('.call-info span')
const commandCaption = demo.querySelector('#command-caption')
const commandApp = demo.querySelector('#command-app')
const notebook = demo.querySelector('.notebook')
const commandScenes = [
  { start: 0, release: 2.4, say: 'Open Safari', result: 'Opened Safari', app: 'Safari' },
  {
    start: 5.6,
    release: 5.8,
    say: 'Add a command to open Notes when I say I have an idea',
    result: 'Added “Open Notes” · say “I have an idea”',
  },
  { start: 15, release: 2.6, say: 'I have an idea', result: 'Open Notes', app: 'Notes' },
]
const stillFrames = [8400, 13300, 4600]
const meterWeights = [0.4, 0.7, 1, 0.65, 0.35]
const durations = [10, 21, 13]
// The clips switch speakers at 6.75s. Stop only after Alex finishes replying.
const callTiming = { record: 2.4, reply: 6.75, stop: 8.35, end: 9, notes: 9.8 }

for (let i = 0; i < 12; i++) {
  const spoke = spinner.appendChild(document.createElement('i'))
  spoke.style.transform = 'rotate(' + i * 30 + 'deg)'
  spoke.style.opacity = Math.max(0.18, 1 - ((12 - i) % 12) / 12)
}

const clamp = (x) => Math.min(1, Math.max(0, x))
function ease(t, start, end) {
  const u = clamp((t - start) / (end - start))
  return u < 0.5 ? 4 * u * u * u : 1 - 4 * (1 - u) ** 3
}
function setText(node, text) {
  if (node.textContent !== text) node.textContent = text
}

function overlay(state, label, available, added) {
  const command = state === 'command'
  const listening = command || state === 'listen'
  const maxWidth = Math.min(480, available)
  const waiting = label === 'Listening…'
  hud.classList.toggle('waiting', waiting)
  hud.classList.remove('expanded', 'added')
  setText(speech, label)
  const reserve = listening ? (command ? 147 : 71) : added ? 120 : state === 'done' ? 64 : 62
  const minimum = listening ? 136 : state === 'done' ? 150 : 130
  const width = speech.offsetWidth + reserve
  const expanded = listening && width > maxWidth
  hud.style.width = Math.min(maxWidth, Math.max(minimum, width)) + 'px'
  hud.classList.toggle('added', added)
  hud.classList.toggle('expanded', expanded)
  if (expanded) {
    setText(drawer, label)
    setText(speech, (command ? '' : 'Dictating · ') + label.split(' ').length + ' words')
  }
}

function meetingPill(state, t, compact) {
  const detected = state === 'call'
  setText(callTitle, detected ? 'Zoom call detected' : 'Zoom call')
  const seconds = Math.floor(t - callTiming.record)
  const speaker = call.classList.contains('reply') ? 'Your mic and the call audio' : 'Maya Chen speaking'
  const detail = detected
    ? compact
      ? 'Record and summarize it?'
      : "Record and summarize it? Let others know you're transcribing."
    : state === 'recording'
      ? '00:0' + seconds + ' · ' + speaker
      : 'Claude is writing notes…'
  setText(callDetail, detail)
  setText(action, detected ? 'Record' : 'Stop')
  recordDot.style.opacity = 0.725 + 0.275 * Math.cos(((t - callTiming.record) * Math.PI) / 0.9)

  // Simulate clicks on the two controls inside the recording pill.
  const until = (detected ? callTiming.record : callTiming.stop) - t
  const approach = 1 - ease(until, 0.2, 1.1)
  pointer.style.opacity = state === 'summarizing' ? 0 : clamp(approach * 3)
  pointer.style.transform = 'translate(' + (approach - 1) * 90 + 'px,' + (approach - 1) * 60 + 'px)'
  action.style.filter = until < 0.13 ? 'brightness(.76)' : ''
}

// Use the same clock as the recording pill. Keep posters until the call is visible.
const participants = call.querySelectorAll('video')
// Catch up after a slow initial download or a stalled connection.
for (const video of participants) {
  video.addEventListener('playing', () => {
    const time = elapsed / 1000
    if (playingCall && Math.abs(video.currentTime - time) > 0.2) video.currentTime = time
  })
}
let playingCall = false
function syncParticipants() {
  const playing = mode === 2 && elapsed < callTiming.end * 1000 && demoVisible && !document.hidden && !paused
  if (playing === playingCall) return
  playingCall = playing
  for (const video of participants) {
    if (!playing) {
      video.pause()
      continue
    }
    video.muted = true
    video.currentTime = elapsed / 1000
    video.play().catch(() => {
      // A browser that blocks autoplay can still display the original portrait.
    })
  }
}
document.addEventListener('visibilitychange', syncParticipants)

let previousCaption = ''
function render() {
  const position = elapsed / 1000
  const meeting = mode === 2
  const command = mode === 1
  const sceneIndex = command ? commandScenes.findLastIndex((item) => item.start <= position) : -1
  const scene = commandScenes[sceneIndex]
  const creating = command && !scene.app
  const t = position - (scene?.start ?? 0)
  const sceneEnd = command ? commandScenes[sceneIndex + 1]?.start : undefined
  const duration = (sceneEnd ?? durations[mode]) - (scene?.start ?? 0)
  const available = focusLayer.clientWidth
  buttons[mode].style.setProperty('--played', position / durations[mode])
  if (command) {
    const notes = scene.app === 'Notes'
    if (notebook.hidden === notes) notebook.hidden = !notes
    windows[1].classList.toggle('show-notes', notes)
    setText(commandApp, notes ? 'Notes' : 'Safari')
    setText(commandCaption, notes ? 'again and say “' + scene.say + '” to open Notes.' : 'and say “' + scene.say + '.”')
  }
  const compact = meeting && available < 460
  hud.classList.toggle('compact', compact)
  const release = scene?.release ?? 5.6
  const finished = meeting ? callTiming.notes : release + 0.65
  const listening = !meeting && t < release
  const state = meeting
    ? t < callTiming.record
      ? 'call'
      : t < callTiming.stop
        ? 'recording'
        : 'summarizing'
    : listening
      ? command
        ? 'command'
        : 'listen'
      : command && t >= finished
        ? 'done'
        : 'processing'
  const exitTime = command ? duration - 0.4 : finished
  const still = reduced.matches && paused
  demo.classList.toggle('listening', listening)

  if (mode === 0) setText(dictated, t >= finished ? phrase : '')
  if (meeting) {
    syncParticipants()
    const revealNotes = ease(t, finished, finished + 0.48)
    call.classList.toggle('reply', t >= callTiming.reply)
    call.style.opacity = 1 - ease(t, callTiming.end - 0.45, callTiming.end)
    summary.style.opacity = revealNotes
    summary.style.translate = reduced.matches ? '' : '0 ' + (1 - revealNotes) * 22 + 'px'
  }

  // Follow the HUD, then move the focus back to the app at the moment of action.
  const zoomOut = creating ? duration - 0.9 : command ? finished : meeting ? callTiming.stop : 4.6
  const zoom = reduced.matches ? 0 : ease(t, 0.15, 1.05) * (1 - ease(t, zoomOut, zoomOut + 0.85))
  const pullBack = meeting
    ? 1 - 0.85 * ease(t, callTiming.record, 3.2) * (1 - ease(t, callTiming.reply, callTiming.stop - 0.3))
    : 1
  const cameraWidth = creating ? 496 : scene?.app === 'Notes' ? 270 : command || compact ? 240 : 480
  const maxZoom = Math.min(command ? 1.85 : 1.42, available / cameraWidth)
  const scale = 1 + Math.max(0, maxZoom - 1) * zoom * pullBack
  const lift = command ? 158 : meeting ? 0 : 15
  const move = creating && reduced.matches ? 1 : zoom
  focusLayer.style.transform = 'translate(-50%,' + -move * lift + 'px) scale(' + scale + ')'
  // Stay on the Mac HUD as it saves the phrase. Notes opens on the next invocation.
  const appear = creating ? 0 : command && !still ? ease(t, finished, finished + 0.55) : 1
  const push = reduced.matches
    ? 0
    : ease(t, finished - 0.2, finished + 0.65) * (1 - ease(t, duration - 1.4, duration - 0.35))
  const win = windows[mode]
  const fadeIn = still || command ? 1 : ease(t, 0, 0.35)
  const windowVisibility = meeting ? Math.max(Number(call.style.opacity), Number(summary.style.opacity)) : 1
  win.style.opacity =
    windowVisibility * appear * fadeIn * (still ? 1 : 1 - ease(t, duration - 0.45, duration))
  win.style.scale = 1 - 0.18 * (1 - appear) + Math.min(0.12, available / win.offsetWidth - 1) * push
  win.style.translate = '0 ' + (26 * (1 - appear) + 18 * push) + 'px'

  hud.hidden = t >= exitTime + 0.16
  if (hud.hidden) {
    previousCaption = ''
    return
  }
  const enter = ease(t, 0, 0.22)
  const exit = ease(t, exitTime, exitTime + 0.16)
  const spring = Math.min(t / 0.22, 1)
  const bounce = 1 - 0.16 * Math.exp(-4.6 * spring) * (Math.cos(7.1 * spring) + 0.65 * Math.sin(7.1 * spring))
  hud.style.opacity = clamp(t / 0.11) * (1 - exit)
  hud.style.transform =
    'translateY(' + (10 * (1 - enter) + 8 * exit) + 'px) scale(' + (bounce - 0.1 * exit) + ')'
  if (hud.dataset.state !== state) hud.dataset.state = state
  spinner.style.transform = 'rotate(' + Math.floor(t * 12) * 30 + 'deg)'
  if (meeting) {
    meetingPill(state, t, compact)
    return
  }

  let label = 'Listening…'
  if (!listening) {
    label = command ? (t < finished ? 'Working…' : scene.result) : 'Writing…'
  } else if (t >= 0.55) {
    const transcript = command ? scene.say.split(' ') : words
    const speakingTime = command ? release - 1.25 : 4.2
    label = transcript.slice(0, Math.ceil(((t - 0.54) * transcript.length) / speakingTime)).join(' ')
  }
  const key = state + label + available
  if (previousCaption !== key) {
    overlay(state, label, available, creating && state === 'done')
    previousCaption = key
  }
  const level = t < 0.55 ? 0.08 : 0.56 + 0.24 * Math.sin(t * 15) + 0.2 * Math.cos(t * 23)
  bars.forEach((bar, i) => {
    bar.style.height = 4 + 16 * meterWeights[i] * level + 'px'
  })
}
function select(index) {
  if (playingCall && index === 2) {
    for (const video of participants) video.currentTime = 0
  }
  mode = index
  buttons.forEach((button, i) => {
    button.setAttribute('aria-pressed', i === index)
    windows[i].hidden = captions[i].hidden = i !== index
  })
  hud.classList.remove('expanded', 'waiting', 'added')
  hud.classList.toggle('meeting', mode === 2)
  hud.style.width = ''
  pointer.style.opacity = 0
  previousCaption = ''
  elapsed = paused ? stillFrames[mode] : 0
  syncParticipants()
  render()
}

function syncControls() {
  toggle.setAttribute('aria-label', paused ? 'Play animations' : 'Pause animations')
  toggle.querySelector('use').setAttribute('href', paused ? '#play' : '#pause')
}

buttons.forEach((button, i) => button.addEventListener('click', () => select(i)))
document.querySelector('.watch').addEventListener('click', () => select(0))
toggle.addEventListener('click', () => {
  paused = !paused
  syncControls()
  syncParticipants()
  if (!paused) {
    if (reduced.matches) select(mode)
    start()
  }
})
reduced.addEventListener('change', () => {
  paused = reduced.matches
  select(mode)
  syncControls()
  start()
})

let heroVisible = false
let demoVisible = false
let frame, previous
function animate(now) {
  frame = null
  if (paused || (!heroVisible && !demoVisible)) return
  const delta = Math.min(now - previous, 100)
  if (delta >= 1000 / 30) {
    previous = now
    if (heroVisible) {
      phase += delta * 0.0019
      wave()
    }
    if (demoVisible) {
      elapsed += delta
      if (elapsed >= durations[mode] * 1000) select((mode + 1) % buttons.length)
      else render()
    }
  }
  frame = requestAnimationFrame(animate)
}
function start() {
  if (paused || frame) return
  previous = performance.now()
  frame = requestAnimationFrame(animate)
}
new ResizeObserver(resize).observe(canvas)
new ResizeObserver(render).observe(focusLayer.parentElement)
const features = document.querySelector('#features')
const reveal = new IntersectionObserver(
  ([entry]) => {
    if (entry.isIntersecting) {
      features.classList.add('revealed')
      reveal.disconnect()
    }
  },
  { threshold: 0.2 },
)
reveal.observe(features)

const observer = new IntersectionObserver((entries) => {
  for (const entry of entries) {
    if (entry.target === canvas) heroVisible = entry.isIntersecting
    else demoVisible = entry.isIntersecting
  }
  syncParticipants()
  start()
})
observer.observe(canvas)
observer.observe(demo.querySelector('.example'))
select(location.hash === '#meeting-notes' ? 2 : 0)
syncControls()

// The only user input accepted for install links is a managed Earshot endpoint.
// Never store it, send it to the website, or include OAuth credentials.
const installer = document.querySelector('#connect-agent')
const manualSetup = installer.querySelector('#manual-setup')
function showLinkedGuide() {
  if (location.hash === '#remote-mcp') {
    manualSetup.open = true
    document.querySelector('#remote-mcp').scrollIntoView()
  }
}
window.addEventListener('hashchange', showLinkedGuide)
showLinkedGuide()
const agents = [...installer.querySelectorAll('[data-agent]')]
const tunnel = installer.querySelector('#tunnel')
const remoteActions = installer.querySelector('#remote-actions')
const remoteLink = installer.querySelector('#remote-install')
const remoteCommand = installer.querySelector('#remote-command')
const localLink = installer.querySelector('#editor-install')
const helper = '/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp'

function editorLink(agent, endpoint) {
  const name = endpoint ? 'earshot-remote' : 'earshot'
  const config = endpoint ? { url: endpoint } : { command: helper }
  if (agent === 'cursor') {
    const encoded = encodeURIComponent(btoa(JSON.stringify(config)))
    return `cursor://anysphere.cursor-deeplink/mcp/install?name=${name}&config=${encoded}`
  }
  return (
    'vscode:mcp/install?' +
    encodeURIComponent(JSON.stringify({ name, type: endpoint ? 'http' : 'stdio', ...config }))
  )
}

function configureInstaller(selected) {
  const agent = selected.dataset.agent
  const label = selected.textContent
  const plugin = agent === 'claude' || agent === 'codex'
  const editor = agent === 'cursor' || agent === 'vscode'
  for (const button of agents) button.setAttribute('aria-pressed', button === selected)
  installer.querySelector('#web-help').hidden = agent !== 'web'
  installer.querySelector('#local-intro').hidden = agent === 'web'
  installer.querySelector('#plugin-help').hidden = !plugin
  installer.querySelector('#desktop-help').hidden = agent !== 'desktop'
  installer.querySelector('#editor-help').hidden = !editor
  if (plugin) {
    installer.querySelector('#plugin-help .download').textContent = 'Download offline ZIP'
    const verb = agent === 'claude' ? 'install' : 'add'
    installer.querySelector('#plugin-command').textContent =
      `${agent} plugin marketplace add noisyneighborstudio/earshot && ${agent} plugin ${verb} earshot@noisyneighbor-earshot`
  }
  if (editor) {
    localLink.href = editorLink(agent)
    localLink.textContent = 'Install in ' + label
  }
  configureTunnel()
}

function configureTunnel() {
  const selected = agents.find((button) => button.getAttribute('aria-pressed') === 'true')
  const agent = selected.dataset.agent
  const url = tunnel.value.trim()
  const valid =
    /^https:\/\/[a-z0-9][a-z0-9-]{1,38}[a-z0-9]\.earshot\.tv\/mcp$/.test(url) && !url.includes('--')
  remoteActions.hidden = !valid
  remoteLink.removeAttribute('href')
  remoteCommand.textContent = ''
  tunnel.setAttribute('aria-invalid', Boolean(url && !valid))
  installer.querySelector('#tunnel-error').textContent =
    url && !valid ? 'Paste the complete HTTPS URL from Copy URL, ending in /mcp.' : ''
  if (!valid) return
  const editor = agent === 'cursor' || agent === 'vscode'
  remoteLink.hidden = !editor
  remoteCommand.parentElement.hidden = editor || agent === 'desktop' || agent === 'web'
  if (editor) {
    remoteLink.href = editorLink(agent, url)
    remoteLink.textContent = 'Connect ' + selected.textContent
  } else if (agent === 'codex') {
    remoteCommand.textContent = `codex mcp add earshot-remote --url ${url}`
  } else if (agent === 'claude') {
    remoteCommand.textContent = `claude mcp add --scope user --transport http earshot-remote ${url}`
  }
  const next = {
    web: 'In Claude, add a custom web connector using the URL above. Choose OAuth and automatic registration if prompted.',
    desktop:
      'In Claude, open Customize → Connectors and add a custom web connector. Paste the URL and choose OAuth with automatic registration if asked.',
    claude: 'Run the command, then open /mcp in Claude Code and authenticate earshot-remote.',
    codex: 'Run the command. If sign-in doesn’t start, run codex mcp login earshot-remote.',
  }
  installer.querySelector('#remote-help').textContent =
    (next[agent] || 'Review the server in your editor and connect with OAuth.') +
    ' Enter the Access Code only on the Earshot authorization page.'
}

agents.forEach((button) => button.addEventListener('click', () => configureInstaller(button)))
tunnel.addEventListener('input', configureTunnel)
installer.querySelectorAll('.command-copy button').forEach((button) => {
  button.addEventListener('click', async () => {
    const code = button.previousElementSibling
    try {
      await navigator.clipboard.writeText(code.textContent)
      button.textContent = 'Copied'
    } catch {
      window.getSelection().selectAllChildren(code)
      button.textContent = 'Selected'
    }
    setTimeout(() => {
      button.textContent = 'Copy'
    }, 1800)
  })
})
configureInstaller(agents[0])

const setupGuide = document.querySelector('#first-run')
document.querySelectorAll('a.button[href$=".zip"]').forEach((link) => {
  link.addEventListener('click', () => setupGuide.showModal())
})
setupGuide.querySelector('a').addEventListener('click', () => setupGuide.close())
