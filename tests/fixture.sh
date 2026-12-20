#!/bin/sh
set -eu

root=${1:?Provide a path to a new fixture directory}
mkdir "$root"
mkdir -p "$root/Person A/Studio" "$root/Person B"
printf 'fixture-library\n' > "$root/.gallery-source-id"

ffmpeg -v error -f lavfi -i color=0x667F92:s=640x480 \
  -frames:v 1 -threads 1 "$root/Person A/direct.jpg"
ffmpeg -v error -f lavfi -i color=0x79916D:s=640x480 \
  -frames:v 1 -threads 1 "$root/Person A/Studio/album.jpg"
ffmpeg -v error -f lavfi -i testsrc2=size=480x320:rate=24 -t 2 -c:v libx264 \
  -pix_fmt yuv420p -threads 1 "$root/Person B/clip.mp4"
