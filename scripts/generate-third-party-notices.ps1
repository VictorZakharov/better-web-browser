[CmdletBinding()]
param(
    [string] $Output,
    [switch] $Check
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if ([string]::IsNullOrWhiteSpace($Output)) {
    $Output = Join-Path $repoRoot 'THIRD_PARTY_NOTICES.md'
}
$outputPath = [IO.Path]::GetFullPath($Output)

$metadataText = & cargo metadata --locked --filter-platform x86_64-pc-windows-msvc --format-version 1
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed while generating third-party notices.' }
$metadata = $metadataText | ConvertFrom-Json
$nodes = @{}
foreach ($node in $metadata.resolve.nodes) { $nodes[[string] $node.id] = $node }

$reachable = @{}
$queue = [Collections.Generic.Queue[string]]::new()
$queue.Enqueue([string] $metadata.resolve.root)
while ($queue.Count -gt 0) {
    $id = $queue.Dequeue()
    if ($reachable.ContainsKey($id)) { continue }
    $reachable[$id] = $true
    foreach ($dependency in $nodes[$id].deps) { $queue.Enqueue([string] $dependency.pkg) }
}

# Workspace crates (the browser and its split-out engine crates) are first-party.
$firstParty = @{}
foreach ($member in $metadata.workspace_members) { $firstParty[[string] $member] = $true }
$packages = @($metadata.packages | Where-Object {
    $reachable.ContainsKey([string] $_.id) -and -not $firstParty.ContainsKey([string] $_.id)
} | Sort-Object `
    @{ Expression = { [BitConverter]::ToString([Text.Encoding]::UTF8.GetBytes([string] $_.name)) } }, `
    @{ Expression = { [BitConverter]::ToString([Text.Encoding]::UTF8.GetBytes([string] $_.version)) } })
if ($packages.Count -eq 0) { throw 'The Windows release dependency graph is empty.' }

# Git may materialize CRLF on Windows and LF on CI. Hash the canonical repository text so the
# generated notice is identical across hosts.
$lockText = [IO.File]::ReadAllText((Join-Path $repoRoot 'Cargo.lock'))
$canonicalLockBytes = [Text.Encoding]::UTF8.GetBytes($lockText.Replace("`r`n", "`n").Replace("`r", "`n"))
$sha256 = [Security.Cryptography.SHA256]::Create()
try {
    $lockHash = [BitConverter]::ToString($sha256.ComputeHash($canonicalLockBytes)).Replace('-', '').ToLowerInvariant()
} finally {
    $sha256.Dispose()
}
$markdown = [Text.StringBuilder]::new()
[void] $markdown.AppendLine('# Third-party notices')
[void] $markdown.AppendLine()
[void] $markdown.AppendLine('This file describes the complete third-party Rust graph linked into the Windows x64 release. It is generated from the locked target graph by `scripts/generate-third-party-notices.ps1`; CI rejects a stale copy.')
[void] $markdown.AppendLine()
[void] $markdown.AppendLine('- Target: `x86_64-pc-windows-msvc`')
[void] $markdown.AppendLine("- Cargo.lock SHA-256: ``$lockHash``")
[void] $markdown.AppendLine("- Third-party packages: $($packages.Count)")
[void] $markdown.AppendLine()
[void] $markdown.AppendLine('| Package | Version | License expression | Source |')
[void] $markdown.AppendLine('|---|---:|---|---|')
foreach ($package in $packages) {
    if ([string]::IsNullOrWhiteSpace($package.license)) {
        throw "$($package.name) $($package.version) has no machine-readable license expression."
    }
    $source = if (-not [string]::IsNullOrWhiteSpace($package.repository)) {
        "[upstream]($($package.repository))"
    } elseif ([string] $package.source -like 'registry+*') {
        "[crates.io](https://crates.io/crates/$($package.name)/$($package.version))"
    } else {
        'repository path dependency'
    }
    $license = ([string] $package.license).Replace('|', '\|')
    [void] $markdown.AppendLine("| ``$($package.name)`` | $($package.version) | $license | $source |")
}

[void] $markdown.AppendLine()
[void] $markdown.AppendLine('## Bundled sources and data')
[void] $markdown.AppendLine()
[void] $markdown.AppendLine('- `usvg` 0.48.1 (MIT OR Apache-2.0), already used through `resvg`, is vendored with a documented SVG text-length layout correction. Its pinned package checksum, upstream revision, retained licenses, modified-file inventory and compatibility limits are recorded in `vendor/usvg/BREEZE_PATCHES.md`. Imported upstream lines are reported separately from original Breeze work. Filesystem font/image loaders remain disabled or replaced with bounded browser-owned resolvers.')
[void] $markdown.AppendLine('- `mozangle` 0.7.1 (BSD-3-Clause) is fetched from a pinned Git fork of upstream tag `v0.7.1` with a two-file D3D11 input-layout correction recorded in `docs/mozangle-patch.md`. Its pinned `UPSTREAM` revision, native ANGLE license, Chromium BSD notice, and original bundled third-party notice-bearing text are retained in release archives. `libz-sys` statically builds stock zlib (Zlib license), whose native notice is retained separately from its Rust wrapper. See `docs/webgl-backend.md` for scope, limits, build policy, and provenance.')
[void] $markdown.AppendLine('- The wgpu 31.0.1 family (`naga`, `wgpu-core`, `wgpu-hal`, `wgpu-types` and their helper crates; MIT OR Apache-2.0) is fetched from a pinned Git fork of upstream tag `v31.0.1` with the WebGPU and WGSL corrections listed in `docs/wgpu-patch.md`.')
[void] $markdown.AppendLine('- `dxcompiler.dll` is Microsoft''s unmodified DirectX Shader Compiler (University of Illinois/NCSA with LLVM exceptions, MIT, and Microsoft''s binary terms). It is not part of the Cargo graph: `scripts/prepare-dxc.ps1` downloads a pinned official release, checks its SHA-256, and places it beside the executable. Its license files are retained in release archives under `licenses/DirectXShaderCompiler/`. WebGPU falls back to the FXC compiler in Windows when the file is absent.')
[void] $markdown.AppendLine('- `psl2` embeds a compact Mozilla Public Suffix List snapshot. The crate is MIT OR Apache-2.0; the list data is MPL-2.0. The crate and list versions are pinned by `Cargo.lock` and `psl2::psl_version()`.')
[void] $markdown.AppendLine('- The AccessKit crates are MIT OR Apache-2.0 and contain portions derived from Chromium under a BSD license. The required upstream notice is preserved at `third_party/accesskit/LICENSE.chromium` and copied beside every AccessKit package notice in release archives.')
[void] $markdown.AppendLine('- `opus` 0.4.0 is the MIT OR Apache-2.0 safe Rust API. `opusic-sys` 0.7.5 statically builds bundled libopus 1.6.1 (BSD-3-Clause), not a downloaded system codec. Its package `LICENSE` is the complete upstream libopus `COPYING` notice; release packaging verifies that equality and retains the notice beside the Rust wrapper licenses. Native decoder code executes only in contained audio jobs. See `docs/ogg-opus.md` for provenance, build policy, and supported formats.')
[void] $markdown.AppendLine('- `webm-iterable` 0.7.1 and its `ebml-iterable` / specification / derive crates are MIT. Breeze uses the upstream writer for bounded browser-generated WebM/Opus recordings, not its reader for author input. Published checksums are locked; no upstream source is vendored or modified. The existing Symphonia demuxer and libopus decoder handle playback. `crc32fast` 1.5.0 (MIT OR Apache-2.0), already in the locked graph, verifies optional EBML checksums. See `docs/webm-opus.md` for the admission and dependency review boundaries.')
[void] $markdown.AppendLine()
[void] $markdown.AppendLine('The release archive also contains each available package license/notice file under `licenses/<crate>-<version>/`. When a published crate omits a standalone license file, its package notice records the Cargo license expression and upstream repository. SPDX expressions in this document state the choices declared by each package; they do not relicense third-party work.')

$expected = $markdown.ToString().Replace("`r`n", "`n")
if ($Check) {
    if (-not (Test-Path -LiteralPath $outputPath -PathType Leaf)) {
        throw "Third-party notices are missing: $outputPath"
    }
    $actual = [IO.File]::ReadAllText($outputPath).Replace("`r`n", "`n")
    if ($actual -ne $expected) {
        throw 'THIRD_PARTY_NOTICES.md is stale; run scripts/generate-third-party-notices.ps1.'
    }
    Write-Output "Third-party notices match $($packages.Count) Windows release packages."
    return
}

[IO.File]::WriteAllText($outputPath, $expected, [Text.UTF8Encoding]::new($false))
Write-Output $outputPath
