#!/usr/bin/env python3
"""Поведенческие проверки staging: настоящие файлы, эмуляция только Mach-O CLI."""
import contextlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


SPEC = importlib.util.spec_from_file_location(
    'macos_staging', Path(__file__).with_name('stage-runtime-macos.py'))
assert SPEC is not None and SPEC.loader is not None
STAGING = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(STAGING)


def write_image(path, deps=(), identity=None, origin='original', rpaths=()):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(dict(deps=list(deps), identity=identity,
                                    origin=origin, rpaths=list(rpaths)), sort_keys=True))
    return path


def read_image(path):
    return json.loads(Path(path).read_text())


def macho_run(*args):
    """Изменения CLI сохраняются в байтах файла и переживают shutil.copy2."""
    tool, *options = map(str, args)
    path = Path(options[-1])
    image = read_image(path)
    if tool == 'lipo' and options[0] == '-archs':
        return 'arm64\n'
    if tool == 'otool':
        if options[0] == '-L':
            deps = ([image['identity']] if image['identity'] else []) + image['deps']
            return str(path) + ':\n' + ''.join(
                f'\t{dep} (compatibility version 1.0.0, current version 1.0.0)\n'
                for dep in deps)
        if options[0] == '-D':
            return str(path) + ':\n' + (image['identity'] + '\n' if image['identity'] else '')
        if options[0] == '-l':
            return ''.join(f'cmd LC_RPATH\ncmdsize 32\npath {p} (offset 12)\n'
                           for p in image['rpaths'])
    if tool == 'install_name_tool':
        if options[0] == '-change':
            image['deps'] = [options[2] if dep == options[1] else dep
                             for dep in image['deps']]
        elif options[0] == '-id':
            image['identity'] = options[1]
        elif options[0] == '-delete_rpath':
            image['rpaths'].remove(options[1])
        else:
            raise AssertionError(args)
    elif tool == 'codesign':
        if options[0] == '--verify':
            assert image.get('signed'), path
            return ''
        image['signed'] = True
    else:
        raise AssertionError(args)
    path.write_text(json.dumps(image, sort_keys=True))
    return ''


class StagingTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.profile = self.root / 'profile'
        self.destination = self.profile / 'bundle/moji.app/Contents/Resources'
        self.binary = write_image(
            self.destination.parent / 'MacOS/moji', ['@rpath/libsherpa-onnx-c-api.dylib'])
        self.ffmpeg = write_image(self.root / 'tools/ffmpeg', origin='ffmpeg')
        self.originals = {}
        for name, deps in [
            ('libsherpa-onnx-c-api.dylib', ['@rpath/libonnxruntime.dylib']),
            ('libonnxruntime.dylib', ['@rpath/libsupport.dylib']),
            ('libsupport.dylib', ['/usr/lib/libSystem.B.dylib']),
        ]:
            source = write_image(self.profile / 'deps' / name, deps,
                                 '@rpath/' + name, origin=name, rpaths=['/build/machine'])
            self.originals[name] = source.read_bytes()
            for directory in ['examples', 'prebuilt']:
                duplicate = self.profile / directory / name
                duplicate.parent.mkdir(parents=True, exist_ok=True)
                duplicate.write_bytes(source.read_bytes())

    def stage(self, search=None):
        with patch.object(STAGING, 'run', side_effect=macho_run), contextlib.redirect_stdout(io.StringIO()):
            return STAGING.stage(self.binary, self.ffmpeg, self.destination,
                                 search if search is not None else [self.profile], 'arm64')

    def assert_closure(self, output):
        self.assertEqual(len(output), len(set(output)))
        for name, original in self.originals.items():
            self.assertEqual((self.profile / 'deps' / name).read_bytes(), original)
            staged = self.destination / name
            self.assertNotEqual(staged.read_bytes(), original)
            self.assertEqual(read_image(staged)['origin'], name)
        self.assertEqual(read_image(self.destination / 'ffmpeg')['origin'], 'ffmpeg')
        for path in output:
            image = read_image(path)
            self.assertTrue(image['signed'])
            self.assertEqual(image['rpaths'], [])
            for dep in image['deps']:
                if dep.startswith('/usr/lib/'):
                    continue
                self.assertTrue(dep.startswith('@loader_path/'), dep)
                resolved = (path.parent / dep.removeprefix('@loader_path/')).resolve()
                self.assertTrue(resolved.is_file(), (path, dep))
                self.assertIn(resolved, [p.resolve() for p in output])

    def test_nested_destination_does_not_conflict_with_original_dependency_closure(self):
        generated = write_image(
            self.destination / 'libsherpa-onnx-c-api.dylib',
            ['@loader_path/libstale-only.dylib'], '@loader_path/libsherpa-onnx-c-api.dylib',
            origin='previously-relocated-and-signed')
        macho_run('codesign', '--force', '--sign', '-', generated)
        output = self.stage()
        self.assertEqual(set(output), {self.binary, self.destination / 'ffmpeg',
                                     *(self.destination / name for name in self.originals)})
        self.assert_closure(output)

    def test_destination_search_root_is_not_reseeded_as_original_input(self):
        output = self.stage([self.profile, self.destination])
        self.assert_closure(output)

    def test_existing_destination_is_byte_idempotent(self):
        first = self.stage()
        before = {path: path.read_bytes() for path in first}
        second = self.stage()
        self.assertEqual(set(first), set(second))
        self.assertEqual(before, {path: path.read_bytes() for path in second})
        self.assert_closure(second)

    def test_different_original_sources_remain_a_hard_error(self):
        conflicting = self.profile / 'prebuilt/libsherpa-onnx-c-api.dylib'
        write_image(conflicting, origin='different-original')
        with self.assertRaisesRegex(RuntimeError, 'Неоднозначная или отсутствующая зависимость'):
            self.stage()

    def test_missing_dependency_remains_a_hard_error(self):
        write_image(self.binary, ['@rpath/libmissing.dylib'])
        with self.assertRaisesRegex(RuntimeError, 'libmissing.dylib'):
            self.stage()
        self.assertFalse((self.destination / 'libmissing.dylib').exists())

    def test_symlink_aliases_of_original_sources_are_supported(self):
        aliases = self.profile / 'aliases'
        aliases.mkdir()
        for name in self.originals:
            (aliases / name).symlink_to(self.profile / 'deps' / name)
        self.assert_closure(self.stage([self.profile, aliases]))

    def test_symlink_alias_into_destination_is_not_an_original_source(self):
        generated = write_image(
            self.destination / 'libsherpa-onnx-c-api.dylib', origin='generated')
        aliases = self.profile / 'aliases'
        aliases.mkdir()
        (aliases / generated.name).symlink_to(generated)
        self.assert_closure(self.stage([self.profile, aliases]))

    def test_dependency_cycle_is_staged_once_and_references_resolve(self):
        for directory in ['deps', 'examples', 'prebuilt']:
            write_image(self.profile / directory / 'libsupport.dylib',
                        ['@rpath/libsherpa-onnx-c-api.dylib'],
                        '@rpath/libsupport.dylib', origin='libsupport.dylib',
                        rpaths=['/build/machine'])
        self.originals['libsupport.dylib'] = (
            self.profile / 'deps/libsupport.dylib').read_bytes()
        output = self.stage()
        self.assertEqual(len(output), 5)
        self.assert_closure(output)


if __name__ == '__main__':
    unittest.main()
