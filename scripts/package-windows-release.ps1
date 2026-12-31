# Run in PowerShell 7 with the x64 MSVC toolchain and Windows SDK installed.
[CmdletBinding()]
param(
    [string] $Version,
    [string] $RcloneArchive
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $manifest = Get-Content -LiteralPath Cargo.toml -Raw
    $packageVersion = [regex]::Match($manifest, '(?m)^version = "([^"]+)"').Groups[1].Value
    if (!$Version) { $Version = $packageVersion }
    $Version = $Version -replace '^v', ''
    if ($Version -notmatch '^\d+\.\d+\.\d+$' -or $Version -ne $packageVersion) {
        throw "Tag must match workspace version $packageVersion"
    }
    $triple = 'x86_64-pc-windows-msvc'
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $name = "OreoTerm-$Version-windows-x64"
    $dist = New-Item -ItemType Directory -Force -Path (Join-Path $target 'release-dist')
    $work = New-Item -ItemType Directory -Path (Join-Path $target ([guid]::NewGuid().ToString()))
    $stage = New-Item -ItemType Directory -Path (Join-Path $work 'OreoTerm')
    $rclone = 'rclone-v1.76.1-windows-amd64'
    if (!$RcloneArchive) {
        $RcloneArchive = Join-Path $work "$rclone.zip"
        Invoke-WebRequest "https://downloads.rclone.org/v1.76.1/$rclone.zip" -OutFile $RcloneArchive -MaximumRetryCount 3
    }
    if ((Get-FileHash -LiteralPath $RcloneArchive).Hash -ne 'dd427474e0cdb8bf1461c742340c893f153ec7bede92e5c1c80659248ec1dfa8') {
        throw 'Unexpected rclone checksum'
    }
    Expand-Archive -LiteralPath $RcloneArchive -DestinationPath $work
    Copy-Item -LiteralPath "$work/$rclone/rclone.exe" -Destination $stage
    Copy-Item -LiteralPath "$work/$rclone/README.txt" -Destination "$stage/rclone-README.txt"
    Copy-Item -LiteralPath 'LICENSE', 'README.md', 'README.en.md' -Destination $stage

    # Keep the portable ZIP independent of a system Visual C++ redistributable.
    $previous = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS
    try {
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
        cargo build --release --locked --target $triple -p app-gpui
        if ($LASTEXITCODE -ne 0) { throw 'Windows build failed' }
    } finally {
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $previous
    }
    $exe = "$stage/OreoTerm.exe"
    Copy-Item -LiteralPath "$target/$triple/release/app-gpui.exe" -Destination $exe
    if ((Get-Item -LiteralPath $exe).VersionInfo.ProductVersion -ne $Version) {
        throw 'Executable and release versions differ'
    }
    # Check the GUI subsystem binary with redirected stdin/stdout and no open session.
    $request = '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}'
    $response = $request | & $exe --mcp | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $response.result.serverInfo.name -ne 'oreoterm' -or $response.result.serverInfo.version -ne $Version) {
        throw 'MCP initialization failed'
    }

    $zip = Join-Path $dist "$name.zip"
    Compress-Archive -LiteralPath $stage -DestinationPath $zip -Force
    $archive = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        foreach ($file in Get-ChildItem -LiteralPath $stage -File) {
            $entry = $archive.GetEntry("OreoTerm/$($file.Name)")
            if (!$entry -or $entry.Length -ne $file.Length) { throw "Incorrect archive entry for $file" }
        }
    } finally {
        $archive.Dispose()
    }
    $hash = (Get-FileHash -LiteralPath $zip).Hash.ToLowerInvariant()
    "$hash  $name.zip" | Set-Content -Encoding ascii -LiteralPath "$dist/SHA256SUMS-windows.txt"
    Write-Output $zip
} finally {
    Pop-Location
}
