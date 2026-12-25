[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string] $Tag
)

$ErrorActionPreference = 'Stop'
if ($Tag -cnotmatch '\Av[0-9]+\.[0-9]+\.[0-9]+\z') {
    throw 'Usage: .\install.ps1 vMAJOR.MINOR.PATCH'
}
$target = switch ($env:PROCESSOR_ARCHITECTURE) {
    'AMD64' { 'x86_64-pc-windows-msvc' }
    'ARM64' { 'aarch64-pc-windows-msvc' }
}
if ($env:OS -ne 'Windows_NT' -or $env:PROCESSOR_ARCHITEW6432 -or !$target) {
    throw 'WatchWiz requires 64-bit PowerShell on Windows for this installer.'
}

$version = $Tag.Substring(1)
$archive = "watchwiz-$version-$target.zip"
$release = "https://github.com/BatchRouter/WatchWiz/releases/download/$Tag"
$directory = Join-Path $env:LOCALAPPDATA 'WatchWiz'
$names = @('wwz.exe', 'watchwiz.exe')
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('watchwiz-install-' + [Guid]::NewGuid().ToString('N'))
$staged = Join-Path $directory ('.watchwiz-' + [Guid]::NewGuid().ToString('N'))

function Receive-ReleaseFile([string] $Url, [string] $Path) {
    curl.exe -q --proto '=https' --proto-redir '=https' --fail --silent --show-error `
        --location --retry 3 --output $Path $Url
    if ($LASTEXITCODE -ne 0) {
        throw "Could not download $Url"
    }
}

function Get-ArchiveDigest([string] $Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $sha256 = [Security.Cryptography.SHA256]::Create()
        try {
            [BitConverter]::ToString($sha256.ComputeHash($stream)).Replace('-', '')
        } finally {
            $sha256.Dispose()
        }
    } finally {
        $stream.Dispose()
    }
}

New-Item -ItemType Directory -Path $scratch | Out-Null
try {
    $checksums = Join-Path $scratch 'SHA256SUMS'
    Receive-ReleaseFile "$release/SHA256SUMS" $checksums
    $name = [regex]::Escape($archive)
    $records = @(Select-String -CaseSensitive -LiteralPath $checksums -Pattern "[ \t]+$name\z")
    if ($records.Count -ne 1 -or $records[0].Line -cnotmatch "\A([0-9a-f]{64})[ \t]+$name\z") {
        throw "Invalid or missing checksum for $archive."
    }
    $digest = $Matches[1]
    $download = Join-Path $scratch $archive
    Receive-ReleaseFile "$release/$archive" $download
    if ((Get-ArchiveDigest $download) -ne $digest) {
        throw "Checksum mismatch for $archive."
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory($download, $scratch)
    foreach ($name in $names) {
        $binary = Join-Path $scratch $name
        $reported = & $binary --version
        if ($LASTEXITCODE -ne 0 -or $reported -cne "watchwiz $version") {
            throw "The downloaded executable $name did not report watchwiz $version."
        }
        $destination = Join-Path $directory $name
        if ([IO.Directory]::Exists($destination)) {
            throw "The installation destination $destination is a directory."
        }
    }
    New-Item -ItemType Directory -Path $staged -Force | Out-Null
    foreach ($name in $names) {
        Copy-Item -LiteralPath (Join-Path $scratch $name) -Destination (Join-Path $staged $name)
    }
    foreach ($name in $names) {
        $source = Join-Path $staged $name
        $destination = Join-Path $directory $name
        if ([IO.File]::Exists($destination)) {
            [IO.File]::Replace($source, $destination, [NullString]::Value)
        } else {
            [IO.File]::Move($source, $destination)
        }
        Write-Output "Installed $destination"
    }
    $startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
    New-Item -ItemType Directory -Path $startMenu -Force | Out-Null
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut((Join-Path $startMenu 'WatchWiz.lnk'))
    $shortcut.TargetPath = Join-Path $directory 'wwz.exe'
    $shortcut.Arguments = 'desktop'
    $shortcut.WorkingDirectory = $directory
    $shortcut.Description = 'Open WatchWiz'
    $shortcut.Save()
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
    if (Test-Path -LiteralPath $staged) {
        Remove-Item -LiteralPath $staged -Recurse -Force
    }
}
