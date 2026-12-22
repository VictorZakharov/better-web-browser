[CmdletBinding()]
param(
    [ValidateSet('debug', 'release', 'performance')]
    [string] $Profile = 'debug',
    [string] $Target,
    [string] $TargetDirectory
)

# Places Microsoft's DirectX Shader Compiler beside the browser executable. WebGPU
# works without it, but compiles large shaders several times more slowly.
$ErrorActionPreference = 'Stop'
$version = 'v1.10.2611'
$archiveName = 'dxc_2026_11_26.zip'
$archiveSha256 = 'c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113'
$librarySha256 = '518cca724267f5d89e1ab5610b70cdcb29311ed65bb9f20ce956f451e7245238'
$archiveUrl = "https://github.com/microsoft/DirectXShaderCompiler/releases/download/$version/$archiveName"
$files = [ordered]@{
    'bin/x64/dxcompiler.dll' = 'dxcompiler.dll'
    'LICENSE-LLVM.txt' = 'LICENSE-LLVM.txt'
    'LICENCE-MIT.txt' = 'LICENCE-MIT.txt'
    'LICENSE-MS.txt' = 'LICENSE-MS.txt'
}

$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$targetRoot = if ($TargetDirectory) { [IO.Path]::GetFullPath($TargetDirectory) }
    elseif ($env:CARGO_TARGET_DIR) { [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR) }
    else { Join-Path $repoRoot 'target' }
$cache = Join-Path $targetRoot "native-cache/dxc-$version"
$library = Join-Path $cache 'dxcompiler.dll'

function Test-Library([string] $Path) {
    (Test-Path -LiteralPath $Path -PathType Leaf) -and
        (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -eq $librarySha256
}

if (-not (Test-Library $library)) {
    [IO.Directory]::CreateDirectory($cache) | Out-Null
    $archive = Join-Path $cache ([Guid]::NewGuid().ToString('N') + '.zip')
    try {
        Invoke-WebRequest -Uri $archiveUrl -OutFile $archive -UseBasicParsing
        $actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
        if ($actual -ne $archiveSha256) {
            throw "DXC archive checksum mismatch: expected $archiveSha256, got $actual"
        }
        $zip = [IO.Compression.ZipFile]::OpenRead($archive)
        try {
            foreach ($entry in $files.GetEnumerator()) {
                # The archive separates directories with backslashes.
                $source = $zip.Entries | Where-Object {
                    $_.FullName.Replace('\', '/') -eq $entry.Key
                } | Select-Object -First 1
                if ($null -eq $source) { throw "DXC archive lacks $($entry.Key)" }
                $destination = Join-Path $cache $entry.Value
                [IO.Compression.ZipFileExtensions]::ExtractToFile($source, $destination, $true)
            }
        } finally { $zip.Dispose() }
    } finally {
        Remove-Item -LiteralPath $archive -Force -ErrorAction SilentlyContinue
    }
    if (-not (Test-Library $library)) { throw "DXC library checksum mismatch at $library" }
}

$profileRoot = if ($Target) { Join-Path $targetRoot "$Target/$Profile" }
    else { Join-Path $targetRoot $Profile }
[IO.Directory]::CreateDirectory($profileRoot) | Out-Null
$installed = Join-Path $profileRoot 'dxcompiler.dll'
# A running browser holds the library open; an identical copy needs no write.
if (-not (Test-Library $installed)) { Copy-Item -LiteralPath $library -Destination $installed -Force }
# Release archives carry these beside the library.
$notices = Join-Path $profileRoot 'dxcompiler-licenses'
[IO.Directory]::CreateDirectory($notices) | Out-Null
foreach ($name in $files.Values) {
    if ($name -ne 'dxcompiler.dll') {
        Copy-Item -LiteralPath (Join-Path $cache $name) -Destination $notices -Force
    }
}
[IO.File]::WriteAllText((Join-Path $notices 'PACKAGE.txt'), @"
DirectXShaderCompiler $version
file: dxcompiler.dll (unmodified x64 build, signed by Microsoft)
sha256: $librarySha256
source: https://github.com/microsoft/DirectXShaderCompiler/releases/tag/$version
"@.Replace("`r`n", "`n") + "`n")
Write-Output $installed
