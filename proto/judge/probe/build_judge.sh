#!/bin/sh
set -e
RUN="$1"
OUT="$2"
LLAMA_SOURCE="$3"
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
uv run --with "sentence-transformers>=6.1.0" --with torch --with torchvision --with pillow --with numpy --with scikit-learn eg2_export.py "$RUN" "$OUT"
uv run --with torch --with transformers --with sentencepiece --with numpy --with safetensors --with protobuf --with pyyaml --with requests python "$LLAMA_SOURCE/convert_hf_to_gguf.py" "$OUT/hf" --outtype f16 --outfile "$OUT/eg2-judge-f16.gguf" --model-name embeddinggemma-2-judge
