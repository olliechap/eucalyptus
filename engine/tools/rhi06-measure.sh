#!/usr/bin/env bash
# RHI-06 acceptance measurement: the staging ring (f78feb4d, PR #161's merge) against main just
# before it (02cfdb79), timed by the staging_ring_timing example on whatever GPU is present.
# Run from anywhere inside the repository:
#   bash engine/tools/rhi06-measure.sh [extra example options, e.g. --backend vulkan]
# It builds the example at both commits in worktrees under engine/target/rhi06 (about 10 to 20
# minutes the first time), runs them alternately three times each, and prints the results; copy
# everything below "==== RESULTS ====" back. ROUNDS=N changes the number of rounds.
set -euo pipefail

BEFORE=02cfdb79
RING=f78feb4d
ROUNDS=${ROUNDS:-3}
root=$(git rev-parse --show-toplevel)
example=$root/engine/crates/rendering/euc_renderer/examples/staging_ring_timing.rs
out=$root/engine/target/rhi06
mkdir -p "$out"
export CARGO_TARGET_DIR=$out/target

for c in $BEFORE $RING; do
    git -C "$root" cat-file -e "$c^{commit}" 2>/dev/null || git -C "$root" fetch -q origin main
done

for c in $BEFORE $RING; do
    wt=$out/wt-$c
    [ -d "$wt" ] || git -C "$root" worktree add -q --detach "$wt" "$c"
    mkdir -p "$wt/engine/crates/rendering/euc_renderer/examples"
    cp "$example" "$wt/engine/crates/rendering/euc_renderer/examples/"
    echo "Building the timing example at $c..."
    (cd "$wt/engine" && cargo build -q --release -p euc_renderer --example staging_ring_timing)
    cp "$CARGO_TARGET_DIR/release/examples/staging_ring_timing" "$out/timing-$c"
done

declare -A lines
for r in $(seq 1 "$ROUNDS"); do
    for c in $BEFORE $RING; do
        echo "Round $r: $c"
        run=$("$out/timing-$c" "$@")
        echo "$run"
        lines[$c]+="$(grep '^result:' <<<"$run")"$'\n'
        adapter=$(grep '^adapter:' <<<"$run")
    done
done

# The median of the per-run medians of one key.
med() {
    grep -o "$2=[0-9.]*" <<<"${lines[$1]}" | cut -d= -f2 | sort -g |
        awk '{ v[NR] = $1 } END { print (NR % 2) ? v[(NR + 1) / 2] : (v[NR / 2] + v[NR / 2 + 1]) / 2 }'
}

echo
echo "==== RESULTS ===="
echo "$adapter"
echo "OS: $(uname -srm)"
for c in $BEFORE $RING; do
    echo "--- $c"
    printf '%s' "${lines[$c]}"
done
ub=$(med $BEFORE upload_med_ms); ur=$(med $RING upload_med_ms)
rb=$(med $BEFORE render_med_ms); rr=$(med $RING render_med_ms)
wb=$(med $BEFORE writes_med_ms); wr=$(med $RING writes_med_ms)
echo "median of $ROUNDS runs, ms   before ($BEFORE)   ring ($RING)"
echo "writes (1,000 write_buffer)  $wb   $wr"
echo "render (Renderer::render)    $rb   $rr"
echo "upload (writes + render)     $ub   $ur"
awk -v b="$ub" -v r="$ur" 'BEGIN {
    ratio = r / b
    printf "ring / before (upload): %.3f\n", ratio
    if (ratio <= 1.05) print "verdict: PASS: the ring is not slower (within 5%)"
    else print "verdict: SLOWER: investigate before RHI-06 is done"
}'
