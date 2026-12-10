#!/usr/bin/env bash
# Regenerate the README screenshots in assets/ from the built-in demo data.
#
#   scripts/screenshots.sh
#
# Needs: cargo, Google Chrome (headless), python3 with Pillow.
# Nothing from this machine is shown: the demo is an invented repo.
set -euo pipefail

cd "$(dirname "$0")/.."
CHROME="${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}"
OUT=assets
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP" 2>/dev/null || true' EXIT

cargo build --release --quiet
BIN=target/release/code-cockpit

# name  size(COLSxROWS)  view
shots=(
  "overview         176x26 overview"
  "overview-compact 100x26 overview"
  "search           176x26 search"
  "dashboard        164x30 dashboard"
  "compact          104x30 dashboard"
  "worktree         120x26 worktree"
  "help             110x24 help"
  "settings         164x38 settings"
)

for shot in "${shots[@]}"; do
  read -r name size view <<<"$shot"
  "$BIN" --snapshot "$TMP/$name.html" --size "$size" --view "$view"
  # Render big; the crop below trims to the window.
  # Headless Chrome can write the file and then never exit, so wait for the
  # file rather than the process.
  "$CHROME" --headless=new --disable-gpu --hide-scrollbars \
    --user-data-dir="$TMP/profile-$name" \
    --force-device-scale-factor=2 --window-size=1700,1100 \
    --screenshot="$TMP/$name.png" "file://$TMP/$name.html" >/dev/null 2>&1 &
  chrome_pid=$!
  for _ in $(seq 60); do
    [ -s "$TMP/$name.png" ] && break
    sleep 0.5
  done
  sleep 1
  # SIGKILL: a wedged Chrome ignores the polite one and `wait` would hang.
  kill -9 "$chrome_pid" 2>/dev/null || true
  wait "$chrome_pid" 2>/dev/null || true
  pkill -9 -f "$TMP/profile-$name" 2>/dev/null || true
  [ -s "$TMP/$name.png" ] || { echo "Chrome produced no screenshot for $name" >&2; exit 1; }
  python3 - "$TMP/$name.png" "$OUT/screenshot-$name.png" <<'PY'
import sys
from PIL import Image
src, dst = sys.argv[1], sys.argv[2]
im = Image.open(src).convert("RGB")
bg = im.getpixel((2, 2))
# Bounding box of everything that isn't the page background (= the window).
mask = Image.eval(im.convert("L"), lambda v: 0)
px, w, h = im.load(), im.width, im.height
xs, ys = [], []
for y in range(0, h, 2):
    for x in range(0, w, 2):
        if px[x, y] != bg:
            xs.append(x); ys.append(y)
pad = 64  # device pixels of margin around the window
box = (max(min(xs) - pad, 0), max(min(ys) - pad, 0),
       min(max(xs) + pad, w), min(max(ys) + pad, h))
im.crop(box).save(dst, optimize=True)
print(f"{dst}: {box[2]-box[0]}x{box[3]-box[1]}")
PY
done
