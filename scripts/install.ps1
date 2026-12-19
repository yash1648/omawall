# Install or uninstall the omawall release on Windows (PowerShell 5.1+ and 7+).
# Install:   irm https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install.ps1 | iex
# Uninstall: $env:OMAWALL_UNINSTALL = "1"; irm https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install.ps1 | iex
#            .\install.ps1 -Uninstall [-Purge]
# Env:       OMAWALL_VERSION (default latest), OMAWALL_REPO (default yash1648/omawall),
#            OMAWALL_UNINSTALL (0 or 1), OMAWALL_PURGE (0 or 1)
param(
    [switch]$Uninstall,
    [switch]$Purge
)

$ErrorActionPreference = 'Stop'

$doUninstall = $Uninstall.IsPresent -or ($env:OMAWALL_UNINSTALL -eq '1')
$doPurge = $Purge.IsPresent -or ($env:OMAWALL_PURGE -eq '1')
if ($doPurge -and -not $doUninstall) {
    throw '-Purge (or OMAWALL_PURGE=1) requires -Uninstall (or OMAWALL_UNINSTALL=1).'
}

if ($doUninstall) {
    $installDir = Join-Path $env:LOCALAPPDATA 'Omawall\bin'
    $exePath = Join-Path $installDir 'omawall.exe'
    if (Test-Path $exePath) {
        $prevPref = $ErrorActionPreference
        $ErrorActionPreference = 'SilentlyContinue'
        try {
            & $exePath autostart disable *> $null
            & $exePath stop *> $null
        } catch {
        } finally {
            $ErrorActionPreference = $prevPref
        }
    }

    $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    if (Test-Path $runKey) {
        Remove-ItemProperty -Path $runKey -Name 'Omawall' -ErrorAction SilentlyContinue
    }

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if ($userPath) {
        $filtered = ($userPath -split ';') | Where-Object {
            $_ -ne '' -and ($_.TrimEnd('\') -ine $installDir.TrimEnd('\'))
        }
        [Environment]::SetEnvironmentVariable('Path', ($filtered -join ';'), 'User')
    }
    if ($env:PATH) {
        $sessionFiltered = ($env:PATH -split ';') | Where-Object {
            $_ -ne '' -and ($_.TrimEnd('\') -ine $installDir.TrimEnd('\'))
        }
        $env:PATH = $sessionFiltered -join ';'
    }

    if (Test-Path $installDir) {
        Remove-Item -Path $installDir -Recurse -Force -ErrorAction SilentlyContinue
    }
    $omawallLocalRoot = Join-Path $env:LOCALAPPDATA 'Omawall'
    if ((Test-Path $omawallLocalRoot) -and -not (Get-ChildItem -Path $omawallLocalRoot -Force | Select-Object -First 1)) {
        Remove-Item -Path $omawallLocalRoot -Force -ErrorAction SilentlyContinue
    }

    $shortcutPath = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Omawall.lnk'
    if (Test-Path $shortcutPath) {
        Remove-Item -Path $shortcutPath -Force -ErrorAction SilentlyContinue
    }

    Write-Host "Uninstalled: $exePath"
    if ($doPurge) {
        $configDir = Join-Path $env:APPDATA 'omawall'
        $cacheDir = Join-Path $env:LOCALAPPDATA 'omawall'
        if (Test-Path $configDir) {
            Remove-Item -Path $configDir -Recurse -Force -ErrorAction SilentlyContinue
        }
        if (Test-Path $cacheDir) {
            Remove-Item -Path $cacheDir -Recurse -Force -ErrorAction SilentlyContinue
        }
        Write-Host "Purged config ($configDir) and cache ($cacheDir)."
    } else {
        Write-Host 'Preserved user config and wallpapers (pass -Purge or $env:OMAWALL_PURGE="1" to remove config/cache).'
    }
    return
}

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
