# Install the latest omawall release on Windows (PowerShell 5.1+ and 7+).
# Usage: irm https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install.ps1 | iex
# Env:   OMAWALL_VERSION (default latest), OMAWALL_REPO (default yash1648/omawall)
$ErrorActionPreference = 'Stop'

if ([Net.ServicePointManager]::SecurityProtocol -band [Net.SecurityProtocolType]::Tls12 -eq 0) {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
}

$repo = if ($env:OMAWALL_REPO) { $env:OMAWALL_REPO } else { 'yash1648/omawall' }
$version = if ($env:OMAWALL_VERSION) { $env:OMAWALL_VERSION } else { 'latest' }
if ($version -ne 'latest' -and -not $version.StartsWith('v')) {
    $version = "v$version"
}

$asset = 'omawall-windows-x86_64.zip'
$base = "https://github.com/$repo/releases"
if ($version -eq 'latest') {
    $assetUrl = "$base/latest/download/$asset"
    $sumsUrl = "$base/latest/download/SHA256SUMS"
} else {
    $assetUrl = "$base/download/$version/$asset"
    $sumsUrl = "$base/download/$version/SHA256SUMS"
}

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("omawall-install-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

try {
    $zipPath = Join-Path $tmpDir $asset
    $sumsPath = Join-Path $tmpDir 'SHA256SUMS'

    Write-Host "Downloading omawall ($version)..."
    Invoke-WebRequest -Uri $assetUrl -OutFile $zipPath -UseBasicParsing
    Invoke-WebRequest -Uri $sumsUrl -OutFile $sumsPath -UseBasicParsing

    $sumsContent = Get-Content -Path $sumsPath -Raw
    $expectedHash = $null
    foreach ($line in ($sumsContent -split "`r?`n")) {
        if ($line -match '^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$') {
            if ($Matches[2] -eq $asset) {
                $expectedHash = $Matches[1].ToLowerInvariant()
                break
            }
        }
    }
    if (-not $expectedHash) {
        throw "Could not find $asset in SHA256SUMS"
    }

    $actualHash = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        throw "SHA256 mismatch for $asset (expected $expectedHash, got $actualHash)"
    }

    $installDir = Join-Path $env:LOCALAPPDATA 'Omawall\bin'
    New-Item -ItemType Directory -Force -Path $installDir | Out-Null
    Expand-Archive -Path $zipPath -DestinationPath $installDir -Force

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $userEntries = @()
    if ($userPath) {
        $userEntries = $userPath -split ';' | Where-Object { $_ -ne '' }
    }
    $inUserPath = $false
    foreach ($entry in $userEntries) {
        if ($entry.TrimEnd('\') -ieq $installDir.TrimEnd('\')) {
            $inUserPath = $true
            break
        }
    }
    if (-not $inUserPath) {
        $newUserPath = if ($userPath) { "$($userPath.TrimEnd(';'));$installDir" } else { $installDir }
        [Environment]::SetEnvironmentVariable('Path', $newUserPath, 'User')
    }

    $sessionEntries = ($env:PATH -split ';') | Where-Object { $_ -ne '' }
    $inSessionPath = $false
    foreach ($entry in $sessionEntries) {
        if ($entry.TrimEnd('\') -ieq $installDir.TrimEnd('\')) {
            $inSessionPath = $true
            break
        }
    }
    if (-not $inSessionPath) {
        $env:PATH = "$installDir;$env:PATH"
    }

    $programsDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
    if (Test-Path $programsDir) {
        $exePath = Join-Path $installDir 'omawall.exe'
        $shortcutPath = Join-Path $programsDir 'Omawall.lnk'
        $wsh = New-Object -ComObject WScript.Shell
        $shortcut = $wsh.CreateShortcut($shortcutPath)
        $shortcut.TargetPath = $exePath
        $shortcut.Arguments = 'gui'
        $shortcut.WorkingDirectory = $installDir
        $shortcut.Description = 'Omawall live wallpaper engine'
        $shortcut.IconLocation = "$exePath,0"
        $shortcut.Save()
    }

    Write-Host "Installed: $installDir\omawall.exe"
    Write-Host 'Next steps:'
    Write-Host '  omawall gui'
    Write-Host '  omawall autostart enable'
}
finally {
    Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
