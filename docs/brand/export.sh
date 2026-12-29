#!/bin/sh
# Remakes png/ and atorie.ico from the SVGs next to this script.
set -eu
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

render() { rsvg-convert -w "$2" -h "$2" "$1.svg" -o "$3"; }

mkdir -p png
for colour in black white; do
  for size in 1024 512 256 128 96; do
    render "icon-$colour" "$size" "png/icon-$colour-$size.png"
  done
  for size in 64 32; do
    render "icon-small-$colour" "$size" "png/icon-small-$colour-$size.png"
  done
done

for size in 16 32 48 64; do
  render icon-small-black "$size" "$tmp/$size.png"
done
for size in 128 256; do
  render icon-black "$size" "$tmp/$size.png"
done
magick "$tmp/16.png" "$tmp/32.png" "$tmp/48.png" "$tmp/64.png" "$tmp/128.png" "$tmp/256.png" atorie.ico
