#!/usr/bin/env python3
"""Замыкает Mach-O зависимости, переписывает пути и подписывает после изменений."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess


def run(*args):
    return subprocess.check_output([str(a) for a in args], text=True)


def dependencies(text):
    return [line.strip().split(' (compatibility version', 1)[0]
            for line in text.splitlines()[1:] if line.strip()]


def rpaths(text):
    lines = text.splitlines()
    return [lines[i + 2].strip().split('path ', 1)[1].split(' (offset', 1)[0]
            for i, line in enumerate(lines) if line.strip() == 'cmd LC_RPATH']


def system_library(name):
    return name.startswith(('/usr/lib/', '/System/Library/'))


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def stage(binary, ffmpeg, destination, search, arch):
    destination.mkdir(parents=True, exist_ok=True)
    destination_root = destination.resolve()
    index = {}
    for directory in search:
        for path in directory.rglob('*.dylib'):
            # Результат предыдущего staging уже переписан и подписан: это не исходник.
            if path.resolve().is_relative_to(destination_root):
                continue
            index.setdefault(path.name, []).append(path.resolve())
    executable_dir = binary.parent
    visited = {}
    output = []

    def expand(name, owner):
        return Path(name.replace('@loader_path', str(owner.parent))
                    .replace('@executable_path', str(executable_dir)))

    def resolve(name, owner):
        if name.startswith('@rpath/'):
            suffix = name[len('@rpath/'):]
            candidates = [expand(p, owner) / suffix for p in rpaths(run('otool', '-l', owner))]
        else:
            candidates = [expand(name, owner)]
        candidates += [owner.parent / Path(name).name]
        for candidate in candidates:
            if candidate.is_file():
                return candidate.resolve()
        found = list(dict.fromkeys(index.get(Path(name).name, [])))
        if not found or len({digest(p) for p in found}) != 1:
            raise RuntimeError(f'Неоднозначная или отсутствующая зависимость {name}: {found}')
        return found[0]

    def visit(source, target):
        source = source.resolve()
        if target in visited:
            if visited[target] != source and digest(visited[target]) != digest(source):
                raise RuntimeError(f'Конфликт имён библиотек: {target}')
            return
        visited[target] = source
        architectures = run('lipo', '-archs', source).split()
        if arch not in architectures:
            raise RuntimeError(f'{source}: ожидается {arch}, найдено {architectures}')
        deps = dependencies(run('otool', '-L', source))
        own_id = run('otool', '-D', source).splitlines()[1:]
        if source != target.resolve():
            shutil.copy2(source, target)
        target.chmod(target.stat().st_mode | 0o200)
        # Сначала разрешаем зависимости по исходным LC_RPATH, потом удаляем пути машины сборки.
        for dep in deps:
            if dep in own_id or system_library(dep):
                continue
            resolved = resolve(dep, source)
            child = destination / Path(dep).name
            visit(resolved, child)
            relative = os.path.relpath(child, target.parent)
            run('install_name_tool', '-change', dep, '@loader_path/' + relative, target)
        if own_id:
            run('install_name_tool', '-id', '@loader_path/' + target.name, target)
        for path in rpaths(run('otool', '-l', target)):
            if not system_library(path):
                run('install_name_tool', '-delete_rpath', path, target)
        run('codesign', '--force', '--sign', '-', '--timestamp=none', target)
        run('codesign', '--verify', '--strict', target)
        output.append(target)

    visit(binary, binary)
    visit(ffmpeg, destination / 'ffmpeg')
    # sherpa загружает вспомогательные библиотеки: сохраняем весь набор из каталога профиля.
    seeds = set(binary.parent.glob('*.dylib'))
    for directory in search:
        seeds.update(directory.glob('*.dylib'))
    for path in sorted(seeds):
        if path.resolve().is_relative_to(destination_root):
            continue
        visit(path, destination / path.name)
    if not any('sherpa-onnx-c-api' in p.name for p in output):
        raise RuntimeError('Не найдена обязательная библиотека sherpa-onnx-c-api')
    if not any('onnxruntime' in p.name for p in output):
        raise RuntimeError('Не найдена обязательная библиотека ONNX Runtime')
    # Проверка уже изменённых файлов: ни одного внешнего пути или неразрешимого @rpath.
    for path in output:
        own_id = run('otool', '-D', path).splitlines()[1:]
        for dep in dependencies(run('otool', '-L', path)):
            if dep in own_id or system_library(dep):
                continue
            if not dep.startswith('@loader_path/') or not expand(dep, path).is_file():
                raise RuntimeError(f'Непереносимая зависимость {path}: {dep}')
        print(run('lipo', '-archs', path).strip(), path)
        print(run('otool', '-L', path))
    return output


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--ffmpeg', type=Path, required=True)
    parser.add_argument('--destination', type=Path, required=True)
    parser.add_argument('--search', type=Path, action='append', required=True)
    parser.add_argument('--arch', choices=['arm64', 'x86_64'], required=True)
    args = parser.parse_args()
    if os.uname().sysname != 'Darwin':
        parser.error('Нужны macOS, otool, lipo, install_name_tool и codesign')
    stage(args.binary.resolve(), args.ffmpeg.resolve(), args.destination.resolve(),
          args.search, args.arch)
