#!/usr/bin/env python3
"""Проверяет .app с подключённого DMG без PATH/DYLD-подсказок сборщика."""
import math
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import time
import wave


def smoke_audio(ffmpeg, env, directory):
    """Проверяет реальные WAV/MP3, включая обязательный для audio::clip libmp3lame."""
    source = directory / 'tone.wav'
    pcm = b''.join(struct.pack('<h', int(12000 * math.sin(2 * math.pi * 440 * i / 16000)))
                   for i in range(16000))
    with wave.open(str(source), 'wb') as audio:
        audio.setnchannels(1)
        audio.setsampwidth(2)
        audio.setframerate(16000)
        audio.writeframes(pcm)
    subprocess.run([str(ffmpeg), '-version'], env=env, cwd=directory, check=True, timeout=30)
    sizes = {}
    for extension, encoder in [('wav', 'pcm_s16le'), ('mp3', 'libmp3lame')]:
        encoded = directory / f'encoded.{extension}'
        # Не полагаемся на выбор кодера по умолчанию: Rust вызывает именно libmp3lame.
        subprocess.run([str(ffmpeg), '-v', 'error', '-nostdin', '-y', '-i', str(source),
                        '-c:a', encoder, str(encoded)], env=env, cwd=directory,
                       check=True, timeout=30)
        decoded = subprocess.run([str(ffmpeg), '-v', 'error', '-nostdin', '-i', str(encoded),
                                  '-f', 's16le', '-ar', '16000', '-ac', '1', '-'],
                                 env=env, cwd=directory, check=True, timeout=30,
                                 stdout=subprocess.PIPE).stdout
        if len(decoded) != len(pcm) or not any(decoded):
            raise RuntimeError(f'Некорректный {extension}: {len(decoded)} байт PCM или тишина')
        if extension == 'wav' and decoded != pcm:
            raise RuntimeError('WAV не сохранил исходный PCM')
        sizes[extension] = len(decoded)
    return sizes


def main():
    app = Path(sys.argv[1]).resolve()
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(('DYLD_', 'GGML_', 'SHERPA_', 'ORT_'))}
    env['PATH'] = '/usr/bin:/bin:/usr/sbin:/sbin'
    subprocess.run(['codesign', '--verify', '--deep', '--strict', str(app)], check=True)
    with tempfile.TemporaryDirectory(prefix='moji-smoke-') as tmp:
        smoke_audio(app / 'Contents/Resources/ffmpeg', env, Path(tmp))
        # Это лишь проверка жизни процесса в GUI-сессии CI, не готовности окна.
        # Прямой запуск проверяет executable внутри DMG; Finder/LaunchServices не проверены.
        log = Path(tmp) / 'startup.log'
        with log.open('w+') as stream:
            process = subprocess.Popen([str(app / 'Contents/MacOS/moji')], env=env, cwd=tmp,
                                       stdout=stream, stderr=stream)
            try:
                time.sleep(15)
                if process.poll() is not None:
                    stream.seek(0)
                    raise RuntimeError(f'Приложение завершилось при запуске ({process.returncode}): {stream.read()}')
                print('PASS: packaged executable жив через 15 секунд; FFmpeg кодировал и декодировал 1 секунду WAV и MP3 (libmp3lame).')
            finally:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()
    print('Не проверялись: готовность окна, Finder/LaunchServices, интерфейс, реальные модели, транскрипция и Metal-инференс.')


if __name__ == '__main__':
    main()
