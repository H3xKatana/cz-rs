# Installs cz-rs and cz for this user on Windows. No administrator, no change to PATH or profiles.
#   .\install.ps1 [-Version 0.1.0] [-To <folder>]
# CZ_RS_RELEASES replaces the releases URL, for a mirror or a test.
param([string]$Version, [string]$To)

# Everything is in a function that throws, so `irm ... | iex` never closes the caller's window.
function Install-CzRs([string]$Version, [string]$To) {
    $ErrorActionPreference = 'Stop'
    # Windows PowerShell 5.1 is slow with a progress bar and may start without TLS 1.2.
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    # The second name is set in a 32-bit PowerShell on 64-bit Windows.
    $machine = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    # Windows on Arm runs x64 programs.
    if ($env:OS -ne 'Windows_NT' -or $machine -notin 'AMD64', 'ARM64') {
        throw "no build for '$($env:OS) $machine'. On Linux and macOS use install.sh. Elsewhere build it: cargo install --locked --git https://github.com/H3xKatana/cz-rs cz-rs"
    }
    if (-not $To) { $To = Join-Path $env:LOCALAPPDATA 'Programs\cz-rs' }
    $To = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($To)

    $archive = 'cz-rs-x86_64-pc-windows-msvc.zip'
    $releases = if ($env:CZ_RS_RELEASES) { $env:CZ_RS_RELEASES } else { 'https://github.com/H3xKatana/cz-rs/releases' }
    $Version = $Version -replace '^v', ''
    $url = if ($Version) { "$releases/download/v$Version" } else { "$releases/latest/download" }

    $work = Join-Path ([IO.Path]::GetTempPath()) "cz-rs-$([Guid]::NewGuid())"
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        $sums = Join-Path $work 'SHA256SUMS'
        $zip = Join-Path $work $archive
        try { Invoke-WebRequest -UseBasicParsing "$url/SHA256SUMS" -OutFile $sums }
        catch { throw "cannot download $url/SHA256SUMS. Check your network, and that the release exists: $releases" }
        $line = Get-Content $sums | Where-Object { ($_ -split '\s+\*?', 2)[1] -eq $archive } | Select-Object -First 1
        if (-not $line) { throw "SHA256SUMS does not list $archive, nothing was installed" }
        $want = ($line -split '\s+')[0]
        try { Invoke-WebRequest -UseBasicParsing "$url/$archive" -OutFile $zip }
        catch { throw "cannot download $url/$archive" }
        $got = (Get-FileHash -Algorithm SHA256 $zip).Hash
        if ($got -ne $want) {
            throw "$archive does not match its checksum, nothing was installed. Expected $want, got $got"
        }

        $new = Join-Path $work 'new'
        Expand-Archive $zip -DestinationPath $new
        $shown = & (Join-Path $new 'cz-rs.exe') --version
        if ($LASTEXITCODE -ne 0) { throw 'the downloaded cz-rs does not run here, nothing was installed' }
        New-Item -ItemType Directory -Force -Path $To | Out-Null
        foreach ($name in 'cz.exe', 'cz-rs.exe') {
            Copy-Item -Force (Join-Path $new $name) (Join-Path $To $name)
        }
    }
    finally { Remove-Item -Recurse -Force $work }
    Write-Output "ok $shown installed in $To"

    $found = (Get-Command cz-rs -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
    if ($found -ne (Join-Path $To 'cz-rs.exe')) {
        if ($found) { Write-Output "note: $found comes first on your PATH" }
        Write-Output 'Run this line to add it to your PATH, then open a new terminal:'
        Write-Output "  [Environment]::SetEnvironmentVariable('Path', '$To;' + [Environment]::GetEnvironmentVariable('Path', 'User'), 'User')"
    }
    Write-Output 'next: run cz-rs setup in a repository'
}

Install-CzRs -Version $Version -To $To
