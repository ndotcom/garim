#!/usr/bin/env bash
# Verify bundled model assets: LICENSE + MODEL_CARD.md present, listed in
# MANIFEST.toml with a matching sha256, license id on the bundle allowlist.
# Usage: check-model-licenses.sh [models-dir]
set -u
DIR="${1:-models}"
MANIFEST="$DIR/MANIFEST.toml"
ALLOW='^(Apache-2\.0|MIT|BSD-3-Clause|BSD-2-Clause|CC0-1\.0|GPL-3\.0-or-later|GPL-3\.0-only|GPL-2\.0-or-later|LGPL-3\.0-or-later|LGPL-2\.1-or-later)$'
fail=0
seen=0
[ -d "$DIR" ] || { echo "no $DIR directory (nothing bundled yet)"; exit 0; }
[ -f "$MANIFEST" ] || { echo "FAIL: $MANIFEST missing"; exit 1; }

for d in "$DIR"/*/; do
  [ -d "$d" ] || continue  # no model directory yet: the glob stays unexpanded
  seen=1
  name=$(basename "$d")
  mfail=0
  [ -f "$d/LICENSE" ] || { echo "FAIL: $name has no LICENSE"; fail=1; mfail=1; }
  [ -f "$d/MODEL_CARD.md" ] || { echo "FAIL: $name has no MODEL_CARD.md"; fail=1; mfail=1; }
  grep -q "^\[\[model\]\]" "$MANIFEST" && grep -q "name *= *\"$name\"" "$MANIFEST" || { echo "FAIL: $name not in MANIFEST.toml"; fail=1; continue; }
  lic=$(awk -v n="$name" '/^\[\[model\]\]/{blk=""} {blk=blk"\n"$0} $0 ~ "name *= *\""n"\"" {found=1} found && /^license *=/ {gsub(/.*= *"|"/,""); print; exit}' "$MANIFEST")
  printf '%s' "$lic" | grep -Eq "$ALLOW" || { echo "FAIL: $name license '$lic' not on bundle allowlist"; fail=1; mfail=1; }
  for f in "$d"/*.onnx "$d"/*.tflite "$d"/*.obj; do
    [ -f "$f" ] || continue
    want=$(awk -v n="$(basename "$f")" '$0 ~ "file *= *\""n"\"" {found=1} found && /sha256 *=/ {gsub(/.*= *"|"/,""); print; exit}' "$MANIFEST")
    have=$(sha256sum "$f" 2>/dev/null | cut -d' ' -f1 || shasum -a 256 "$f" | cut -d' ' -f1)
    [ "$want" = "$have" ] || { echo "FAIL: sha256 mismatch for $f"; fail=1; mfail=1; }
  done
  [ "$mfail" -eq 0 ] && echo "ok: $name ($lic)"
done
[ "$seen" -eq 0 ] && echo "no model directories under $DIR (nothing bundled yet)"
exit $fail
