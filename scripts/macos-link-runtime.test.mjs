import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, writeFileSync, rmSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test, { after } from 'node:test';

// Компилируем настоящий build.rs; заглушаем только несвязанный tauri-build.
const dir = mkdtempSync(join(tmpdir(), 'moji-link-runtime-'));
after(() => rmSync(dir, { recursive: true, force: true }));
const rustc = process.env.RUSTC || 'rustc';
function compile(args) {
  const result = spawnSync(rustc, args, { encoding: 'utf8' });
  assert.equal(result.status, 0, String(result.error || '') + result.stdout + result.stderr);
}
const stub = join(dir, 'tauri_build.rs');
writeFileSync(stub, 'pub fn build() { println!("tauri-build-stub-called"); }');
const rlib = join(dir, 'libtauri_build.rlib');
compile(['--crate-name', 'tauri_build', '--crate-type', 'rlib', stub, '-o', rlib]);
const executable = join(dir, 'build-script');
compile(['--edition=2021', fileURLToPath(new URL('../rust-app/src-tauri/build.rs', import.meta.url)),
  '--extern', `tauri_build=${rlib}`, '-o', executable]);

function run({ target = 'macos', archive = true, stdout, stderr = '', status = 0, missingXcrun = false } = {}) {
  const fixture = mkdtempSync(join(dir, 'case-'));
  const resource = join(fixture, 'Apple Clang', 'lib', 'clang', '17');
  const native = join(resource, 'lib', 'darwin');
  mkdirSync(native, { recursive: true });
  if (archive) writeFileSync(join(native, 'libclang_rt.osx.a'), '');
  const calls = join(fixture, 'xcrun-args');
  const bin = join(fixture, 'bin');
  mkdirSync(bin);
  if (!missingXcrun) writeFileSync(join(bin, 'xcrun'), `#!/bin/sh
printf '%s\\n' "$@" > "$FAKE_CALLS"
printf '%s' "$FAKE_STDOUT"
printf '%s' "$FAKE_STDERR" >&2
exit "$FAKE_STATUS"
`, { mode: 0o755 });
  const result = spawnSync(executable, [], { encoding: 'utf8', env: {
    ...process.env, PATH: bin, CARGO_CFG_TARGET_OS: target,
    CARGO_FEATURE_CUDA: '', FAKE_CALLS: calls, FAKE_STDOUT: stdout ?? `${resource}\n`,
    FAKE_STDERR: stderr, FAKE_STATUS: String(status),
  } });
  return { ...result, native, calls };
}

for (const target of ['windows', 'linux']) {
  test(`${target}: нет вызова xcrun и macOS-флагов даже при отсутствии Apple tools`, () => {
    const result = run({ target, missingXcrun: true });
    assert.equal(result.status, 0, result.stderr);
    assert.ok(!result.stdout.includes('clang_rt'));
    assert.ok(!result.stdout.includes('cargo:rustc-link-search='));
    assert.ok(result.stdout.includes('tauri-build-stub-called'));
  });
}

test('macOS: отсутствующий xcrun выдаёт понятную ошибку', () => {
  const result = run({ missingXcrun: true });
  assert.notEqual(result.status, 0);
  assert.ok(result.stderr.includes('не удалось выполнить xcrun clang --print-resource-dir'), result.stderr);
  assert.ok(!result.stdout.includes('cargo:rustc-link-lib='));
});

test('macOS: пустой ответ clang не принимается за каталог runtime', () => {
  const result = run({ stdout: '  \n', stderr: 'empty resource' });
  assert.notEqual(result.status, 0);
  assert.ok(result.stderr.includes('stdout:'), result.stderr);
  assert.ok(result.stderr.includes('stderr: empty resource'), result.stderr);
  assert.ok(!result.stdout.includes('cargo:rustc-link-lib='));
});

test('macOS: ненулевой статус xcrun не маскируется существующим архивом', () => {
  const result = run({ status: 42, stderr: 'xcrun failed' });
  assert.notEqual(result.status, 0);
  for (const text of ['xcrun clang --print-resource-dir', '42', 'stdout:', 'stderr:', 'xcrun failed']) {
    assert.ok(result.stderr.includes(text), result.stderr);
  }
  assert.ok(!result.stdout.includes('cargo:rustc-link-lib='));
});

test('macOS: отсутствие архива останавливает сборку с путём и выводом clang', () => {
  const result = run({ archive: false, stderr: 'clang diagnostic' });
  assert.notEqual(result.status, 0);
  assert.ok(result.stderr.includes(join(result.native, 'libclang_rt.osx.a')), result.stderr);
  assert.ok(result.stderr.includes('stdout:'), result.stderr);
  assert.ok(result.stderr.includes('stderr:'), result.stderr);
  assert.ok(result.stderr.includes('clang diagnostic'), result.stderr);
  assert.ok(!result.stdout.includes('cargo:rustc-link-lib='));
});

test('macOS: настоящий build.rs находит Apple Clang и линкует runtime для всех целей Cargo', () => {
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.ok(result.stdout.includes(`cargo:rustc-link-search=native=${result.native}\n`), result.stdout);
  assert.deepEqual(readFileSync(result.calls, 'utf8').trim().split('\n'), ['clang', '--print-resource-dir']);
  assert.ok(result.stdout.includes('cargo:rustc-link-lib=static=clang_rt.osx\n'));
  assert.ok(!result.stdout.includes('cargo:rustc-link-arg-bins='));
  assert.ok(result.stdout.includes('tauri-build-stub-called'));
});
