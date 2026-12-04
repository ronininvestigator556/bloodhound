#!/bin/sh
# Downloads the grouping model (BAAI/bge-small-en-v1.5, MIT licence) into
# src-tauri/resources/model/. The files are too large for git, so they are
# fetched once after cloning; the app then ships them inside its bundle and
# never downloads anything at run time.
set -eu

REV=5c38ec7c405ec4b44b94cc5a9bb96e735b38267a
BASE="https://huggingface.co/BAAI/bge-small-en-v1.5/resolve/$REV"
DIR="$(cd "$(dirname "$0")/.." && pwd)/src-tauri/resources/model"
mkdir -p "$DIR"

fetch() {
  # $1 remote path, $2 local name, $3 expected sha256
  if [ -f "$DIR/$2" ] && [ "$(shasum -a 256 "$DIR/$2" | cut -d' ' -f1)" = "$3" ]; then
    echo "ok       $2"
    return
  fi
  echo "fetching $2"
  curl -fL --retry 3 -o "$DIR/$2.part" "$BASE/$1"
  got="$(shasum -a 256 "$DIR/$2.part" | cut -d' ' -f1)"
  if [ "$got" != "$3" ]; then
    echo "checksum mismatch for $2: got $got" >&2
    rm -f "$DIR/$2.part"
    exit 1
  fi
  mv "$DIR/$2.part" "$DIR/$2"
}

fetch onnx/model.onnx          model.onnx              828e1496d7fabb79cfa4dcd84fa38625c0d3d21da474a00f08db0f559940cf35
fetch tokenizer.json           tokenizer.json          d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66
fetch config.json              config.json             094f8e891b932f2000c92cfc663bac4c62069f5d8af5b5278c4306aef3084750
fetch special_tokens_map.json  special_tokens_map.json b6d346be366a7d1d48332dbc9fdf3bf8960b5d879522b7799ddba59e76237ee3
fetch tokenizer_config.json    tokenizer_config.json   9261e7d79b44c8195c1cada2b453e55b00aeb81e907a6664974b4d7776172ab3
