#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 3 ]]; then
    echo "usage: $0 <csharp-binary-cmd> <rust-binary> [--runs N] [--roslyn binary] <path>..." >&2
    exit 2
fi
csharp_cmd=$1
rust_binary=$2
shift 2
runs=5
roslyn_binary=
while [[ ${1:-} == --* ]]; do
    if [[ $# -lt 2 ]]; then echo "missing value for $1" >&2; exit 2; fi
    case $1 in
        --runs) runs=$2 ;;
        --roslyn) roslyn_binary=$(realpath -- "$2") ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift 2
done
if [[ $# -eq 0 || ! $runs =~ ^[1-9][0-9]*$ ]]; then
    echo "supply paths and a positive run count" >&2
    exit 2
fi
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo_dir=$(cd -- "$script_dir/.." && pwd)
if [[ $rust_binary != /* ]]; then
    rust_binary=$(realpath -- "$rust_binary")
fi
tmp=$(mktemp -d)
cleanup() { rm -rf -- "$tmp"; }
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

scan_csharp() {
    bash -c "exec $csharp_cmd \"\$@\"" -- "$@"
}
(cd "$repo_dir" && scan_csharp fixtures/cases) > "$tmp/csharp-fixtures"
diff -u "$repo_dir/fixtures/expected.txt" "$tmp/csharp-fixtures"
echo "C#: fixtures match expected.txt"
(cd "$repo_dir" && "$rust_binary" fixtures/cases) > "$tmp/rust-fixtures"
diff -u "$repo_dir/fixtures/expected.txt" "$tmp/rust-fixtures"
echo "Rust: fixtures match expected.txt"
if [[ -n $roslyn_binary ]]; then
    (cd "$repo_dir" && "$rust_binary" --roslyn "$roslyn_binary" fixtures/cases) > "$tmp/hybrid-fixtures"
    diff -u "$repo_dir/fixtures/expected.txt" "$tmp/hybrid-fixtures"
    echo "Hybrid: fixtures match expected.txt"
fi

for ((i = 1; i <= runs; i++)); do
    /usr/bin/time -f '%U %e %M' -o "$tmp/csharp-time-$i" \
        bash -c "exec $csharp_cmd \"\$@\"" -- "$@" > "$tmp/csharp-corpus" 2> "$tmp/csharp-summary"
    /usr/bin/time -f '%U %e %M' -o "$tmp/rust-time-$i" \
        "$rust_binary" "$@" > "$tmp/rust-corpus" 2> "$tmp/rust-summary"
    if [[ -n $roslyn_binary ]]; then
        /usr/bin/time -f '%U %e %M' -o "$tmp/hybrid-time-$i" \
            "$rust_binary" --roslyn "$roslyn_binary" "$@" > "$tmp/hybrid-corpus" 2> "$tmp/hybrid-summary"
        rm -f -- "$tmp/hybrid-cache"
        /usr/bin/time -f '%U %e %M' -o "$tmp/hybrid-cold-time-$i" \
            "$rust_binary" --roslyn "$roslyn_binary" --cache "$tmp/hybrid-cache" "$@" > "$tmp/hybrid-cold-corpus" 2> "$tmp/hybrid-cold-summary"
        /usr/bin/time -f '%U %e %M' -o "$tmp/hybrid-warm-time-$i" \
            "$rust_binary" --roslyn "$roslyn_binary" --cache "$tmp/hybrid-cache" "$@" > "$tmp/hybrid-warm-corpus" 2> "$tmp/hybrid-warm-summary"
        cmp "$tmp/hybrid-corpus" "$tmp/hybrid-cold-corpus"
        cmp "$tmp/hybrid-corpus" "$tmp/hybrid-warm-corpus"
    fi
done
cat "$tmp/csharp-summary" "$tmp/rust-summary"
if cmp -s "$tmp/csharp-corpus" "$tmp/rust-corpus"; then
    echo "Corpus outputs are byte-identical"
else
    echo "Corpus outputs differ"
fi
LC_ALL=C sort "$tmp/csharp-corpus" > "$tmp/csharp-sorted"
LC_ALL=C sort "$tmp/rust-corpus" > "$tmp/rust-sorted"
echo "Only in C#: $(comm -23 "$tmp/csharp-sorted" "$tmp/rust-sorted" | wc -l | tr -d ' ')"
echo "Only in Rust: $(comm -13 "$tmp/csharp-sorted" "$tmp/rust-sorted" | wc -l | tr -d ' ')"
if [[ -n $roslyn_binary ]]; then
    cat "$tmp/hybrid-summary" "$tmp/hybrid-cold-summary" "$tmp/hybrid-warm-summary"
    LC_ALL=C sort "$tmp/hybrid-corpus" > "$tmp/hybrid-sorted"
    echo "Hybrid only in C#: $(comm -23 "$tmp/csharp-sorted" "$tmp/hybrid-sorted" | wc -l | tr -d ' ')"
    echo "Hybrid only in Rust: $(comm -13 "$tmp/csharp-sorted" "$tmp/hybrid-sorted" | wc -l | tr -d ' ')"
    echo "Hybrid cold, warm and no-cache outputs are byte-identical"
fi

median() {
    awk -v column="$2" '{ print $column }' "$tmp/$1-time-"* | sort -n |
        awk '{ values[NR]=$1 } END { if (NR % 2) print values[(NR+1)/2]; else print (values[NR/2]+values[NR/2+1])/2 }'
}
printf 'Scanner\tMedian CPU user s\tMedian wall s\tMedian max RSS KiB\n'
printf 'C#\t%s\t%s\t%s\n' "$(median csharp 1)" "$(median csharp 2)" "$(median csharp 3)"
printf 'Rust\t%s\t%s\t%s\n' "$(median rust 1)" "$(median rust 2)" "$(median rust 3)"
if [[ -n $roslyn_binary ]]; then
    for variant in hybrid hybrid-cold hybrid-warm; do
        printf '%s\t%s\t%s\t%s\n' "$variant" "$(median "$variant" 1)" "$(median "$variant" 2)" "$(median "$variant" 3)"
    done
fi
