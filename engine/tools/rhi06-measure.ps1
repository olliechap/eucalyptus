# RHI-06 acceptance measurement for Windows: the staging ring (f78feb4d, PR #161's merge)
# against main just before it (02cfdb79), timed by the staging_ring_timing example on this
# machine's GPU. Run from the repository's root folder in PowerShell:
#   powershell -ExecutionPolicy Bypass -File engine\tools\rhi06-measure.ps1
# Extra arguments go to the example, e.g. "-Backend vulkan" or "-Backend dx12" (default auto).
# It builds the example at both commits in worktrees under engine\target\rhi06 (about 15 to 25
# minutes the first time), runs them alternately three times each, and prints the results; copy
# everything from "==== RESULTS ====" down back into the chat.
param(
    [string]$Backend = "auto",
    [int]$Rounds = 3
)

# Windows PowerShell treats a tool's stderr as an error under "Stop".
$ErrorActionPreference = "Continue"
$Before = "02cfdb79"
$Ring = "f78feb4d"
$root = (git rev-parse --show-toplevel).Trim()
$example = Join-Path $root "engine\crates\rendering\euc_renderer\examples\staging_ring_timing.rs"
$out = Join-Path $root "engine\target\rhi06"
New-Item -ItemType Directory -Force -Path $out | Out-Null
$env:CARGO_TARGET_DIR = Join-Path $out "target"

foreach ($c in @($Before, $Ring)) {
    git -C $root cat-file -e "$c^{commit}" 2>$null
    if ($LASTEXITCODE -ne 0) { git -C $root fetch -q origin main }
}

foreach ($c in @($Before, $Ring)) {
    $wt = Join-Path $out "wt-$c"
    if (-not (Test-Path $wt)) { git -C $root worktree add -q --detach $wt $c }
    $dest = Join-Path $wt "engine\crates\rendering\euc_renderer\examples"
    New-Item -ItemType Directory -Force -Path $dest | Out-Null
    Copy-Item $example $dest -Force
    Write-Host "Building the timing example at $c (several minutes the first time)..."
    Push-Location (Join-Path $wt "engine")
    cargo build -q --release -p euc_renderer --example staging_ring_timing
    $built = $LASTEXITCODE
    Pop-Location
    if ($built -ne 0) { Write-Host "The build at $c failed. Send this output back."; exit 1 }
    Copy-Item (Join-Path $env:CARGO_TARGET_DIR "release\examples\staging_ring_timing.exe") (Join-Path $out "timing-$c.exe") -Force
}

$lines = @{ $Before = @(); $Ring = @() }
$adapter = ""
foreach ($r in 1..$Rounds) {
    foreach ($c in @($Before, $Ring)) {
        Write-Host "Round ${r}: $c"
        $run = & (Join-Path $out "timing-$c.exe") --backend $Backend 2>&1 | ForEach-Object { "$_" }
        $run | ForEach-Object { Write-Host $_ }
        $result = $run | Where-Object { $_ -like "result:*" }
        if (-not $result) { Write-Host "The example printed no result line. Send this output back."; exit 1 }
        $lines[$c] += $result
        $adapter = $run | Where-Object { $_ -like "adapter:*" }
    }
}

function Value($line, $key) {
    return [double](($line -split " " | Where-Object { $_ -like "$key=*" }) -replace "$key=", "")
}

function Med($c, $key) {
    $s = @($lines[$c] | ForEach-Object { Value $_ $key } | Sort-Object)
    $n = $s.Count
    if ($n % 2 -eq 1) { return $s[($n - 1) / 2] }
    return ($s[$n / 2 - 1] + $s[$n / 2]) / 2
}

$ub = Med $Before "upload_med_ms"; $ur = Med $Ring "upload_med_ms"
$rb = Med $Before "render_med_ms"; $rr = Med $Ring "render_med_ms"
$wb = Med $Before "writes_med_ms"; $wr = Med $Ring "writes_med_ms"
$ratio = $ur / $ub
$verdict = if ($ratio -le 1.05) { "PASS: the ring is not slower (within 5%)" }
           else { "SLOWER: investigate before RHI-06 is done" }

Write-Host ""
Write-Host "==== RESULTS ===="
Write-Host $adapter
Write-Host ("OS: " + [System.Environment]::OSVersion.VersionString)
foreach ($c in @($Before, $Ring)) {
    Write-Host "--- $c"
    $lines[$c] | ForEach-Object { Write-Host $_ }
}
Write-Host "median of $Rounds runs, ms   before ($Before)   ring ($Ring)"
Write-Host "writes (1,000 write_buffer)  $wb   $wr"
Write-Host "render (Renderer::render)    $rb   $rr"
Write-Host "upload (writes + render)     $ub   $ur"
Write-Host ("ring / before (upload): {0:N3}" -f $ratio)
Write-Host "verdict: $verdict"
