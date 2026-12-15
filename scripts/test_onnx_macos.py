"""Контракт Intel source-build; не имитация успешной нативной сборки."""
import json
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts/build-onnx-macos.sh"


class OnnxMacosTests(unittest.TestCase):
    def test_pinned_configuration_is_available_without_a_mac(self):
        result = subprocess.run(["bash", str(SCRIPT), "--print-config"], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        config = json.loads(result.stdout)
        self.assertEqual(config["ort_sys"], "2.0.0-rc.15")
        self.assertEqual(config["onnxruntime"], "1.31.0")
        self.assertEqual(config["commit"], "402979ac1bef89dcd55add41eaa7277c407599eb")
        self.assertEqual(config["target"], "x86_64-apple-darwin")
        self.assertEqual(config["link"], "static")
        self.assertEqual(config["ort_sys_sha256"], "8d22b0417f1838db5a3ac0b3f98dfe39f6fb73624aa0a27c6bbb5040b9c7db2b")

    def test_native_build_is_rejected_on_linux_before_fetch(self):
        import platform
        if platform.system() == 'Darwin':
            self.skipTest('Проверка Linux guard')
        result = subprocess.run(['bash', str(SCRIPT)], capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('нативный Intel Mac', result.stderr)

    def test_lipo_architecture_check_places_input_before_variadic_arch_list(self):
        import shlex
        lines = [line for line in SCRIPT.read_text().splitlines() if line.startswith('xcrun lipo ')]
        self.assertEqual(len(lines), 1)
        self.assertEqual(shlex.split(lines[0]), ['xcrun', 'lipo', '$probe_binary', '-verify_arch', 'x86_64'])

    def test_source_build_contract_preserves_full_cpu_and_static_ort_layout(self):
        source = SCRIPT.read_text()
        for required in ('--fetch-only', 'git submodule update --init --recursive',
                         'build/download/dist.tsv', 'ORT_LIB_LOCATION', 'ORT_LIB_PATH',
                         'export ORT_LIB_LOCATION="$work/build/Release"',
                         "export ORT_LIB_PROFILE=''", 'ORT_PREFER_DYNAMIC_LINK=0', 'ORT_SKIP_DOWNLOAD=1',
                         '--update --build', '--config Release', '--osx_arch x86_64',
                         'onnxruntime_BUILD_UNIT_TESTS=OFF', 'onnxruntime_USE_TELEMETRY=OFF',
                         'CMAKE_OSX_DEPLOYMENT_TARGET', 'cargo run --locked',
                         'OrtGetApiBase', 'CreateSession', 'CPUExecutionProvider',
                         '--target re2', 'onnx_static_closure.py',
                         '"$ort_source/build/main.rs"', 'static-link-directives.txt',
                         'source "$work/static-closure-env.sh"',
                         'cat "$work/static-closure-env.sh" >> "$work/ort-env.sh"'):
            with self.subTest(required=required):
                self.assertIn(required, source)
        self.assertNotIn('--minimal_build', source)
        self.assertNotIn('--build_shared_lib', source)
        self.assertNotIn('ORT_DYLIB_PATH', source)

    def test_failed_source_fetch_preserves_diagnostics_not_a_success_env(self):
        import os
        import shutil
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            repo = Path(directory) / 'repo'
            (repo / 'scripts').mkdir(parents=True)
            (repo / 'rust-app/src-tauri').mkdir(parents=True)
            shutil.copyfile(SCRIPT, repo / 'scripts/build-onnx-macos.sh')
            shutil.copyfile(ROOT / 'rust-app/src-tauri/Cargo.lock', repo / 'rust-app/src-tauri/Cargo.lock')
            tools = Path(directory) / 'bin'
            tools.mkdir()
            curl = tools / 'curl'
            curl.write_text('#!/bin/sh\n# Явная имитация сетевой ОШИБКИ, не данных upstream.\nexit 28\n')
            curl.chmod(0o755)
            work = Path(directory) / 'work'
            result = subprocess.run(['bash', str(repo / 'scripts/build-onnx-macos.sh'), '--fetch-only'],
                                    env=dict(os.environ, PATH=str(tools) + os.pathsep + os.environ['PATH'],
                                             MACOS_BUILD_DIR=str(work)), capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('ONNX source-build остановлен', result.stderr)
            self.assertTrue((repo / 'artifacts/macos/onnxruntime/config.json').is_file())
            self.assertFalse((work / 'onnxruntime/ort-env.sh').exists())

    def test_only_intel_branch_integrates_the_source_runtime(self):
        source = (ROOT / 'scripts/build-macos.sh').read_text()
        self.assertIn('bash scripts/build-onnx-macos.sh', source)
        self.assertIn('source "$MACOS_BUILD_DIR/onnxruntime/ort-env.sh"', source)
        intel_guard = source.index('if [[ "$arch" == x86_64 ]]; then')
        setup = source.index('bash scripts/build-onnx-macos.sh')
        end_guard = source.index('\nfi', intel_guard)
        self.assertLess(intel_guard, setup)
        self.assertLess(setup, end_guard)
        self.assertLess(end_guard, source.index('npm run tauri'))


class VerifiedOrtSourceContractTests(unittest.TestCase):
    """Опциональный harness настоящего build.rs; пустые .a — только layout fixtures.

    ONNX_ORT_SYS_SOURCE указывает на распакованный, проверенный по Cargo.lock crate.
    Это проверка emit/link-контракта на Linux, НЕ проверка Mach-O/нативной линковки.
    """
    @classmethod
    def setUpClass(cls):
        import os
        value = os.environ.get('ONNX_ORT_SYS_SOURCE')
        if not value:
            raise unittest.SkipTest('Для upstream harness задайте ONNX_ORT_SYS_SOURCE')
        cls.ort = Path(value)

    def test_real_build_rs_selects_static_release_dependency_closure(self):
        import os
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            temp = Path(directory)
            build = temp / 'build'
            release = build / 'Release'
            release.mkdir(parents=True)
            for name in ('common', 'flatbuffers', 'framework', 'graph', 'lora', 'mlas',
                         'optimizer', 'providers', 'session', 'util'):
                (release / f'libonnxruntime_{name}.a').touch()
            protobuf = release / '_deps/protobuf-build'
            protobuf.mkdir(parents=True)
            (protobuf / 'libprotobuf-lite.a').touch()
            executable = temp / 'ort-build-script'
            import tomllib
            edition = tomllib.loads((self.ort / 'Cargo.toml').read_text())['package']['edition']
            compiled = subprocess.run(['rustc', f'--edition={edition}', str(self.ort / 'build/main.rs'),
                                       '-o', str(executable)], capture_output=True, text=True)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            environment = dict(os.environ, TARGET='x86_64-apple-darwin',
                               CARGO_CFG_TARGET_OS='macos', CARGO_CFG_TARGET_ARCH='x86_64',
                               ORT_LIB_PATH=str(release), ORT_LIB_LOCATION='/must-not-be-selected',
                               ORT_LIB_PROFILE='', ORT_PREFER_DYNAMIC_LINK='0',
                               ORT_SKIP_DOWNLOAD='1')
            result = subprocess.run([str(executable)], env=environment, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            for directive in ('static=onnxruntime_session', 'static=onnxruntime_mlas',
                              'static=protobuf-lite', 'static=onnx_proto', 'static=cpuinfo',
                              'static=re2', 'static=absl_base', 'framework=Foundation',
                              'framework=CoreML', 'cargo:rustc-link-lib=c++', str(protobuf)):
                self.assertIn(directive, result.stdout)
            self.assertNotIn('/must-not-be-selected', result.stdout)
            self.assertNotIn('cargo:rustc-link-lib=onnxruntime\n', result.stdout)
            # PROFILE='' корректно устраняет /Release в dependency paths,
            # но не может создать отсутствующий libre2.a.
            wrong = subprocess.run([str(executable)], env=dict(environment, ORT_LIB_PROFILE='Release'),
                                   capture_output=True, text=True)
            for emitted, expected_path in ((wrong.stdout, build / '_deps/re2-build'),
                                           (result.stdout, release / '_deps/re2-build')):
                search_paths = [Path(line.split('=native=', 1)[1]) for line in emitted.splitlines()
                                if line.startswith('cargo:rustc-link-search=native=')]
                self.assertIn(expected_path, search_paths)
            self.assertIn('static=re2', result.stdout)
            self.assertFalse((release / '_deps/re2-build/libre2.a').exists())

    def test_upstream_cmake_generates_compiled_re2_excluded_from_all(self):
        import os
        import tempfile
        re2 = os.environ.get('ONNX_RE2_SOURCE')
        abseil = os.environ.get('ONNX_ABSEIL_SOURCE')
        if not re2 or not abseil:
            self.skipTest('Для CMake harness задайте ONNX_RE2_SOURCE и ONNX_ABSEIL_SOURCE (deps.txt SHA1)')
        with tempfile.TemporaryDirectory() as directory:
            temp = Path(directory)
            (temp / 'CMakeLists.txt').write_text(
                'cmake_minimum_required(VERSION 3.24)\nproject(ort_deps_contract LANGUAGES CXX)\n'
                'set(CMAKE_CXX_STANDARD 17)\nset(ABSL_BUILD_TESTING OFF)\n'
                'set(ABSL_PROPAGATE_CXX_STD ON)\nset(ABSL_ENABLE_INSTALL ON)\nset(RE2_BUILD_TESTING OFF)\n'
                'set(BUILD_SHARED_LIBS OFF)\n'
                'add_subdirectory("' + abseil + '" _deps/abseil_cpp-build EXCLUDE_FROM_ALL)\n'
                'add_subdirectory("' + re2 + '" _deps/re2-build EXCLUDE_FROM_ALL)\n'
                'file(GENERATE OUTPUT "${CMAKE_BINARY_DIR}/re2-archive.txt" CONTENT "$<TARGET_FILE:re2>\\n")\n')
            build = temp / 'Release'
            result = subprocess.run(['cmake', '-G', 'Ninja', '-S', str(temp), '-B', str(build)],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            archive = Path((build / 're2-archive.txt').read_text().strip())
            self.assertEqual(archive, build / '_deps/re2-build/libre2.a')
            result = subprocess.run(['cmake', '--build', str(build)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertFalse(archive.exists(), 'EXCLUDE_FROM_ALL не должен собираться сам')
            result = subprocess.run(['ninja', '-C', str(build), '-n', 're2'], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('Linking CXX static library _deps/re2-build/libre2.a', result.stdout)
            self.assertIn('libabsl_civil_time.a', result.stdout)
            self.assertIn('libabsl_tracing_internal.a', result.stdout)

    def test_real_native_archive_inventory_is_checked_and_completed(self):
        import os
        import shlex
        import tempfile
        with tempfile.TemporaryDirectory(prefix='onnx layout ') as directory:
            temp = Path(directory)
            release = temp / 'Release'
            layout = json.loads((ROOT / 'scripts/fixtures/onnx-intel-static-layout.json').read_text())
            # Явные layout fixtures: это не исполняемые/поддельные native artifacts.
            for relative in layout['archives']:
                archive = release / relative
                archive.parent.mkdir(parents=True, exist_ok=True)
                archive.touch()
            executable = temp / 'build-script'
            result = subprocess.run(['rustc', '--edition=2024', '-Adead_code',
                                     str(self.ort / 'build/main.rs'), '-o', str(executable)],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            environment = dict(os.environ, TARGET='x86_64-apple-darwin',
                               CARGO_CFG_TARGET_OS='macos', CARGO_CFG_TARGET_ARCH='x86_64',
                               ORT_LIB_PATH=str(release), ORT_LIB_PROFILE='',
                               ORT_PREFER_DYNAMIC_LINK='0', ORT_SKIP_DOWNLOAD='1')
            result = subprocess.run([str(executable)], env=environment, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            directives = temp / 'directives.txt'
            directives.write_text(result.stdout)
            helper = ROOT / 'scripts/onnx_static_closure.py'
            env_file = temp / 'closure.sh'
            command = ['python3', str(helper), str(release), str(directives), str(env_file)]
            result = subprocess.run(command, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('Отсутствуют static archives: re2', result.stderr)
            self.assertFalse(env_file.exists())
            # Именно этот EXCLUDE_FROM_ALL target надо дополнительно собрать в production.
            (release / '_deps/re2-build').mkdir()
            (release / '_deps/re2-build/libre2.a').touch()
            environment['RUSTFLAGS'] = '-C debuginfo=1'
            environment.pop('CARGO_ENCODED_RUSTFLAGS', None)
            result = subprocess.run(command, env=environment, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            report = json.loads(result.stdout)
            self.assertEqual(report['requested_count'], 70)
            self.assertEqual(report['archive_count'], 96)
            self.assertEqual(len(report['supplemental_archives']), 26)
            for name in ('libabsl_civil_time.a', 'libabsl_tracing_internal.a',
                         'libabsl_log_severity.a', 'libflatbuffers.a'):
                self.assertIn(name, [Path(p).name for p in report['supplemental_archives']])
            readback = subprocess.run(['bash', '-c', 'source "$1"; printf "%s" "$CARGO_ENCODED_RUSTFLAGS"',
                                       'test', str(env_file)], capture_output=True, text=True)
            self.assertEqual(readback.returncode, 0, readback.stderr)
            flags = readback.stdout.split('\x1f')
            self.assertEqual(flags[:2], shlex.split(environment['RUSTFLAGS']))
            self.assertIn('-Lnative=' + str(release / '_deps/re2-build'), flags)
            self.assertIn('-Clink-arg=' + str(release / '_deps/abseil_cpp-build/absl/time/libabsl_civil_time.a'), flags)
            self.assertNotIn('-Clink-arg=' + str(release / 'libonnxruntime_session.a'), flags)
            # Проверяется ВЕСЬ requested closure, а не только первая ошибка re2.
            (release / '_deps/re2-build/libre2.a').unlink()
            (release / '_deps/abseil_cpp-build/absl/base/libabsl_base.a').unlink()
            result = subprocess.run(command, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('absl_base, re2', result.stderr)
            self.assertFalse(env_file.exists())

    def test_exact_native_probe_typechecks_with_verified_bindings(self):
        import json
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            temp = Path(directory)
            (temp / 'src').mkdir()
            code = SCRIPT.read_text().split("<<'RS'\n", 1)[1].split('\nRS', 1)[0]
            (temp / 'src/main.rs').write_text(code)
            (temp / 'Cargo.toml').write_text(
                '[package]\nname="moji-probe-typecheck"\nversion="0.0.0"\nedition="2021"\n'
                '[workspace]\n[dependencies]\nort-sys={path=' + json.dumps(str(self.ort)) +
                ',features=["api-31","disable-linking"]}\n')
            result = subprocess.run(['cargo', 'check', '--offline', '--manifest-path',
                                     str(temp / 'Cargo.toml')], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
