import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const read = path => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');

test('Windows готовит черновик релиза версии, не заменяя опубликованный релиз', () => {
  const workflow = read('.github/workflows/build-exe.yml');
  assert.match(workflow, /^\s+tags: \['v\*'\]$/m);
  assert.match(workflow, /\$tag = "v\$version"/);
  assert.match(workflow, /\$env:GITHUB_REF -cne "refs\/tags\/\$tag"/);
  assert.match(workflow, /gh release create \$tag moji-setup\.exe --title "Moji \$version" .*--verify-tag --draft/);
  assert.doesNotMatch(workflow, /gh release (?:delete|upload|edit)\b/);
});

test('macOS собирает установщики для того же тега релиза', () => {
  assert.match(read('.github/workflows/build-macos.yml'), /^\s+tags: \['v\*'\]$/m);
});

test('FFmpeg закреплён на проверенном LGPL-архиве, лицензии и релиз указывают его исходники', () => {
  const stage = read('scripts/stage-runtime.ps1');
  assert.ok(stage.includes('ffmpeg-n8.1.4-18-g22b33bc196-win64-lgpl-8.1'));
  assert.ok(stage.includes('autobuild-2026-12-10-15-30'));
  assert.ok(stage.includes('a00f68c60228cd7ba35e2d6b0be4123b81e073c4108b8e4672a1b329ef344a13'));
  for (const file of ['THIRD-PARTY-NOTICES.md', 'scripts/gen-notices.py', '.github/workflows/build-exe.yml']) {
    assert.ok(read(file).includes('22b33bc196'), `${file}: нужна ссылка на исходники поставляемого FFmpeg`);
  }
});

test('CUDA-сборка использует образ с Visual Studio 2022 вместо плавающего latest', () => {
  const workflow = read('.github/workflows/build-exe.yml');
  assert.match(workflow, /^\s+runs-on: windows-2022\s*$/m, 'MSVC 14.52 на latest вызывает падение cudafe++ с CUDA 13.3');
});

test('установщик получает путь CUDA из существующего выхода action', () => {
  // Контракт Jimver/cuda-toolkit из закреплённого action.yml: outputs.CUDA_PATH.
  const workflow = read('.github/workflows/build-exe.yml');
  const output = workflow.match(/CUDA_PATH:\s*\$\{\{\s*steps\.cuda\.outputs\.([^\s}]+)\s*\}\}/);
  assert.ok(output, 'Шаг сборки должен получать CUDA_PATH от шага cuda');
  assert.equal(output[1], 'CUDA_PATH', 'Несуществующий выход затирает CUDA_PATH пустой строкой');
});

test('Rust CI создаёт заглушки всех runtime-ресурсов до cargo test', () => {
  const workflow = read('.github/workflows/ci.yml');
  const rust = workflow.slice(workflow.indexOf('\n  rust:'));
  const setup = rust.indexOf('foreach ($ext in "exe", "dll", "txt")');
  assert.ok(setup >= 0, 'Чистому раннеру нужны заглушки exe, dll и txt для tauri-build');
  assert.ok(setup < rust.indexOf('- run: cargo test'), 'Ресурсы нужны до запуска build.rs');
  assert.match(rust, /New-Item -ItemType File -Force "runtime\/placeholder\.\$ext"/);
});
