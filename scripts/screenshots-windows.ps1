# Render the packaged Windows host with Exact's isolated test storage.
# Scenario fixtures are never loaded by the interactive app.
$ErrorActionPreference = 'Stop'
$env:EXACT_WINDOWS_BIN = (Resolve-Path 'dist-windows/NN Earshot.exe').Path
$env:EARSHOT_DATA_DIR = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
New-Item -ItemType Directory -Force windows-shots | Out-Null
try {
  bun exact.mjs agent windows --size 1280x800 --url '/?scenario=populated' 'clock data' 'screenshot windows-shots/home.png' 'tap nav-meetings' 'clock settle' 'screenshot windows-shots/meetings.png' 'tap meeting-row-F7982D60-2011-4EB4-B8F4-79B5077B4385' 'clock data' 'screenshot windows-shots/notes.png'
  if ($LASTEXITCODE) { throw 'Windows home and meeting captures failed' }
  bun exact.mjs agent windows --size 900x720 --url '/settings?scenario=populated' 'clock data' 'screenshot windows-shots/settings.png'
  if ($LASTEXITCODE) { throw 'Windows settings capture failed' }
} finally {
  if (Test-Path $env:EARSHOT_DATA_DIR) { Remove-Item -Recurse -Force $env:EARSHOT_DATA_DIR }
}
