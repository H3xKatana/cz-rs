# Cases for install.ps1. Runs inside the container that dev/test/install.sh starts.
$ErrorActionPreference = 'Stop'
$env:OS = 'Windows_NT'
$env:PROCESSOR_ARCHITECTURE = 'AMD64'
$env:LOCALAPPDATA = '/tmp/local app'

function Expect($name, $text, $script) {
    $said = try { (& $script) -join "`n" } catch { "threw: $_" }
    if (-not $said.Contains($text)) { throw "FAIL $name, does not say '$text':`n$said" }
}
$install = '/w/install/install.ps1'

Expect 'latest' 'ok cz-rs ' { & $install }
$default = Join-Path $env:LOCALAPPDATA 'Programs\cz-rs'
if ((Get-ChildItem $default).Name -ne 'cz-rs.exe') { throw 'FAIL latest, installs something else than cz-rs.exe' }
Expect 'PATH line' "SetEnvironmentVariable('Path', '$default;'" { & $install }
Expect 'pinned' 'installed in /tmp/my tools' { & $install -Version v0.1.0 -To '/tmp/my tools' }
Expect 'piped with options' 'installed in /tmp/piped' { & ([scriptblock]::Create((Get-Content -Raw $install))) -To /tmp/piped }
Expect 'piped to iex' 'ok cz-rs ' { Get-Content -Raw $install | Invoke-Expression }

Set-Content /tmp/piped/cz-rs.exe old
Expect 'damaged archive' 'threw: cz-rs-x86_64-pc-windows-msvc.zip does not match its checksum' { & $install -Version 0.1.1 -To /tmp/piped }
if ((Get-Content /tmp/piped/cz-rs.exe) -ne 'old') { throw 'FAIL damaged archive replaced the old file' }
Expect 'unlisted archive' 'threw: SHA256SUMS does not list' { & $install -Version 0.1.2 -To /tmp/none }
Expect 'missing version' 'threw: cannot download http://127.0.0.1:8000/download/v9.9.9/SHA256SUMS' { & $install -Version 9.9.9 -To /tmp/none }
$env:PROCESSOR_ARCHITECTURE = 'x86'
Expect 'unsupported system' "threw: no build for 'Windows_NT x86'" { & $install -To /tmp/none }
$env:PROCESSOR_ARCHITEW6432 = 'AMD64'
Expect '32-bit PowerShell' 'ok cz-rs ' { & $install }
if (Test-Path /tmp/none) { throw 'FAIL something refused was still installed' }
if (Get-ChildItem /tmp -Filter 'cz-rs-*') { throw 'FAIL temporary files are left' }
