#!/usr/bin/env bash
# Download and verify the PaddleOCR DB text-detection model used by phi-text-detector.
# The model is not committed to git; CI and developers fetch it with this script.
set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MODELS="$DIR/crates/phi-text-detector/models"
META="$MODELS/ppocr_det.metadata.json"
OUT="$MODELS/ppocr_det.onnx"

url=$(grep -o '"url": *"[^"]*"' "$META" | head -1 | sed 's/.*"url": *"//; s/"$//')
sha=$(grep -o '"sha256": *"[^"]*"' "$META" | head -1 | sed 's/.*"sha256": *"//; s/"$//')

# Portable SHA-256 check: prefer sha256sum (Linux), fall back to shasum (macOS).
verify() {
  if command -v sha256sum >/dev/null 2>&1; then
    echo "$sha  $1" | sha256sum -c - >/dev/null 2>&1
  else
    echo "$sha  $1" | shasum -a 256 -c - >/dev/null 2>&1
  fi
}

if [ -f "$OUT" ] && verify "$OUT"; then
  echo "model already present and verified: $OUT"
  exit 0
fi

echo "downloading $url"
curl -fsSL -o "$OUT" "$url"

if ! verify "$OUT"; then
  echo "checksum mismatch for $OUT" >&2
  rm -f "$OUT"
  exit 1
fi
echo "model verified: $OUT"
