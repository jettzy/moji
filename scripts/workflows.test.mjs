import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const read = path => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');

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
