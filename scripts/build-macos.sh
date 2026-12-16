#!/usr/bin/env bash
# Полная нативная сборка: проверка runtime → .app → переносимость → подпись → DMG.
set -euo pipefail
[[ "$(uname -s)" == Darwin ]] || { echo 'Требуется macOS' >&2; exit 1; }
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
export MACOSX_DEPLOYMENT_TARGET=15.0
export MACOS_BUILD_DIR="${MACOS_BUILD_DIR:-$root/.macos-build}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$MACOS_BUILD_DIR/target}"
# Встраивание Metal-шейдеров: packaged binary не должен читать исходники whisper.cpp.
export GGML_METAL_EMBED_LIBRARY=ON
export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-headerpad_max_install_names"
arch="$(uname -m)"
stage_started=$SECONDS
report_stage() {
  printf 'Этап %s: %s с\n' "$1" "$((SECONDS - stage_started))"
  stage_started=$SECONDS
}
ffmpeg_cache_ready() {
  [[ "${MOJI_FFMPEG_CACHE_HIT:-}" == true ]] || return 1
  local ffmpeg="$MACOS_BUILD_DIR/ffmpeg/bin/ffmpeg" file
  [[ -x "$ffmpeg" && -s "$ffmpeg" ]] || return 1
  for file in ffmpeg-LICENSE.txt ffmpeg-SOURCE.txt lame-LICENSE.txt lame-NOTICE.txt lame-SOURCE.txt; do
    [[ -s "$MACOS_BUILD_DIR/ffmpeg/$file" ]] || return 1
  done
  for file in ffmpeg-source.tar.gz lame-source.tar.gz lame-build.txt lame-config.log config.log config.h; do
    [[ -s "$root/artifacts/macos/$file" ]] || return 1
  done
  "$ffmpeg" -L >/dev/null
}
features=(--no-default-features)
case "$arch" in
  arm64) target=aarch64-apple-darwin; features+=(--features metal) ;;
  x86_64) target=x86_64-apple-darwin ;;
  *) echo "Неподдерживаемая архитектура: $arch" >&2; exit 1 ;;
esac
runtime="$root/rust-app/src-tauri/runtime-macos"
mkdir -p "$runtime" "$MACOS_BUILD_DIR" "$root/artifacts/macos"
# Очищаем только генерируемый платформенный каталог, не Windows runtime.
find "$runtime" -mindepth 1 -maxdepth 1 -type f -delete
cp THIRD-PARTY-NOTICES.md "$runtime/THIRD-PARTY-NOTICES.txt"
if [[ "$arch" == x86_64 ]]; then
  bash scripts/build-onnx-macos.sh
  source "$MACOS_BUILD_DIR/onnxruntime/ort-env.sh"
  report_stage ONNX
fi
if ! ffmpeg_cache_ready; then
  bash scripts/build-ffmpeg-macos.sh
else
  printf '%s\n' 'FFmpeg и лицензионные материалы восстановлены из кэша.'
fi
report_stage FFmpeg
cp "$MACOS_BUILD_DIR/ffmpeg/"*.txt "$runtime/"
cd rust-app
npm ci
npm run tauri -- build --target "$target" --no-bundle -- "${features[@]}" --locked
report_stage 'Tauri и Rust'
profile="$CARGO_TARGET_DIR/$target/release"
# Тесты Cargo ещё не упакованы: путь к реальным dylib нужен только этому запуску.
(cd src-tauri && DYLD_LIBRARY_PATH="$profile${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}" \
  cargo test --locked --lib --release --target "$target" "${features[@]}")
# Настоящий upstream llama-server: скачивание с проверкой SHA, распаковка и --version.
(cd src-tauri && DYLD_LIBRARY_PATH="$profile${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}" \
  cargo test --locked --lib --release --target "$target" "${features[@]}" real_llama_install -- --ignored --nocapture)
report_stage 'Rust-тесты и llama-server'
cd "$root"
mkdir -p "$MACOS_BUILD_DIR/preflight"
cp "$profile/moji" "$MACOS_BUILD_DIR/preflight/moji"
python3 scripts/stage-runtime-macos.py --binary "$MACOS_BUILD_DIR/preflight/moji" \
  --ffmpeg "$MACOS_BUILD_DIR/ffmpeg/bin/ffmpeg" --destination "$runtime" \
  --search "$profile" --search "$CARGO_TARGET_DIR" --arch "$arch" | tee artifacts/macos/native-preflight.txt
cd rust-app
# В системном Bash 3.2 пустой массив с nounset считается неинициализированным.
if [[ "$arch" == arm64 ]]; then
  npm run tauri -- bundle --target "$target" --bundles app --features metal
else
  npm run tauri -- bundle --target "$target" --bundles app
fi
cd "$root"
app="$profile/bundle/macos/moji.app"
[[ -f "$app/Contents/MacOS/moji" ]]
# Окончательный executable получает пути относительно Contents/Resources.
python3 scripts/stage-runtime-macos.py --binary "$app/Contents/MacOS/moji" \
  --ffmpeg "$MACOS_BUILD_DIR/ffmpeg/bin/ffmpeg" --destination "$app/Contents/Resources" \
  --search "$profile" --search "$CARGO_TARGET_DIR" --arch "$arch" | tee artifacts/macos/native-bundle.txt
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict --verbose=2 "$app"
# Дисковый образ создаём после правки Mach-O и подписи, а не до них.
version="$(tr -d '\r\n' < VERSION)"
image="$root/artifacts/macos/moji-${version}-macos-${arch}-unsigned.dmg"
layout="$MACOS_BUILD_DIR/dmg-root"
rm -rf "$layout"
mkdir -p "$layout"
ditto "$app" "$layout/moji.app"
ln -s /Applications "$layout/Applications"
hdiutil create -volname moji -srcfolder "$layout" -format UDZO -ov "$image"
hdiutil verify "$image"
mount="$MACOS_BUILD_DIR/mounted"
mkdir -p "$mount"
hdiutil attach "$image" -nobrowse -readonly -mountpoint "$mount"
trap 'hdiutil detach "$mount" || true' EXIT
python3 scripts/smoke-macos.py "$mount/moji.app" | tee artifacts/macos/smoke.txt
hdiutil detach "$mount"
trap - EXIT
shasum -a 256 "$image" > "$image.sha256"
printf '%s\n' "ad hoc unsigned; not notarized; commit $(git rev-parse HEAD); $target" > artifacts/macos/BUILD.txt
report_stage 'Упаковка и проверка DMG'
