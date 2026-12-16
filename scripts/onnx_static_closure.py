"""Проверка настоящих ort-sys directives и дополнение source-built static closure.

Не создаёт/не переименовывает библиотеки и не меняет third-party crate. Вызывать
после CMake build (включая re2). Нативную линковку/версию/CPU проверяет Rust probe.
"""
import json
import os
from pathlib import Path
import shlex
import sys


def prepare(build, directives, environment):
    build = build.resolve()
    requested = set()
    for line in directives.splitlines():
        if line.startswith('cargo:rustc-link-lib=static='):
            requested.add(line.split('=static=', 1)[1])
    if 'onnxruntime_session' not in requested or 're2' not in requested:
        raise ValueError('Не получен full static source-build контракт ort-sys')
    # Только build output, не vendored *-src, CMake compiler checks или test fixtures.
    candidates = list(build.glob('lib*.a')) + list((build / 'model_package').glob('lib*.a'))
    for dependency in sorted((build / '_deps').glob('*-build')):
        candidates.extend(p for p in dependency.rglob('lib*.a') if 'CMakeFiles' not in p.parts)
    archives = {}
    for path in sorted(candidates):
        name = path.name[3:-2]
        if name in archives:
            raise ValueError(f'Неоднозначный static archive {name}: {archives[name]}, {path}')
        archives[name] = path
    missing = sorted(requested - archives.keys())
    if missing:
        raise ValueError('Отсутствуют static archives: ' + ', '.join(missing))
    # Cargo отдаёт приоритет ENCODED; сохраняем пользовательские флаги без потери
    # пробелов в путях. -lstatic для всех rlib размножал бы Abseil в каждом crate;
    # дополнительные архивы нужны только на финальной линковке executable/test.
    if 'CARGO_ENCODED_RUSTFLAGS' in environment:
        flags = environment['CARGO_ENCODED_RUSTFLAGS'].split('\x1f') if environment['CARGO_ENCODED_RUSTFLAGS'] else []
    else:
        flags = shlex.split(environment.get('RUSTFLAGS', ''))
    flags.extend('-Lnative=' + str(p) for p in sorted({p.parent for p in archives.values()}))
    supplemental = [str(archives[name]) for name in sorted(archives.keys() - requested)]
    flags.extend('-Clink-arg=' + p for p in supplemental)
    report = dict(requested_count=len(requested), archive_count=len(archives),
                  supplemental_archives=supplemental,
                  archives={name: str(path) for name, path in sorted(archives.items())})
    return 'export CARGO_ENCODED_RUSTFLAGS=' + shlex.quote('\x1f'.join(flags)) + '\n', report


def main():
    build, directives, output = map(Path, sys.argv[1:])
    # Никогда не оставить успешный env от прежней попытки после ошибки.
    output.unlink(missing_ok=True)
    try:
        shell, report = prepare(build, directives.read_text(), os.environ)
    except ValueError as error:
        raise SystemExit(str(error)) from error
    output.write_text(shell)
    print(json.dumps(report, ensure_ascii=False, indent=2))


if __name__ == '__main__':
    main()
