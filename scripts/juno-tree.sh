#!/bin/sh
# juno-tree.sh <engine binary> <out tree>: LucinaNet as a tree for Juno's root partition. Give the tree to
# LucinaOS scripts/juno-root-image.sh or juno-disk-stream.sh as their last argument. CJK fonts are SIL OFL 1.1.
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)
binary=$1
tree=$2
fonts=${LUCINANET_CJK_FONTS:-/home/user/scratch/lucinanet/fonts}
mkdir -p "$tree/usr/bin" "$tree/usr/share/lucina/apps" "$tree/usr/share/fonts/noto"
install -m 0755 "$binary" "$tree/usr/bin/lucinanet"
install -m 0644 "$repo/manifest.app" "$tree/usr/share/lucina/apps/net.app"
install -m 0644 "$fonts/NotoSansCJK-Regular.ttc" "$fonts/NotoSansCJK-Bold.ttc" "$tree/usr/share/fonts/noto/"
install -m 0644 "$fonts/NotoSansCJK-LICENSE" "$tree/usr/share/fonts/noto/LICENSE"
du -sh "$tree"
