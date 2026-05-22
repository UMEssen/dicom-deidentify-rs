#!/usr/bin/env bash
# Download and verify the ONNX models used by phi-text-detector (detector + recognizer).
# Models are not committed to git; CI and developers fetch them with this script.
# The character dictionary (ppocr_keys_v1.txt) IS committed.
set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MODELS="$DIR/crates/phi-text-detector/models"

# Portable SHA-256 verify: prefer sha256sum (Linux), fall back to shasum (macOS).
verify() { # $1 = expected sha, $2 = file
  if command -v sha256sum >/dev/null 2>&1; then
    echo "$1  $2" | sha256sum -c - >/dev/null 2>&1
  else
    echo "$1  $2" | shasum -a 256 -c - >/dev/null 2>&1
  fi
}

field() { grep -o "\"$1\": *\"[^\"]*\"" "$2" | head -1 | sed "s/.*\"$1\": *\"//; s/\"$//"; }

for meta in "$MODELS"/*.metadata.json; do
  file=$(field file "$meta")
  url=$(field url "$meta")
  sha=$(field sha256 "$meta")
  out="$MODELS/$file"
  if [ -f "$out" ] && verify "$sha" "$out"; then
    echo "ok (cached): $file"
    continue
  fi
  echo "downloading $file"
  curl -fsSL -o "$out" "$url"
  if ! verify "$sha" "$out"; then
    echo "checksum mismatch for $out" >&2
    rm -f "$out"
    exit 1
  fi
  echo "verified: $file"
done
