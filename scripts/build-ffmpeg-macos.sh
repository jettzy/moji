#!/usr/bin/env bash
# Отдельный LGPL FFmpeg без сторонних GPL-кодеков; исходники входят в артефакты.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
work="${MACOS_BUILD_DIR:-$root/.macos-build}"
commit=22b33bc19642b4bb46470fb06dd78706c07d8eb9
mkdir -p "$work" "$root/artifacts/macos"
# LAME восстанавливает существующий контракт audio::clip (libmp3lame).
# SHA-256 проверен по настоящему upstream-архиву; независимое подтверждение:
# https://github.com/buildroot/buildroot/blob/2024.02/package/lame/lame.hash
lame_url=https://downloads.sourceforge.net/project/lame/lame/3.100/lame-3.100.tar.gz
lame_sha256=ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e
archive="$work/lame-3.100.tar.gz"
curl --fail --location --retry 3 "$lame_url" -o "$archive"
printf '%s  %s\n' "$lame_sha256" "$archive" | shasum -a 256 -c -
cp "$archive" "$root/artifacts/macos/lame-source.tar.gz"
# Чистая распаковка исключает остатки предыдущей конфигурации/архитектуры.
rm -rf "$work/lame-3.100" "$work/lame-build" "$work/lame"
tar -xzf "$archive" -C "$work"
mkdir -p "$work/lame-build"
# config.sub из 2017 года не знает arm64, но принимает aarch64 без правки исходников.
case "$(uname -m)" in
  arm64) lame_build="aarch64-apple-darwin$(uname -r)" ;;
  x86_64) lame_build="x86_64-apple-darwin$(uname -r)" ;;
  *) echo 'Для LAME требуется нативная macOS arm64/x86_64' >&2; exit 1 ;;
esac
(
  cd "$work/lame-build"
  # mpglib — GPL, поэтому декодер и CLI отключены; нужен только LGPL-кодер.
  # NASM не нужен ни на arm64, ни для переносимой x86_64-сборки.
  CC=clang CFLAGS='-O2 -mmacosx-version-min=15.0' \
    "$work/lame-3.100/configure" --prefix="$work/lame" --build="$lame_build" \
    --disable-shared --enable-static --disable-decoder --disable-frontend --disable-nasm
  make -j "$(sysctl -n hw.logicalcpu)"
  make install
  cp config.log "$root/artifacts/macos/lame-config.log"
)
# Скрипт и конфигурация сохраняются вместе с полными исходниками для пересборки.
cp "$root/scripts/build-ffmpeg-macos.sh" "$root/artifacts/macos/lame-build.txt"
src="$work/ffmpeg-source"
if [[ ! -d "$src/.git" ]]; then
  git init "$src"
  git -C "$src" remote add origin https://github.com/FFmpeg/FFmpeg.git
fi
git -C "$src" fetch --depth 1 origin "$commit"
git -C "$src" checkout --detach FETCH_HEAD
[[ "$(git -C "$src" rev-parse HEAD)" == "$commit" ]]
git -C "$src" archive --format=tar.gz --prefix=ffmpeg-source/ HEAD > "$root/artifacts/macos/ffmpeg-source.tar.gz"
mkdir -p "$work/ffmpeg-build"
cd "$work/ffmpeg-build"
# Статические LGPL-библиотеки находятся только внутри отдельного заменяемого ffmpeg.
# --disable-autodetect запрещает незаявленные Homebrew-зависимости.
"$src/configure" --prefix="$work/ffmpeg" --cc=clang --disable-autodetect \
  --disable-gpl --disable-nonfree --enable-version3 --disable-shared --enable-static \
  --disable-doc --disable-debug --disable-ffplay --disable-ffprobe --disable-x86asm \
  --enable-libmp3lame --extra-cflags="-I$work/lame/include -mmacosx-version-min=15.0" \
  --extra-ldflags="-L$work/lame/lib -mmacosx-version-min=15.0 -Wl,-headerpad_max_install_names"
make -j "$(sysctl -n hw.logicalcpu)"
make install
cp "$src/COPYING.LGPLv3" "$work/ffmpeg/ffmpeg-LICENSE.txt"
cp "$work/lame-3.100/COPYING" "$work/ffmpeg/lame-LICENSE.txt"
cp "$work/lame-3.100/LICENSE" "$work/ffmpeg/lame-NOTICE.txt"
printf '%s\n' "LAME 3.100; LGPL-2.0-or-later; статический кодер, без GPL mpglib." \
  "$lame_url" "SHA-256: $lame_sha256" \
  'Полные исходники и скрипт пересборки: lame-source.tar.gz и lame-build.txt в артефактах этой сборки рядом с FFmpeg.' \
  > "$work/ffmpeg/lame-SOURCE.txt"
cp ffbuild/config.log config.h "$root/artifacts/macos/"
printf '%s\n' "https://github.com/FFmpeg/FFmpeg/commit/$commit" > "$work/ffmpeg/ffmpeg-SOURCE.txt"
"$work/ffmpeg/bin/ffmpeg" -L
