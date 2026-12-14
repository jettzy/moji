// Контракты исходников: не заменяют нативные Rust-тесты в CI.
import { readFileSync, writeFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { execFileSync } from 'node:child_process';
import { test } from 'node:test';
import assert from 'node:assert/strict';
const source = name => readFileSync(new URL(name, import.meta.url), 'utf8');
// Compile the actual dependency-free policy functions, varying only cfg! values.
// This exercises macOS planning on Linux without pretending to build a native app.
function rustItem(text, marker) {
  const start = text.indexOf(marker);
  assert.notEqual(start, -1, marker);
  const open = text.indexOf('{', start);
  let depth = 1, end = open + 1;
  while (depth && end < text.length) {
    if (text[end] === '{') depth++;
    if (text[end] === '}') depth--;
    end++;
  }
  assert.equal(depth, 0, marker);
  return text.slice(start, end);
}
test('runtime policy: one macOS archive, shared arm64 runtime, unchanged Windows planning', () => {
  const server = source('server.rs'), setup = source('setup.rs'), install = source('install.rs');
  const dir = mkdtempSync(join(tmpdir(), 'moji-llm-policy-'));
  try {
    for (const [platform, arm] of [['macos', true], ['macos', false], ['windows', false]]) {
      const mac = platform === 'macos';
      const policy = [rustItem(server, 'pub fn gpu_supported()'), rustItem(server, 'impl Build'),
        rustItem(server, 'pub fn exe_path('), rustItem(server, 'pub fn start_by_mode<T>('),
        rustItem(server, 'pub struct ServerConfig'), rustItem(server, 'pub fn server_args('),
        rustItem(install, 'pub struct Artifact'), rustItem(install, 'fn release('),
        rustItem(install, 'pub fn artifacts('), rustItem(install, 'fn macos_artifact('),
        rustItem(setup, 'pub fn missing_builds(')].join('\n')
        .replaceAll('cfg!(target_os = "macos")', String(mac))
        .replaceAll('cfg!(target_arch = "aarch64")', String(arm));
      const code = `
use std::path::{Path, PathBuf};
#[derive(Debug, Clone, Copy, PartialEq, Eq)] enum Build { Cuda, Cpu }
#[derive(Debug, Clone, Copy)] enum DeviceMode { Auto, CpuOnly, GpuOnly }
#[derive(Debug)] enum ServerError { NoCudaBuild, Failed }
const EXE_NAME: &str = "llama-server";
const LLAMA_TAG: &str = "b11882";
${policy}
mod install {
 use super::*;
 const LLAMA_TAG: &str = "b11882";
 const MARKER: &str = ".installed";
 fn build_dir(base: &Path, build: Build) -> PathBuf { base.join(build.dir_name()) }
 use std::fs;
 ${rustItem(install, 'pub fn is_installed(')}
}
fn main() {
 let base = PathBuf::from(std::env::args().nth(1).unwrap());
 let auto = ${mac ? (arm ? 'vec![Build::Cuda]' : 'vec![Build::Cpu]') : 'vec![Build::Cuda, Build::Cpu]'};
 assert_eq!(missing_builds(&base, DeviceMode::Auto), auto, "empty Auto plan");
 let downloads: Vec<_> = auto.iter().flat_map(|b| artifacts(*b)).collect();
 let names: std::collections::HashSet<_> = downloads.iter().map(|a| &a.name).collect();
 assert_eq!(names.len(), downloads.len(), "progress keys must be unique");
 assert_eq!(downloads.iter().map(|a| a.size).sum::<u64>(), ${mac ? (arm ? '16_287_962' : '12_022_765') : '164_707_728 + 24_216_877'});
 assert_eq!(missing_builds(&base, DeviceMode::CpuOnly), vec![Build::Cpu]);
 assert_eq!(missing_builds(&base, DeviceMode::GpuOnly), ${mac && !arm ? 'vec![]' : 'vec![Build::Cuda]'});
 assert_eq!(Build::Cpu.dir_name(), "llama-cpu");
 assert_eq!(Build::Cuda.dir_name(), "${mac && arm ? 'llama-cpu' : mac ? 'llama-metal' : 'llama-cuda'}");
 let cfg = ServerConfig { model: "m.gguf".into(), ctx_size: 4096, log_dir: ".".into(), cuda_dir: None };
 let cpu = server_args(&cfg, 1, Build::Cpu).join(" ");
 let gpu = server_args(&cfg, 1, Build::Cuda).join(" ");
 assert!(cpu.contains("-ngl 0"));
 assert_eq!(cpu.contains("--device none --no-op-offload"), ${mac});
 assert!(!gpu.contains("-ngl") && !gpu.contains("--device") && !gpu.contains("--no-op-offload"));
 let mut tried = vec![];
 let result = start_by_mode(DeviceMode::Auto, |_| true, |b| {
   tried.push(b);
   if b == Build::Cuda { Err(ServerError::Failed) } else { Ok(()) }
 }).unwrap();
 assert_eq!(result.1, Build::Cpu);
 assert_eq!(tried, ${mac && !arm ? 'vec![Build::Cpu]' : 'vec![Build::Cuda, Build::Cpu]'});
 if ${mac && !arm} {
   assert!(matches!(start_by_mode(DeviceMode::GpuOnly, |_| true, |_| -> Result<(), ServerError> { panic!("GPU-only must not start CPU") }), Err(ServerError::NoCudaBuild)));
 }
 for build in [Build::Cpu, Build::Cuda] {
   std::fs::create_dir_all(&base).unwrap();
   let dir = base.join(build.dir_name());
   std::fs::create_dir_all(&dir).unwrap();
   std::fs::write(exe_path(&base, build), b"exe").unwrap();
   std::fs::write(dir.join(".installed"), b"b11882").unwrap();
   assert!(missing_builds(&base, DeviceMode::Auto).is_empty() || (${mac && !arm} && build == Build::Cuda));
   if ${mac && arm} {
     assert!(missing_builds(&base, DeviceMode::CpuOnly).is_empty());
     assert!(missing_builds(&base, DeviceMode::GpuOnly).is_empty());
     assert_eq!(exe_path(&base, Build::Cpu), exe_path(&base, Build::Cuda));
   }
   std::fs::remove_dir_all(&base).unwrap();
 }
}`;
      const file = join(dir, 'policy.rs'), binary = join(dir, 'policy');
      writeFileSync(file, code);
      execFileSync(process.env.RUSTC || 'rustc', ['--edition=2021', file, '-o', binary], { stdio: 'pipe' });
      execFileSync(binary, [join(dir, `${platform}-${arm}`)], { stdio: 'pipe' });
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
test('macOS выбирает Metal только на arm64 и CPU полностью отключает GPU', () => {
  const s = source('server.rs');
  for (const token of ['pub fn gpu_supported()', 'llama-metal', '--no-op-offload', '--device', 'none']) assert.ok(s.includes(token), token);
  assert.ok(source('setup.rs').includes('gpu_supported()'));
  assert.ok(source('install.rs').includes('arg("--version")'), 'нативный smoke запускает установленный сервер');
});
test('tar.gz проходит валидацию путей и ссылок до извлечения', () => {
  const s = source('install.rs');
  assert.match(s, /extract_tar_gz\(z, &staging\)/);
  const a = source('archive.rs');
  for (const token of ['validate_listing', 'UnsafePath', 'strip-components=1', 'no-same-owner', 'no-same-permissions', 'set_permissions']) assert.ok(a.includes(token), token);
});
test('macOS использует проверенные официальные архивы обеих архитектур', () => {
  const s = source('install.rs');
  for (const token of ['llama-b11882-bin-macos-arm64.tar.gz', '16_287_962', 'b9cdda9bc06af0206af83837e6094c260a3d5ac475e4c9aa44e349cffceb9641', 'llama-b11882-bin-macos-x64.tar.gz', '12_022_765', '813088df1e4a26378832a61d5ba8d70ee29e7272851d305fc87fcd54e25212b3']) assert.ok(s.includes(token), token);
  assert.match(s, /cfg!\(target_os = "macos"\)/);
});
