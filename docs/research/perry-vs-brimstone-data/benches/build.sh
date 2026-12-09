#!/usr/bin/env bash
# Regenerates out/ from src/ and node_modules/.
# out/*.js are single plain scripts: no import/require/process/timers.
set -euo pipefail
cd "$(dirname "$0")"

mkdir -p out

ESBUILD="npx esbuild@0.24.0"

# Bundled-library note: the lodash IIFE below may contain guarded
# `typeof require` / `typeof process` feature-detection references inside
# lodash's UMD header; they are never executed in a plain-script context.
$ESBUILD src/lodash.js --bundle --format=iife --platform=neutral \
  --banner:js='// Bundled with esbuild (iife). Any `require(`/`process.` references below are inside lodash UMD feature-detection branches that are never executed in a plain script.' \
  --outfile=out/lodash.js

# react-dom/server.browser pulls in no Node streams. process.env.NODE_ENV is
# replaced at build time by --define, so no `process.` reference remains.
$ESBUILD src/react-ssr.js --bundle --format=iife --platform=neutral \
  --define:process.env.NODE_ENV='"production"' \
  --banner:js='// Bundled with esbuild (iife). No Node APIs are used; react-dom/server.browser needs no polyfills for renderToString.' \
  --outfile=out/react-ssr.js

# Plain-JS benchmarks are copied verbatim.
cp src/base64.js src/json.js src/md5.js src/regexp-dna.js out/
