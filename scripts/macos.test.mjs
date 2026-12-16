import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { spawnSync } from 'node:child_process';

test('smoke действительно кодирует и декодирует WAV и MP3', { skip: spawnSync('ffmpeg', ['-version']).status !== 0 }, () => {
  const script = read('scripts/smoke-macos.py');
  assert.ok(script.includes('def smoke_audio('), 'Изолированная проверка настоящего FFmpeg');
  const result = spawnSync('python3', ['-c', `
import importlib.util, os, shutil, tempfile
from pathlib import Path
spec = importlib.util.spec_from_file_location('smoke', 'scripts/smoke-macos.py')
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
with tempfile.TemporaryDirectory() as tmp:
    sizes = module.smoke_audio(Path(shutil.which('ffmpeg')), os.environ.copy(), Path(tmp))
    assert sizes == {'wav': 32000, 'mp3': 32000}, sizes
`], { encoding: 'utf8' });
  assert.equal(result.status, 0, result.stdout + result.stderr);
});
const read = p => readFileSync(new URL(`../${p}`, import.meta.url), 'utf8');
const config = p => JSON.parse(read(`rust-app/src-tauri/${p}`));
test('macOS собирает обе архитектуры и публикует только артефакты', () => {
  const workflow = read('.github/workflows/build-macos.yml');
  for (const token of ['pull_request:', 'workflow_dispatch:', 'branches: [main]', 'macos-15-intel', 'macos-15', 'aarch64-apple-darwin', 'x86_64-apple-darwin', 'actions/upload-artifact@v4', 'if-no-files-found: error', 'contents: read']) assert.ok(workflow.includes(token), token);
  assert.ok(!workflow.includes('gh release'));
  const build = read('scripts/build-macos.sh');
  for (const token of ['--no-default-features', '--features metal', 'stage-runtime-macos.py', 'hdiutil create', 'hdiutil verify', 'codesign --verify']) assert.ok(build.includes(token), token);
  const ffmpeg = read('scripts/build-ffmpeg-macos.sh');
  for (const token of ['22b33bc19642b4bb46470fb06dd78706c07d8eb9', '--disable-gpl', '--disable-nonfree', '--disable-autodetect', 'COPYING.LGPLv3']) assert.ok(ffmpeg.includes(token), token);
});
test('старый configure LAME получает поддерживаемую тройку Apple Silicon', () => {
  const script = read('scripts/build-ffmpeg-macos.sh');
  for (const token of ['aarch64-apple-darwin', '--build="$lame_build"']) assert.ok(script.includes(token), token);
});
test('FFmpeg включает закреплённый LGPL MP3-кодер без GPL-декодера LAME', () => {
  const script = read('scripts/build-ffmpeg-macos.sh');
  for (const token of ['lame/3.100/lame-3.100.tar.gz',
    'ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e',
    'shasum -a 256 -c', '--enable-libmp3lame', '--disable-decoder', '--disable-frontend',
    '--disable-shared', '--enable-static', 'lame-LICENSE.txt', 'lame-SOURCE.txt',
    'lame-source.tar.gz', 'lame-config.log', 'lame-build.txt']) assert.ok(script.includes(token), token);
});
test('CI использует готовые инструменты Intel, не запускает их обновление из исходников', () => {
  const workflow = read('.github/workflows/build-macos.yml');
  assert.ok(workflow.includes('if ! command -v "$tool"'));
  assert.ok(workflow.includes('HOMEBREW_NO_INSTALL_UPGRADE=1'));
  assert.ok(!workflow.includes('brew install cmake ninja pkg-config'));
});

test('Intel сохраняет исходную сборку ONNX даже после сбоя probe', () => {
  const workflow = read('.github/workflows/build-macos.yml');
  assert.ok(workflow.includes('actions/cache/restore@v4'));
  assert.ok(workflow.includes('actions/cache/save@v4'));
  assert.match(workflow, /if:.*always\(\).*x86_64/);
  assert.ok(workflow.includes('path: .macos-build/onnxruntime'));
  assert.ok(workflow.includes('.macos-build/onnxruntime/build/Release/CMakeCache.txt'));
  assert.ok(workflow.includes("'scripts/onnx_static_closure.py'"));
  assert.ok(workflow.includes("'scripts/fixtures/**'"));
});

test('bundle не использует пустой массив под nounset системного Bash 3.2', () => {
  const build = read('scripts/build-macos.sh');
  assert.ok(!build.includes('bundle_features=('), 'Пустой массив с set -u ломается в Bash 3.2');
  assert.ok(build.includes('if [[ "$arch" == arm64 ]]; then'));
  assert.ok(build.includes('npm run tauri -- bundle --target "$target" --bundles app --features metal'));
  assert.match(build, /else\s+npm run tauri -- bundle --target "\$target" --bundles app\s+fi/);
});

test('ресурсы Windows отделены от macOS без изменения контракта заглушек', () => {
  assert.deepEqual(config('tauri.conf.json').bundle.resources, {});
  assert.deepEqual(config('tauri.windows.conf.json').bundle.resources, {
    'runtime/*.exe': './', 'runtime/*.dll': './', 'runtime/*.txt': './'
  });
  const mac = config('tauri.macos.conf.json');
  assert.deepEqual(mac.bundle.targets, ['app']);
  assert.deepEqual(mac.bundle.resources, { 'runtime-macos/': './' });
  assert.equal(mac.bundle.macOS.signingIdentity, '-');
});
test('macOS повторно использует нативные зависимости, но заново проверяет установщик', () => {
  const workflow = read('.github/workflows/build-macos.yml');
  const build = read('scripts/build-macos.sh');
  const caches = workflow.slice(workflow.indexOf('- name: Кэш FFmpeg'), workflow.indexOf('- name: Сборка и проверка подключённого DMG'));
  assert.match(caches, /macos-ffmpeg-v1-\$\{\{ matrix\.target \}\}-\$\{\{ steps\.native-cache\.outputs\.sdk \}\}-\$\{\{ hashFiles\('scripts\/build-ffmpeg-macos\.sh'\) \}\}/);
  assert.match(caches, /artifacts\/macos\/ffmpeg-source\.tar\.gz/);
  assert.match(caches, /artifacts\/macos\/lame-source\.tar\.gz/);
  assert.match(caches, /macos-cargo-v2-\$\{\{ matrix\.target \}\}-\$\{\{ steps\.native-cache\.outputs\.sdk \}\}-\$\{\{ steps\.native-cache\.outputs\.rust \}\}/);
  assert.match(caches, /\.macos-build\/target\/\$\{\{ matrix\.target \}\}\/release\/\.fingerprint/);
  assert.match(caches, /\.macos-build\/target\/sherpa-onnx-prebuilt/);
  assert.match(caches, /~\/Library\/Caches\/ort\.pyke\.io\/dfbin\/\$\{\{ matrix\.target \}\}/);
  assert.doesNotMatch(caches, /release\/bundle|\.dmg/);
  assert.match(build, /if ! ffmpeg_cache_ready; then\s+bash scripts\/build-ffmpeg-macos\.sh/);
  assert.match(build, /cargo test --locked --lib --release/);
  assert.match(build, /hdiutil verify "\$image"/);
  assert.match(build, /python3 scripts\/smoke-macos\.py/);
});
