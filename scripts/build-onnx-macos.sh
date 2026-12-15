#!/usr/bin/env bash
# Intel: тот же ONNX Runtime, что в дистрибутиве закреплённого ort-sys.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
version=1.31.0
commit=402979ac1bef89dcd55add41eaa7277c407599eb
ort_sys=2.0.0-rc.15
# Отказываемся от неподдержанной смены зависимостей, а не угадываем новую ABI.
config="$(python3 - "$root" "$version" "$commit" "$ort_sys" <<'PY'
import json, sys, tomllib
from pathlib import Path
root, version, commit, expected = sys.argv[1:]
packages = tomllib.loads((Path(root) / 'rust-app/src-tauri/Cargo.lock').read_text())['package']
ort = [p for p in packages if p['name'] == 'ort-sys']
if len(ort) != 1 or ort[0]['version'] != expected:
    raise SystemExit('Изменилась версия ort-sys в Cargo.lock; требуется повторная проверка исходников/ABI')
print(json.dumps(dict(ort_sys=expected, ort_sys_sha256=ort[0]['checksum'],
                     onnxruntime=version, commit=commit, target='x86_64-apple-darwin', link='static')))
PY
)"
if [[ "${1:-}" == --print-config ]]; then
  printf '%s\n' "$config"
  exit 0
fi
[[ $# == 0 || ( $# == 1 && "$1" == --fetch-only ) ]] || {
  echo 'Использование: build-onnx-macos.sh [--print-config|--fetch-only]' >&2; exit 2;
}
fetch_only="${1:-}"
if [[ "$fetch_only" != --fetch-only ]]; then
  [[ "$(uname -s)" == Darwin && "$(uname -m)" == x86_64 ]] || {
    echo 'Требуется нативный Intel Mac (Darwin x86_64); Linux допускает только --fetch-only/--print-config' >&2; exit 1;
  }
  [[ "$(sysctl -in sysctl.proc_translated 2>/dev/null || true)" != 1 ]] || {
    echo 'Rosetta не поддерживается: нужен нативный Intel Mac' >&2; exit 1;
  }
fi
work="${MACOS_BUILD_DIR:-$root/.macos-build}/onnxruntime"
mkdir -p "$work"
work="$(cd "$work" && pwd)"
# Никогда не оставлять env от прежней, не прошедшей проверки сборки.
rm -f "$work/ort-env.sh"
diagnostics="$root/artifacts/macos/onnxruntime"
onnx_failure() {
  local status=$? line="$1" file
  echo "ONNX source-build остановлен (строка $line); конфигурация/исходники: $work" >&2
  mkdir -p "$diagnostics" || true
  for file in "$work/config.json" "$work/submodules.txt" "$work/build.log" \
              "$work/probe.log" "$work/probe-dylibs.txt" "$work/build/Release/CMakeCache.txt" \
              "$work/static-link-directives.txt" "$work/static-closure.json"; do
    [[ ! -f "$file" ]] || cp "$file" "$diagnostics/" || true
  done
  return "$status"
}
trap 'onnx_failure "$LINENO"' ERR
printf '%s\n' "$config" > "$work/config.json"
crate="$work/ort-sys.crate"
curl --fail --location --retry 3 "https://crates.io/api/v1/crates/ort-sys/$ort_sys/download" -o "$crate"
python3 - "$crate" "$work/config.json" <<'PY'
import hashlib, json, sys
from pathlib import Path
expected = json.loads(Path(sys.argv[2]).read_text())['ort_sys_sha256']
actual = hashlib.sha256(Path(sys.argv[1]).read_bytes()).hexdigest()
if actual != expected:
    raise SystemExit(f'ort-sys SHA-256: {actual}; ожидался {expected} из Cargo.lock')
PY
mkdir -p "$work/crate"
tar xf "$crate" -C "$work/crate"
ort_source="$work/crate/ort-sys-$ort_sys"
# Это не таблица соответствия «на глаз»: читаем dist закреплённого крейта.
python3 - "$ort_source" "$version" <<'PY'
import re, sys
from pathlib import Path
source = Path(sys.argv[1])
versions = set(re.findall(r'/ms@([^/]+)/', (source / 'build/download/dist.tsv').read_text()))
if versions != {sys.argv[2]}:
    raise SystemExit(f'Версии ORT в dist.tsv: {versions}; требуется повторная проверка source-build')
vars = (source / 'build/vars.rs').read_text()
link = (source / 'build/static_link/mod.rs').read_text()
for token in ('ORT_LIB_PATH', 'ORT_LIB_LOCATION', 'ORT_LIB_PROFILE', 'ORT_PREFER_DYNAMIC_LINK'):
    if token not in vars:
        raise SystemExit(f'Неизвестный контракт ort-sys: отсутствует {token}')
if 'base_lib_dir.join(&profile).join("_deps")' not in link:
    raise SystemExit('Изменился контракт static layout ort-sys')
PY
source_dir="$work/source"
if [[ ! -d "$source_dir/.git" ]]; then
  git init "$source_dir"
  git -C "$source_dir" remote add origin https://github.com/microsoft/onnxruntime.git
fi
[[ "$(git -C "$source_dir" remote get-url origin)" == https://github.com/microsoft/onnxruntime.git ]]
git -C "$source_dir" fetch --depth 1 origin "refs/tags/v$version"
[[ "$(git -C "$source_dir" rev-parse 'FETCH_HEAD^{commit}')" == "$commit" ]] || {
  echo 'Тег ONNX Runtime больше не совпадает с закреплённым коммитом' >&2; exit 1;
}
git -C "$source_dir" checkout --detach "$commit"
[[ "$(tr -d '\r\n' < "$source_dir/VERSION_NUMBER")" == "$version" ]]
(cd "$source_dir" && git submodule sync --recursive && git submodule update --init --recursive)
git -C "$source_dir" submodule status --recursive > "$work/submodules.txt"
if [[ "$fetch_only" == --fetch-only ]]; then
  echo "Проверены настоящий crate (Cargo.lock SHA-256), dist ONNX $version, commit $commit и submodules; компиляция НЕ выполнялась."
  exit 0
fi
for tool in cmake ninja clang cargo rustc xcrun; do
  command -v "$tool" || { echo "Отсутствует инструмент: $tool" >&2; exit 1; }
done
cmake --version
ninja --version
clang --version
cargo --version
xcrun --show-sdk-path
python3 - <<'PY'
import re, subprocess, sys
if sys.version_info < (3, 11):
    raise SystemExit('Нужен Python >= 3.11 (tomllib)')
v = re.search(r'(\d+)\.(\d+)', subprocess.check_output(['cmake', '--version'], text=True))
if not v or tuple(map(int, v.groups())) < (3, 28):
    raise SystemExit('ONNX Runtime 1.31 требует CMake >= 3.28')
PY
# Обычный C/C++ CPU build не требует numpy/onnx/wheel: pybind/wheel/tests выключены.
# Изолированный Python + flatbuffers убирает optional-import diagnostic build.py.
# Полный requirements.txt официального wheel CI здесь намеренно не устанавливается.
python3 -m venv "$work/venv"
"$work/venv/bin/python" -m pip install flatbuffers
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-15.0}"
# Оставляем весь native _deps layout: именно его читает ort-sys static_link.
# Никаких reduced-ops/minimal моделей: fastembed получает полноценный CPU EP.
"$work/venv/bin/python" "$source_dir/tools/ci_build/build.py" \
  --build_dir "$work/build" --update --build --config Release \
  --parallel "${ONNX_BUILD_JOBS:-3}" --skip_tests --skip_submodule_sync \
  --cmake_generator Ninja --osx_arch x86_64 \
  --cmake_extra_defines \
    "CMAKE_OSX_DEPLOYMENT_TARGET=$MACOSX_DEPLOYMENT_TARGET" \
    onnxruntime_BUILD_UNIT_TESTS=OFF onnxruntime_USE_TELEMETRY=OFF \
    onnxruntime_USE_COREML=OFF onnxruntime_USE_WEBGPU=OFF \
    onnxruntime_BUILD_SHARED_LIB=OFF \
  2>&1 | tee "$work/build.log"
# re2 — обычная compiled static library, НЕ header-only. Upstream FetchContent
# объявляет её EXCLUDE_FROM_ALL: static ORT targets берут headers, но не линкуют
# dependency closure. ort-sys всё равно требует libre2.a — строим явный target.
cmake --build "$work/build/Release" --config Release --target re2 \
  --parallel "${ONNX_BUILD_JOBS:-3}" 2>&1 | tee -a "$work/build.log"
export ORT_LIB_LOCATION="$work/build/Release"
# ORT_LIB_PATH имеет приоритет над LOCATION; задаём оба явно.
export ORT_LIB_PATH="$ORT_LIB_LOCATION"
# LOCATION уже указывает на Release. Непустой PROFILE пропускает первые
# layouts (нет Release/Release/libonnxruntime_common.a), затем fallback ищет
# ../_deps вместо настоящего Release/_deps. Пустой PROFILE чинит layout,
# но НЕ создаёт отсутствующие EXCLUDE_FROM_ALL архивы (например re2).
export ORT_LIB_PROFILE=''
export ORT_PREFER_DYNAMIC_LINK=0
export ORT_SKIP_DOWNLOAD=1
# Исполняем настоящий build.rs проверенного crate (без download/pkg-config
# features): его полный список link directives — контракт, не ручная копия.
rustc --edition=2024 -Adead_code "$ort_source/build/main.rs" -o "$work/ort-link-contract"
TARGET=x86_64-apple-darwin CARGO_CFG_TARGET_OS=macos CARGO_CFG_TARGET_ARCH=x86_64 \
  "$work/ort-link-contract" > "$work/static-link-directives.txt"
# Проверяем ВСЕ requested архивы одновременно; передаём реальные search paths
# и дополнение transitive closure (например absl_civil_time/tracing_internal),
# которых нет в списке ort-sys. Никаких заглушек и изменений third-party crate.
python3 "$root/scripts/onnx_static_closure.py" "$ORT_LIB_PATH" \
  "$work/static-link-directives.txt" "$work/static-closure-env.sh" > "$work/static-closure.json"
source "$work/static-closure-env.sh"
# Отдельный настоящий consumer использует именно build.rs проверенного ort-sys.
# Он обнаружит неполное static dependency closure до долгой сборки Tauri.
probe="$work/probe"
mkdir -p "$probe/src"
python3 - "$probe/Cargo.toml" "$ort_source" <<'PY'
import json, sys
from pathlib import Path
Path(sys.argv[1]).write_text('[package]\nname = "moji-onnx-probe"\nversion = "0.0.0"\nedition = "2021"\n'
    '[workspace]\n[dependencies]\nort-sys = { path = ' + json.dumps(sys.argv[2]) + ', features = ["api-31"] }\n')
PY
cat > "$probe/src/main.rs" <<'RS'
use ort_sys::*;
use std::{ffi::{CStr, CString}, ptr};
unsafe fn check(api: &OrtApi, status: OrtStatusPtr) {
    if !status.0.is_null() {
        let error = CStr::from_ptr((api.GetErrorMessage)(status.0)).to_string_lossy().into_owned();
        (api.ReleaseStatus)(status.0);
        panic!("ONNX Runtime: {error}");
    }
}
fn main() { unsafe {
    let base = &*OrtGetApiBase();
    let version = CStr::from_ptr((base.GetVersionString)()).to_str().unwrap();
    assert_eq!(version, "1.31.0", "Недопустимая версия ORT (возможно, dylib sherpa)");
    let api_ptr = (base.GetApi)(ORT_API_VERSION);
    assert!(!api_ptr.is_null(), "Нет требуемой C API");
    let api = &*api_ptr;
    let mut providers = ptr::null_mut();
    let mut count = 0;
    check(api, (api.GetAvailableProviders)(&mut providers, &mut count));
    let names: Vec<_> = std::slice::from_raw_parts(providers, count as usize).iter()
        .map(|&p| CStr::from_ptr(p).to_string_lossy().into_owned()).collect();
    assert!(names.iter().any(|n| n == "CPUExecutionProvider"));
    check(api, (api.ReleaseAvailableProviders)(providers, count));
    let id = CString::new("moji-static-onnx-probe").unwrap();
    let mut env = ptr::null_mut();
    check(api, (api.CreateEnv)(OrtLoggingLevel::ORT_LOGGING_LEVEL_WARNING, id.as_ptr(), &mut env));
    let mut options = ptr::null_mut();
    check(api, (api.CreateSessionOptions)(&mut options));
    let model = CString::new(std::env::args().nth(1).expect("model path")).unwrap();
    let mut session = ptr::null_mut();
    check(api, (api.CreateSession)(env, model.as_ptr(), options, &mut session));
    (api.ReleaseSession)(session);
    (api.ReleaseSessionOptions)(options);
    (api.ReleaseEnv)(env);
    println!("ONNX Runtime {version}; static ort-sys C API; CPU session created; {names:?}");
}}
RS
# Собственный lock probe не меняет ни одну зависимость приложения.
(cd "$probe" && cargo generate-lockfile)
CARGO_TARGET_DIR="$work/probe-target" cargo run --locked --release \
  --manifest-path "$probe/Cargo.toml" --target x86_64-apple-darwin \
  -- "$source_dir/onnxruntime/test/testdata/mul_1.onnx" 2>&1 | tee "$work/probe.log"
probe_binary="$work/probe-target/x86_64-apple-darwin/release/moji-onnx-probe"
xcrun lipo -verify_arch x86_64 "$probe_binary"
xcrun otool -L "$probe_binary" | tee "$work/probe-dylibs.txt"
if grep -i 'onnxruntime.*dylib' "$work/probe-dylibs.txt"; then
  echo 'Ошибка: probe слинкован с динамическим ONNX Runtime вместо static source-build' >&2; exit 1;
fi
# Создаём env только после успешной реальной линковки, проверки версии/CPU session.
printf "export ORT_LIB_LOCATION=%q\nexport ORT_LIB_PATH=%q\nexport ORT_LIB_PROFILE=''\nexport ORT_PREFER_DYNAMIC_LINK=0\nexport ORT_SKIP_DOWNLOAD=1\n" \
  "$ORT_LIB_LOCATION" "$ORT_LIB_PATH" > "$work/ort-env.sh"
cat "$work/static-closure-env.sh" >> "$work/ort-env.sh"
mkdir -p "$root/artifacts/macos/onnxruntime"
cp "$work/config.json" "$work/submodules.txt" "$work/build/Release/CMakeCache.txt" \
  "$work/probe.log" "$work/probe-dylibs.txt" "$work/static-link-directives.txt" \
  "$work/static-closure.json" "$root/artifacts/macos/onnxruntime/"
cp "$source_dir/LICENSE" "$root/artifacts/macos/onnxruntime/LICENSE.txt"
# Скрипт source-build и checkout остаются в MACOS_BUILD_DIR для диагностики/повтора.
echo "ONNX Runtime $version: проверен static CPU consumer; env: $work/ort-env.sh"
