#!/bin/sh
M=/Users/k2wanko/src/github.com/k2wanko/madamis
MODELS=$M/proto/judge/models
URL=http://127.0.0.1:8086
LOCK=$M/proto/authoring/.llama.lock
up() { [ "$(curl -s -o /dev/null -w '%{http_code}' $URL/health)" = "200" ]; }
if ! up; then
  if mkdir $LOCK 2>/dev/null; then
    (llama-server -m $MODELS/eg2-judge-f16.gguf --embedding --pooling mean -c 8192 -np 4 -b 2048 -ub 2048 --port 8086 >/dev/null 2>&1 &)
  fi
  for i in $(seq 1 240); do up && break; perl -e 'select(undef,undef,undef,0.5)'; done
  rmdir $LOCK 2>/dev/null
fi
$M/proto/extract/target/release/extract check "$1" --judge-url $URL --judge-probe $MODELS/eg2-judge-gate.probe.json
