#!/usr/bin/env bash
# Builds crates/adboard-agent/assets/wallpaper/wp.jar from Wp.java beside it. The agent embeds the jar, so run this
# and commit both after changing the source. Needs a JDK (javac, java) and curl. Uses no Android SDK: the source
# reaches Android only by reflection.
set -euo pipefail
R8_VERSION=9.6.3
R8_SHA1=09090b588cf8f8d2c7dcf3a785db3a9c40d62d5c

dir="$(cd "$(dirname "$0")/.." && pwd)/crates/adboard-agent/assets/wallpaper"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

curl -fsSL -o "$work/r8.jar" "https://dl.google.com/android/maven2/com/android/tools/r8/$R8_VERSION/r8-$R8_VERSION.jar"
echo "$R8_SHA1  $work/r8.jar" | sha1sum -c - >/dev/null
javac --release 8 -Xlint:-options -d "$work/classes" "$dir/Wp.java"
jdk="$(dirname "$(dirname "$(readlink -f "$(command -v java)")")")"
java -cp "$work/r8.jar" com.android.tools.r8.D8 --release --min-api 24 --lib "$jdk" --output "$work/wp.jar" "$work/classes/Wp.class"
cp "$work/wp.jar" "$dir/wp.jar"
sha256sum "$dir/wp.jar"
