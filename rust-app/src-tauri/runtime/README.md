# runtime

Файлы, которые установщик кладёт рядом с exe: `ffmpeg.exe`, DLL sherpa-onnx и CUDA, VC++ runtime.
Собираются командой `powershell -File scripts/stage-runtime.ps1` перед `npm run tauri build`.
