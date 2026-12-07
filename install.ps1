<#
.SYNOPSIS
    Korr Windows PowerShell installer.

.DESCRIPTION
    Downloads the prebuilt korr-x86_64-pc-windows-msvc.zip archive and SHA256SUMS
    from GitHub Releases, verifies the SHA256 checksum before expanding, installs
    korr.exe into <Prefix>\bin, adds it to the User PATH if missing, and verifies
    the installed binary with `korr.exe --version`.

.EXAMPLE
    irm https://raw.githubusercontent.com/alhussein-jamil/Korr/master/install.ps1 | iex

.EXAMPLE
    .\install.ps1 -Version v0.2.0 -Prefix "$env:USERPROFILE\.korr"

.EXAMPLE
    .\install.ps1 -Uninstall
#>
[CmdletBinding()]
param(
    [string]$Prefix = '',
    [string]$Version = 'latest',
    [switch]$Uninstall
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$Repo = 'alhussein-jamil/Korr'
$AssetName = 'korr-x86_64-pc-windows-msvc.zip'
$BinaryName = 'korr.exe'

if ([string]::IsNullOrWhiteSpace($Prefix)) {
    $localAppData = $env:LOCALAPPDATA
    if ([string]::IsNullOrWhiteSpace($localAppData)) {
        $localAppData = [Environment]::GetFolderPath('LocalApplicationData')
    }
    if ([string]::IsNullOrWhiteSpace($localAppData)) {
        $localAppData = Join-Path $HOME 'AppData\Local'
    }
    $Prefix = Join-Path $localAppData 'korr'
}

$binDir = Join-Path $Prefix 'bin'
$binPath = Join-Path $binDir $BinaryName

function Normalize-PathEntry {
    param([string]$Entry)
    return $Entry.Trim().TrimEnd('\', '/').ToLowerInvariant()
}

if ($Uninstall) {
    if (Test-Path -LiteralPath $binPath) {
        Remove-Item -LiteralPath $binPath -Force
        Write-Host "Removed $binPath"
    } else {
        Write-Host "korr.exe not found in $binDir"
    }

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not [string]::IsNullOrWhiteSpace($userPath)) {
        $normBin = Normalize-PathEntry $binDir
        $parts = $userPath -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
        $filtered = @($parts | Where-Object { (Normalize-PathEntry $_) -ne $normBin })
        if ($filtered.Count -ne $parts.Count) {
            [Environment]::SetEnvironmentVariable('Path', ($filtered -join ';'), 'User')
            Write-Host "Removed $binDir from User PATH"
        }
    }
    exit 0
}

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
} catch {
    # Ignore on platforms where SecurityProtocol is managed automatically.
}

if ($Version -eq 'latest') {
    $baseUrl = "https://github.com/$Repo/releases/latest/download"
} else {
    $baseUrl = "https://github.com/$Repo/releases/download/$Version"
}

$archiveUrl = "$baseUrl/$AssetName"
$sumsUrl = "$baseUrl/SHA256SUMS"

Write-Host 'Korr Windows installer'
Write-Host "  version : $Version"
Write-Host "  prefix  : $Prefix"
Write-Host "  binDir  : $binDir"

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("korr-install-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

try {
    $archivePath = Join-Path $tmpDir $AssetName
    $sumsPath = Join-Path $tmpDir 'SHA256SUMS'
    $extractDir = Join-Path $tmpDir 'extract'

    Write-Host "Downloading $AssetName..."
    Invoke-WebRequest -Uri $archiveUrl -OutFile $archivePath -UseBasicParsing

    Write-Host 'Downloading SHA256SUMS...'
    Invoke-WebRequest -Uri $sumsUrl -OutFile $sumsPath -UseBasicParsing

    $expectedHash = $null
    foreach ($line in (Get-Content -LiteralPath $sumsPath)) {
        if ($line -match '^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$') {
            $entryHash = $Matches[1].ToLowerInvariant()
            $entryFile = [System.IO.Path]::GetFileName($Matches[2].Trim())
            if ($entryFile -eq $AssetName) {
                $expectedHash = $entryHash
                break
            }
        }
    }

    if ([string]::IsNullOrWhiteSpace($expectedHash)) {
        throw "SHA256SUMS does not contain an entry for $AssetName"
    }

    $actualHash = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        throw "SHA256 checksum mismatch for $AssetName (expected $expectedHash, got $actualHash)"
    }
    Write-Host "Verified SHA256 checksum ($AssetName)"

    New-Item -ItemType Directory -Force -Path $extractDir | Out-Null
    Expand-Archive -LiteralPath $archivePath -DestinationPath $extractDir -Force

    $extractedBin = Join-Path $extractDir $BinaryName
    if (-not (Test-Path -LiteralPath $extractedBin)) {
        $found = Get-ChildItem -LiteralPath $extractDir -Filter $BinaryName -File -Recurse | Select-Object -First 1
        if ($null -eq $found) {
            throw "Archive $AssetName did not contain $BinaryName"
        }
        $extractedBin = $found.FullName
    }

    New-Item -ItemType Directory -Force -Path $binDir | Out-Null
    Copy-Item -LiteralPath $extractedBin -Destination $binPath -Force

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $normBin = Normalize-PathEntry $binDir
    $existingEntries = @()
    if (-not [string]::IsNullOrWhiteSpace($userPath)) {
        $existingEntries = @($userPath -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
    }

    $alreadyInUserPath = $false
    foreach ($entry in $existingEntries) {
        if ((Normalize-PathEntry $entry) -eq $normBin) {
            $alreadyInUserPath = $true
            break
        }
    }

    if (-not $alreadyInUserPath) {
        $newUserPath = (@($existingEntries) + $binDir) -join ';'
        [Environment]::SetEnvironmentVariable('Path', $newUserPath, 'User')
        Write-Host "Added $binDir to User PATH"
    }

    $sessionEntries = @($env:Path -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
    $alreadyInSession = $false
    foreach ($entry in $sessionEntries) {
        if ((Normalize-PathEntry $entry) -eq $normBin) {
            $alreadyInSession = $true
            break
        }
    }
    if (-not $alreadyInSession) {
        $env:Path = "$binDir;$env:Path"
    }

    $verOutput = & "$binPath" --version
    if ($LASTEXITCODE -ne 0) {
        throw "$binPath --version exited with code $LASTEXITCODE"
    }

    Write-Host "Installed $binPath ($verOutput)"
    Write-Host ''
    Write-Host 'Get started:'
    Write-Host '  korr doctor'
    Write-Host '  korr new hello; cd hello; korr test; korr run'
} finally {
    if (Test-Path -LiteralPath $tmpDir) {
        Remove-Item -LiteralPath $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
