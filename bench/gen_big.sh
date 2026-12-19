# Large-file payload for the ">32MB inputs" scenario (see docs/src/dev/perf/matchers.md).
# Default: deterministic pinned dll-style payload, 100 MiB dll100.raw and its
# 32 MiB prefix dll32.raw.  Legacy: concatenate the live system's ELF binaries.
# Usage: bash bench/gen_big.sh [pinned|legacy]
# Output is gitignored; the compressed variants decode the same raw payloads.
set -euo pipefail
cd "$(dirname "$0")/.."
mode=${1:-pinned}
mkdir -p bench/big
case "$mode" in
  pinned)
    python3 bench/gen_dll_pin.py bench/big/dll100.raw
    mv -f bench/big/dll100.raw.32 bench/big/dll32.raw
    ;;
  legacy)
    : > bench/big/dll100.raw
    total=0
    while read -r f; do
      s=$(stat -Lc%s "$f" 2>/dev/null || echo 0)
      if [ $((total + s)) -le $((100 * 1024 * 1024)) ]; then
        cat "$f" >> bench/big/dll100.raw
        total=$((total + s))
      else
        head -c $((100 * 1024 * 1024 - total)) "$f" >> bench/big/dll100.raw
        total=$((100 * 1024 * 1024))
        break
      fi
    done < <(find -L /run/current-system/sw/bin -type f -size +100k 2>/dev/null \
      | while read -r f; do head -c4 "$f" 2>/dev/null | grep -q ELF && echo "$f"; done)
    head -c 33554432 bench/big/dll100.raw > bench/big/dll32.raw
    ;;
  *)
    echo "usage: bash bench/gen_big.sh [pinned|legacy]" >&2
    exit 2
    ;;
esac
# Compressed variants for dec-st / files.  A variant older than the raw would
# pair a decode cell against another generation's payload, so rebuild it.
for lvl in 1 3 9 19; do
  if [ ! -f bench/big/dll100.zst$lvl ] || [ bench/big/dll100.raw -nt bench/big/dll100.zst$lvl ]; then
    zstd -q -f -T0 -$lvl -k -o bench/big/dll100.zst$lvl bench/big/dll100.raw
  fi
done
for f in bench/big/dll100.raw bench/big/dll32.raw; do
  printf '%s: %s bytes sha256=%s\n' "$f" "$(stat -c%s "$f")" "$(sha256sum "$f" | cut -d' ' -f1)"
done
