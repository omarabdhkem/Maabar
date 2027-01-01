#!/bin/sh
# What one run of an image costs: the counts the emulator keeps, and the time.
#
# Usage: scripts/measure-image.sh [IMAGE] [REPETITIONS]
#
# Three numbers are recorded, because they answer different questions:
#
#   layout  - parse the ELF, map the address space and build the code map. This is
#             paid once, before anything runs.
#   run     - layout plus the run itself, until it stops. A run stops with a
#             non-zero status whenever the engine refuses a word, which is the
#             normal outcome on a real image, so the status is reported rather
#             than treated as a failure of this script.
#   census  - every body of the image translated statically: the whole decode
#             surface, not only the part the run reaches.
#
# `--stats` prints one line of counts: bodies in the code map, call targets
# translated, times the emulator entered the engine, supervisor calls answered. A
# refused run prints the same line with what it got through before the refusal.
# There is no count of translated blocks entered - a unit chains its own blocks
# without returning to the emulator and the engine reports no such number - so
# `entries` is the emulator's side of the traffic and nothing more.
set -eu
image=${1:-/tmp/probe/hello_aarch64}
reps=${2:-9}
root=$(dirname "$0")/..
cd "$root"
cargo build --quiet

now() { date +%s%N; }

report() {
    sort -n "$2" > "$2.sorted"
    awk -v l="$1" 'NR==1{min=$1} {v[NR]=$1; max=$1} END {n=NR; if (n==0) {print l " no samples"; exit} mid = (n%2) ? v[(n+1)/2] : (v[n/2]+v[n/2+1])/2; printf "%-7s min %.1f ms  median %.1f ms  max %.1f ms  (n=%d)\n", l, min/1e6, mid/1e6, max/1e6, n}' "$2.sorted"
}

: > /tmp/measure-layout.txt
: > /tmp/measure-run.txt
i=0
status=0
while [ "$i" -lt "$reps" ]; do
    i=$((i + 1))
    t0=$(now)
    ./target/debug/maabar "$image" --layout > /dev/null 2>&1
    t1=$(now)
    echo $((t1 - t0)) >> /tmp/measure-layout.txt
    t0=$(now)
    set +e
    ./target/debug/maabar "$image" --stats > /dev/null 2> /tmp/measure-stats.txt
    status=$?
    set -e
    t1=$(now)
    echo $((t1 - t0)) >> /tmp/measure-run.txt
done

echo "image $image"
echo "repetitions $reps"
report layout /tmp/measure-layout.txt
report run /tmp/measure-run.txt
echo "status $status"
grep -E '^(bodies|translations|entries|syscalls)=' /tmp/measure-stats.txt || echo "no stats line"
tail -1 /tmp/measure-stats.txt

t0=$(now)
./target/debug/maabar-census "$image" > /tmp/measure-census.txt 2>&1
t1=$(now)
echo "census $(head -1 /tmp/measure-census.txt)"
awk -v a=$((t1 - t0)) 'BEGIN {printf "census  %.1f ms\n", a/1e6}'
