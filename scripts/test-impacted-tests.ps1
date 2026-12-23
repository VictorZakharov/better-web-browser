$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'impacted-tests-plan.ps1')
function Expect-Plan([string[]]$Paths,[string[]]$Groups,[bool]$Full=$false) {
    $plan=Get-ImpactedTestPlan -ChangedPath $Paths
    $actual=@($plan.Commands | ForEach-Object { $_.Id })
    if ($plan.Full -ne $Full -or ($actual -join ',') -ne ($Groups -join ',')) {
        throw "Unexpected impact plan for $($Paths -join ','): $($actual -join ',') / full=$($plan.Full)"
    }
    return $plan
}
$images=@('image-regions','image-rows','image-bindings','video-sources','owned-uploads','queued-uploads','float-images','image-api')
$canvas=@('canvas-lib')+$images+@('webgpu-lib','canvas-renderer','webgl-renderer','webgpu-renderer')
$uploads=$images+@('webgl-renderer')
$webgpu=@('webgpu-crate','webgpu-lib','webgpu-renderer')
$webgl=@('webgl-crate','webgl-lib','webgl-renderer')
$script=@('script-lib','renderer','live-runtime')
$full=@('full','selector')
$native=Expect-Plan @('crates/webgl/build.rs') $full $true
if ($native.Unknown.Count -ne 0) { throw 'Native ANGLE ownership is missing.' }
foreach ($path in @('src/media_process/child/audio/output/device.rs',
    'src/engine/script/audio_render.rs','src/engine/script/audio_render/worker.rs',
    'src/engine/script/bootstrap/web_audio_render_model.js',
    'src/media_process/child/audio/output/graph/device_tests.rs',
    'src/renderer_process/child/connection/media/graph/worker.rs',
    'src/renderer_process/child/connection/media/graph/clock.rs',
    'src/renderer_process/child/document/graph_audio.rs',
    'src/media_protocol/types/graph.rs','benchmarks/ui/fixtures/audio-voice-churn.html')) {
    $plan=Expect-Plan @($path) $full $true
    if ($plan.Unknown.Count -ne 0) { throw "Audio-pipeline ownership is missing: $path" }
}
foreach ($path in @('src/engine/rendering.rs','src/engine/rendering/tests.rs',
    'src/windows_app/display_timing.rs','src/windows_app/display_timing/tests.rs','src/windows_app/window_dispatch/environment.rs',
    'src/engine/script/host_state/animation_frames.rs','src/engine/script/host_state/canvas_poll.rs',
    'src/engine/script/runtime/rendering_environment.rs','src/engine/script/runtime/tests/animation_frames.rs',
    'src/engine/script/bootstrap/animation_frames.js','src/engine/script/bootstrap/timers.js',
    'src/renderer_process/child/document/viewport.rs','src/renderer_process/child/document/scheduling/deadline.rs',
    'src/renderer_protocol/tests/rendering_cadence.rs')) {
    $plan=Expect-Plan @($path) $full $true
    if ($plan.Unknown.Count -ne 0) {throw "Shared rendering-cadence ownership is missing: $path"}
}
foreach ($path in @('crates/webgl/src/gpu_frames/copy.rs','crates/webgpu/src/presentation/frames.rs','crates/platform/src/gpu_composition/frames.rs',
    'src/windows_app/gpu_composition/groups.rs','src/renderer_protocol/gpu/tests.rs',
    'benchmarks/ui/fixtures/canvas-gpu-composition.html','benchmarks/ui/fixtures/canvas-gpu-memory.html',
    'src/windows_app/gpu_composition/coverage/tests/benchmark.rs')) {
    $plan=Expect-Plan @($path) $full $true
    if ($plan.Unknown.Count -ne 0) {throw "Shared GPU presentation ownership is missing: $path"}
}
$null=Expect-Plan @('src/engine/script/canvas_host/glyph_paint/shadow.rs') $canvas
$null=Expect-Plan @('src\engine\script\bootstrap\canvas_text_shadow.js') $canvas
$null=Expect-Plan @('tests/canvas/text-shadow-regions.js') $canvas
$null=Expect-Plan @('benchmarks/ui/fixtures/canvas-frame-publication.html') $canvas
$null=Expect-Plan @('src/engine/script/bootstrap/webgl2_image_rows.js') $uploads
$null=Expect-Plan @('crates/webgl/src/command_batch/uploads.rs') $webgl
$null=Expect-Plan @('crates/webgpu/src/owner/device.rs','src/engine/script/bootstrap/webgpu/device.js') $webgpu
$null=Expect-Plan @('src/engine/script/bootstrap/webgpu/device.js') @('webgpu-lib','webgpu-renderer')
foreach ($path in @('crates/platform/src/limits.rs','crates/platform/Cargo.toml')) {
    $plan=Expect-Plan @($path) $full $true
    if ($plan.Unknown.Count -ne 0) {throw "Foundation crate ownership is missing: $path"}
}
$null=Expect-Plan @('src/engine/script/engine/bridge.rs') $script
$null=Expect-Plan @('src/engine/script/bootstrap.rs','src/engine/script/bootstrap/canvas_text.js') $script
$null=Expect-Plan @('docs/new notes.md','AGENTS.md') @()
$null=Expect-Plan @() @()
foreach ($path in @('build.rs','Cargo.lock','src/not-yet-owned.rs','../src/unsafe.rs','C:\foreign.rs',"bad`npath",'')) {
    $null=Expect-Plan @($path) $full $true
}
$null=Expect-Plan @('deleted/old.rs','src/engine/script/bootstrap/canvas_text.js') $full $true
$null=Expect-Plan @('scripts/run-impacted-tests.ps1') @('selector')
$final=Get-ImpactedTestPlan -ChangedPath @('README.md') -Final
if (-not $final.Full -or (@($final.Commands | ForEach-Object {$_.Id}) -join ',') -ne 'full,selector') {
    throw 'Final gate must never be reduced, even for an empty/Markdown-only diff.'
}
$deduplicated=Get-ImpactedTestPlan -ChangedPath @('src/engine/script/bootstrap/canvas_text.js','src/engine/script/bootstrap/canvas_text.js')
if ($deduplicated.Commands.Count -ne $canvas.Count -or -not @($deduplicated.Reasons | Where-Object {$_ -eq 'canvas -> downstream webgl-images'}).Count) {
    throw 'Downstream closure or deduplication failed.'
}
Write-Host 'Impacted-test ownership, downstream closure, overlap, unknown/deleted/path guards and final-gate tests passed.'

# Exercise runner orchestration without compiling or launching any browser.
# The mocks exist only in this script's scope, not the user's shell/profile.
$calls=[Collections.Generic.List[object]]::new()
$debugSettings=[Collections.Generic.List[object]]::new()
$emptyListing=$false
$failClippy=$false
$priorNativeExitCode=$global:LASTEXITCODE
function cargo {
    $calls.Add(@($args))
    $debugSettings.Add(@($env:CARGO_PROFILE_DEV_DEBUG,$env:CARGO_PROFILE_TEST_DEBUG,$env:CARGO_INCREMENTAL))
    $global:LASTEXITCODE=0
    if ($failClippy -and $args[0] -eq 'clippy') { $global:LASTEXITCODE=7; return }
    if ($args -contains '--list' -and -not $emptyListing) { 'contract_case: test' }
}
$priorTarget=$env:CARGO_TARGET_DIR
$priorJobs=$env:CARGO_BUILD_JOBS
$priorWorkers=$env:RUST_TEST_THREADS
$priorTemp=$env:TEMP
$priorTmp=$env:TMP
$priorDevDebug=$env:CARGO_PROFILE_DEV_DEBUG
$priorTestDebug=$env:CARGO_PROFILE_TEST_DEBUG
$priorIncremental=$env:CARGO_INCREMENTAL
$root=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
try {
    $env:CARGO_TARGET_DIR=Join-Path $root 'target'
    Remove-Item -LiteralPath Env:CARGO_PROFILE_DEV_DEBUG,Env:CARGO_PROFILE_TEST_DEBUG,Env:CARGO_INCREMENTAL -ErrorAction SilentlyContinue
    & (Join-Path $PSScriptRoot 'run-impacted-tests.ps1') -ChangedPath crates/webgl/src/command_batch/uploads.rs -Run
    if ($calls.Count -ne 5 -or $calls[0] -notcontains '--lib' -or $calls[0] -notcontains 'breeze-webgl' -or
        $calls[1] -notcontains 'better-web-browser' -or
        $calls[3] -notcontains 'renderer_process' -or $calls[2] -contains '--all-targets') {
        throw 'A narrow WebGL edit ran unrelated targets or omitted its downstream contract.'
    }
    if (@($debugSettings | Where-Object { $_[0] -ne '0' -or $_[1] -ne '0' -or $_[2] -ne '1' }).Count) {
        throw 'Verification did not default to the CI debug-info settings.'
    }
    if ($null -ne [Environment]::GetEnvironmentVariable('CARGO_PROFILE_DEV_DEBUG','Process') -or
        $null -ne [Environment]::GetEnvironmentVariable('CARGO_PROFILE_TEST_DEBUG','Process') -or
        $null -ne [Environment]::GetEnvironmentVariable('CARGO_INCREMENTAL','Process')) {
        throw 'Runner leaked verification debug-info settings.'
    }
    if ([string]$env:CARGO_BUILD_JOBS -ne [string]$priorJobs -or [string]$env:RUST_TEST_THREADS -ne [string]$priorWorkers -or
        [string]$env:TEMP -ne [string]$priorTemp -or [string]$env:TMP -ne [string]$priorTmp) { throw 'Runner leaked environment changes.' }
    $emptyListing=$true; $rejected=$false; $calls.Clear()
    try {
        & (Join-Path $PSScriptRoot 'run-impacted-tests.ps1') -ChangedPath crates/webgl/src/command_batch/uploads.rs -Run
    } catch { $rejected=$_.Exception.Message -like '*selected zero tests*' }
    if (-not $rejected -or $calls.Count -ne 2 -or $env:TEMP -ne $priorTemp) {
        throw 'An empty filter silently passed or failed to restore its environment.'
    }
    $emptyListing=$false; $calls.Clear(); $debugSettings.Clear()
    $env:CARGO_PROFILE_DEV_DEBUG='1'; $env:CARGO_PROFILE_TEST_DEBUG='2'
    $env:CARGO_INCREMENTAL='0'
    & (Join-Path $PSScriptRoot 'run-impacted-tests.ps1') -ChangedPath crates/webgl/src/command_batch/uploads.rs -Run
    if (@($debugSettings | Where-Object { $_[0] -ne '1' -or $_[1] -ne '2' -or $_[2] -ne '0' }).Count -or
        $env:CARGO_PROFILE_DEV_DEBUG -ne '1' -or $env:CARGO_PROFILE_TEST_DEBUG -ne '2') {
        throw 'Explicit debugger settings were overridden or leaked.'
    }
    $failClippy=$true; $calls.Clear(); $rejected=$false
    try { & (Join-Path $PSScriptRoot 'run-impacted-tests.ps1') -ChangedPath README.md -Final -Run }
    catch { $rejected=$_.Exception.Message -eq 'Full-target Clippy failed.' }
    if (-not $rejected -or $calls.Count -ne 1 -or $calls[0][0] -ne 'clippy' -or
        $calls[0] -notcontains '--all-targets' -or $env:CARGO_PROFILE_TEST_DEBUG -ne '2') {
        throw 'The final gate did not reject Clippy failure before running its expensive tests.'
    }
} finally {
    $global:LASTEXITCODE=$priorNativeExitCode
    [Environment]::SetEnvironmentVariable('CARGO_TARGET_DIR',$priorTarget,'Process')
    foreach ($setting in @(@('CARGO_PROFILE_DEV_DEBUG',$priorDevDebug),@('CARGO_PROFILE_TEST_DEBUG',$priorTestDebug),@('CARGO_INCREMENTAL',$priorIncremental))) {
        if ($null -eq $setting[1]) { Remove-Item -LiteralPath ('Env:'+$setting[0]) -ErrorAction SilentlyContinue }
        else { [Environment]::SetEnvironmentVariable($setting[0],$setting[1],'Process') }
    }
}
Write-Host 'Impacted-test runner selection, zero-match rejection and environment restoration tests passed (Cargo mocked).'
