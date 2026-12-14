$ErrorActionPreference = "Stop"
$dist = Resolve-Path "dist-windows"
$env:EARSHOT_DATA_DIR = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
$exe = Join-Path $dist "NN Earshot.exe"
$desktop = Join-Path $dist "desktop/Earshot.Desktop.exe"
try {
  $test = Start-Process -FilePath $desktop -ArgumentList "--test" -PassThru
  if (!$test.WaitForExit(30000) -or $test.ExitCode -ne 0) { throw "Windows desktop self-test failed ($($test.ExitCode))" }
  $reply = '{"jsonrpc":"2.0","method":"tools/list","id":1}' | & "$dist/earshot-mcp.exe" | ConvertFrom-Json
  if ($reply.result.tools.name -notcontains 'search_notes') { throw 'MCP did not list search_notes' }
  $app = Start-Process -FilePath $exe -WorkingDirectory $dist -PassThru
  $deadline = [DateTime]::UtcNow.AddSeconds(35)
  do {
    Start-Sleep -Milliseconds 300
    $app.Refresh()
    if ($app.HasExited) { throw "Earshot exited ($($app.ExitCode))" }
    $worker = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($app.Id) AND Name='Earshot.Desktop.exe'"
  } until (($app.MainWindowHandle -ne 0 -and $worker) -or [DateTime]::UtcNow -gt $deadline)
  if (!$worker -or !$app.MainWindowHandle -or !$app.Responding) { throw 'No responsive Earshot window with a live desktop companion' }
  Write-Host "Earshot window and desktop companion started. MCP and desktop self-tests passed."
} finally {
  if ($app -and !$app.HasExited) { $app.Kill(); $app.WaitForExit() }
  if (Test-Path $env:EARSHOT_DATA_DIR) { Remove-Item -Recurse -Force $env:EARSHOT_DATA_DIR }
}
