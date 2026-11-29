#!/usr/bin/env bash
# Tests for check-model-licenses.sh: each case builds a models tree under a
# temporary root and states the exit status the checker must return.
# Usage: bash test-check-model-licenses.sh   (needs bash and python3 3.11+)
set -u
HERE="$(cd "$(dirname "$0")" && pwd)"
C="$HERE/check-model-licenses.sh"
# SHA-256 of the three bytes "abc", the content of every weight fixture.
H=ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
TAB=$'\t'
passed=0
failed=0

entry() { printf '[[model]]\nname = "%s"\nlicense = "%s"\nfile = "%s"\nsha256 = "%s"\n\n' "$1" "$2" "$3" "$4"; }
model() { mkdir -p "$1/$2"; : >"$1/$2/LICENSE"; : >"$1/$2/MODEL_CARD.md"; printf abc >"$1/$2/${3:-w.onnx}"; }
expect() {
  local want=$1 label=$2 got
  shift 2
  "$@" >"$T/out" 2>&1
  got=$?
  if [ "$got" -eq "$want" ]; then
    passed=$((passed + 1))
    echo "PASS $label"
  else
    failed=$((failed + 1))
    echo "FAIL $label: want exit $want, got $got"
    sed 's/^/    /' "$T/out"
  fi
}

# Basic layout and contract.
expect 0 "1 no models directory" bash "$C" "$T/c1"
d=$T/c2; mkdir -p $d; : >$d/MANIFEST.toml
expect 0 "2 empty manifest, no models" bash "$C" $d
d=$T/c3; mkdir -p $d
expect 1 "3 manifest missing" bash "$C" $d
d=$T/c4; model $d m; rm $d/m/LICENSE; entry m MIT w.onnx $H >$d/MANIFEST.toml
expect 1 "4 no LICENSE" bash "$C" $d
d=$T/c5; model $d m; rm $d/m/MODEL_CARD.md; entry m MIT w.onnx $H >$d/MANIFEST.toml
expect 1 "5 no MODEL_CARD.md" bash "$C" $d
d=$T/c6; model $d m; entry m CC-BY-NC-4.0 w.onnx $H >$d/MANIFEST.toml
expect 1 "6 licence not on allowlist" bash "$C" $d
d=$T/c7; model $d m; entry m MIT w.onnx 00$H >$d/MANIFEST.toml
expect 1 "7 malformed sha256" bash "$C" $d
d=$T/c8; model $d m; entry m MIT w.onnx $H >$d/MANIFEST.toml
expect 0 "8 valid model" bash "$C" $d
d=$T/c9; model $d a; model $d b; { entry a MIT w.onnx $H; entry b MIT w.onnx 00$H; } >$d/MANIFEST.toml
expect 1 "9 second model has a bad sha256" bash "$C" $d
d=$T/c10; model $d a; model $d b; { entry a MIT w.onnx $H | sed 's/^/# /'; entry b MIT w.onnx $H; } >$d/MANIFEST.toml
expect 1 "10 entry commented out" bash "$C" $d
d=$T/c11; model $d m w.task; entry m MIT w.task 00$H >$d/MANIFEST.toml
expect 1 "11 .task weight with bad sha256" bash "$C" $d
d=$T/c12; model $d a; model $d m; { entry a MIT w.onnx $H; printf '[retired]\nname = "m"\nlicense = "MIT"\nfile = "w.onnx"\nsha256 = "%s"\n' $H; } >$d/MANIFEST.toml
expect 1 "12 unknown top-level table" bash "$C" $d
d=$T/c13; model $d m; entry m MIT w.onnx $H | sed 's/^\([a-z]\)/  \1/' >$d/MANIFEST.toml
expect 0 "13 indented keys" bash "$C" $d
d=$T/c14; model $d m; printf '[[model]]\nsha256 = "%s"\nfile = "w.onnx"\nlicense = "MIT"\nname = "m"\n' $H >$d/MANIFEST.toml
expect 0 "14 keys in another order" bash "$C" $d
d=$T/c15; model $d m; entry m MIT w.onnx $H | sed 's/$/\r/' >$d/MANIFEST.toml
expect 0 "15 CRLF manifest" bash "$C" $d
d=$T/c16; model $d m; printf abc >$d/m/v.onnx; { entry m MIT w.onnx $H; entry m MIT v.onnx $H; } >$d/MANIFEST.toml
expect 0 "16 two declared files" bash "$C" $d
d=$T/c17; model $d m; printf abc >$d/m/v.onnx; entry m MIT w.onnx $H >$d/MANIFEST.toml
expect 1 "17 undeclared second file" bash "$C" $d
d=$T/c18; model $d m; { entry m MIT w.onnx $H; entry m MIT gone.onnx $H; } >$d/MANIFEST.toml
expect 1 "18 declared file missing" bash "$C" $d
d=$T/c19; model $d m; { entry m MIT w.onnx $H; entry m CC-BY-NC-4.0 w.onnx $H; } >$d/MANIFEST.toml
expect 1 "19 file declared twice, once non-free" bash "$C" $d
d=$T/c20; model $d m; printf '[[model]]\nname = "m"\n# license = "CC-BY-NC-4.0"\nfile = "w.onnx"\nsha256 = "%s"\n\n[[model]]\nname = "z"\nlicense = "MIT"\n' $H >$d/MANIFEST.toml
expect 1 "20 licence commented out, incomplete table" bash "$C" $d

# Hostile trees and manifests.
d=$T/h1; model $d m; printf abc >$d/m/x.bin; printf abc >$d/m/y.ONNX; entry m MIT w.onnx $H >$d/MANIFEST.toml
expect 1 "h1 undeclared .bin and .ONNX" bash "$C" $d
d=$T/h2; model $d m; mkdir $d/m/sub; printf abc >$d/m/sub/z.onnx; entry m MIT w.onnx $H >$d/MANIFEST.toml
expect 1 "h2 weight in a subdirectory" bash "$C" $d
d=$T/h3; model $d m; printf abc >$d/m/.h.onnx; entry m MIT w.onnx $H >$d/MANIFEST.toml
expect 1 "h3 dotfile weight" bash "$C" $d
d=$T/h4; model $d .hid; : >$d/MANIFEST.toml
expect 1 "h4 hidden model directory" bash "$C" $d
d=$T/h5; model $d m; printf '[[model]]\nname = "m%sMIT%sw.onnx%s%s"\nlicense = "CC-BY-NC-4.0"\nfile = "w.onnx"\nsha256 = "%s"\n' "$TAB" "$TAB" "$TAB" $H $H >$d/MANIFEST.toml
expect 1 "h5 tab in name" bash "$C" $d
d=$T/h6; model $d m; { printf '[[model]] # old\nname = "m"\nlicense = "CC-BY-NC-4.0"\nfile = "w.onnx"\nsha256 = "%s"\n\n' $H; entry m MIT w.onnx $H; } >$d/MANIFEST.toml
expect 1 "h6 commented header hides a non-free table" bash "$C" $d
d=$T/h7; model $d m; { printf '[[ model ]]\nname = "m"\nlicense = "CC-BY-NC-4.0"\nfile = "w.onnx"\nsha256 = "%s"\n\n' $H; entry m MIT w.onnx $H; } >$d/MANIFEST.toml
expect 1 "h7 spaced header hides a non-free table" bash "$C" $d
d=$T/h8; model $d m; printf '[[model]]\nname = "m"\nlicense = "CC-BY-NC-4.0"\nnotes = """\nlicense = "MIT"\n"""\nfile = "w.onnx"\nsha256 = "%s"\n' $H >$d/MANIFEST.toml
expect 1 "h8 multi-line string fakes a licence" bash "$C" $d
d=$T/h9; model $d m; printf '[[model]]\nname = "m"\nlicense = "CC-BY-NC-4.0"\nlicense = "MIT"\nfile = "w.onnx"\nsha256 = "%s"\n' $H >$d/MANIFEST.toml
expect 1 "h9 duplicate key" bash "$C" $d
d=$T/h10; model $d a; mkdir -p $d/m; : >$d/m/LICENSE; : >$d/m/MODEL_CARD.md; { entry a MIT w.onnx $H; entry m MIT ../a/w.onnx $H; } >$d/MANIFEST.toml
expect 1 "h10 declared file outside its directory" bash "$C" $d
d=$T/h11; mkdir -p $d/m; : >$d/m/LICENSE; : >$d/m/MODEL_CARD.md; entry m MIT LICENSE x >$d/MANIFEST.toml
expect 1 "h11 file = LICENSE, no weight" bash "$C" $d
d=$T/h12; model $d 'x\.y'; entry 'x.y' MIT w.onnx $H >$d/MANIFEST.toml
expect 1 "h12 backslash directory against name x.y" bash "$C" $d
d=$T/h13; model $d m; mkdir -p $T/h13-outside; printf abc >$T/h13-outside/s.onnx; ln -s $T/h13-outside/s.onnx $d/m/s.onnx; { entry m MIT w.onnx $H; entry m MIT s.onnx $H; } >$d/MANIFEST.toml
expect 1 "h13 declared weight is a symlink out of the tree" bash "$C" $d
d=$T/h14; model $d real; ln -s real $d/m; { entry m MIT w.onnx $H; entry real MIT w.onnx $H; } >$d/MANIFEST.toml
expect 1 "h14 symlinked model directory" bash "$C" $d
d=$T/h15; model $d m; { printf '[["model"]]\nname = "m"\nlicense = "CC-BY-NC-4.0"\nfile = "w.onnx"\nsha256 = "%s"\n\n' $H; entry m MIT w.onnx $H; } >$d/MANIFEST.toml
expect 1 "h15 quoted header hides a non-free table" bash "$C" $d
d=$T/h16; model $d '-n'; model $d 'a b'; model $d 'r.*'; { entry '-n' MIT w.onnx $H; entry 'a b' MIT w.onnx $H; entry 'r.*' MIT w.onnx 00$H; } >$d/MANIFEST.toml
expect 1 "h16 odd directory names, one bad sha256" bash "$C" $d

# Correct manifests in other TOML spellings.
d=$T/g1; model $d m; printf "[[model]]\nname = 'm'\nlicense = 'MIT'\nfile = 'w.onnx'\nsha256 = '%s'\n" $H >$d/MANIFEST.toml
expect 0 "g1 single quotes" bash "$C" $d
d=$T/g2; model $d m; entry m MIT w.onnx "$(printf %s $H | tr a-f A-F)" >$d/MANIFEST.toml
expect 0 "g2 upper-case sha256" bash "$C" $d
d=$T/g3; model $d m; entry m MIT w.onnx $H | sed 's/^\[\[model\]\]/[[model]] # yunet/' >$d/MANIFEST.toml
expect 0 "g3 comment after the header" bash "$C" $d
d=$T/g4; model $d m; printf '[[model]]\nname = "m"\nlicense = "MIT"\nfile = "w.onnx"\nsha256 = "%s"' $H >$d/MANIFEST.toml
expect 0 "g4 no trailing newline" bash "$C" $d
# No optional model exists yet, so models/optional/<name> is not a layout the
# checker accepts; this case changes when the first optional model is decided.
d=$T/g5; model $d optional/m; entry m MIT w.onnx $H >$d/MANIFEST.toml
expect 1 "g5 optional/<name> layout is refused" bash "$C" $d
d=$T/g6; model $d m; printf 'model = [ { name = "m", license = "MIT", file = "w.onnx", sha256 = "%s" } ]\n' $H >$d/MANIFEST.toml
expect 0 "g6 inline array of tables" bash "$C" $d

# Further attacks.
d=$T/a1; model $d m; mkdir $d/real; entry m MIT w.onnx $H >$d/real/MANIFEST.toml; ln -s real/MANIFEST.toml $d/MANIFEST.toml
expect 1 "a1 manifest is a symlink" bash "$C" $d
d=$T/a2; model $d m; mkdir $d/MANIFEST.toml
expect 1 "a2 manifest is a directory" bash "$C" $d
d=$T/a4; mkdir -p $d/m; : >$d/m/License; : >$d/m/model_card.md; printf abc >$d/m/w.onnx; entry m MIT w.onnx $H >$d/MANIFEST.toml
expect 1 "a4 License and model_card.md in the wrong case" bash "$C" $d
d=$T/a6; model $d m; printf '\001\002abc' >$d/m/NOTICE; entry m MIT w.onnx $H >$d/MANIFEST.toml
expect 0 "a6 NOTICE is an optional document, not hashed" bash "$C" $d
d=$T/a10; model $d m; printf '[model]\nname="m"\nlicense="MIT"\nfile="w.onnx"\nsha256="%s"\n' $H >$d/MANIFEST.toml
expect 1 "a10 single [model] table" bash "$C" $d
d=$T/a11; model $d m; printf 'model.name="m"\nmodel.license="MIT"\nmodel.file="w.onnx"\nmodel.sha256="%s"\n' $H >$d/MANIFEST.toml
expect 1 "a11 dotted model.name keys" bash "$C" $d
d=$T/a12; model $d m; mkfifo $d/m/f.onnx; entry m MIT w.onnx $H >$d/MANIFEST.toml
expect 1 "a12 fifo in a model directory" bash "$C" $d
expect 1 "a16 empty models path" bash "$C" ""
d=$T/a19; model $d m; printf abc >$d/m/x.bin; entry m MIT w.onnx $H >$d/MANIFEST.toml
mkdir $T/a19-scripts; cp "$C" "$HERE/check_model_licenses.py" $T/a19-scripts/
printf 'import sys\nprint("PLANT")\nsys.exit(0)\n' >$T/a19-scripts/tomllib.py
cp $T/a19-scripts/tomllib.py $T/a19-scripts/re.py; cp $T/a19-scripts/tomllib.py $d/tomllib.py; cp $T/a19-scripts/tomllib.py $d/re.py
expect 1 "a19 planted tomllib.py and re.py beside the script and in cwd" bash -c 'cd "$1" && bash "$2" "$1"' _ $d $T/a19-scripts/check-model-licenses.sh
d=$T/a22; model $d m; { entry m MIT w.onnx $H; printf '[[model]]\n'; } >$d/MANIFEST.toml
expect 1 "a22 empty trailing table" bash "$C" $d
d=$T/a23; model $d m; { entry m MIT w.onnx $H; printf '[model.extra]\nx=1\n'; } >$d/MANIFEST.toml
expect 1 "a23 sub-table in the last entry" bash "$C" $d
d=$T/a26; mkdir -p $d; printf x >$d/models
expect 1 "a26 models path is a file" bash "$C" $d/models
d=$T/a27; model $d yunet a.onnx; printf abc >$d/yunet/b.onnx
for f in a.onnx b.onnx; do
  printf '[[model]]\nname = "yunet"\npurpose = "face detection"\nlicense = "MIT"\nsource = "https://example.invalid/yunet"\nfile = "%s"\nsha256 = "%s"\n\n' $f $H
done >$d/MANIFEST.toml
expect 0 "a27 the 0.6 layout: yunet with two .onnx files" bash "$C" $d

echo "$passed passed, $failed failed"
[ "$failed" -eq 0 ]
