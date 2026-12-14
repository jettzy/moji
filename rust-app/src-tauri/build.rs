use std::path::PathBuf;

/// DLL sherpa-onnx, которые его build.rs кладёт в каталог профиля (`target/debug`).
const SHERPA_DLLS: &[&str] =
    &["onnxruntime.dll", "onnxruntime_providers_shared.dll", "sherpa-onnx-c-api.dll"];

fn main() {
    // Иконка зашивается в exe при сборке: без этого после смены файлов в icons/ cargo не
    // пересобирает уже собранный exe, и в окне остаётся старая иконка.
    println!("cargo:rerun-if-changed=icons");
    println!("cargo:rerun-if-changed=tauri.conf.json");
    tauri_build::build();
    copy_sherpa_dlls_for_tests();
    delay_load_cublas();
    link_macos_clang_runtime();
}

/// CoreML в готовом ONNX Runtime вызывает ___isPlatformVersionAtLeast.
/// При LTO Rust может удалить свою реализацию: подключаем архив Apple Clang
/// для всех целей Cargo, включая библиотеку и тесты (pykeio/ort#681).
fn link_macos_clang_runtime() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let output = std::process::Command::new("xcrun")
        .args(["clang", "--print-resource-dir"])
        .output()
        .expect("не удалось выполнить xcrun clang --print-resource-dir");
    let resource = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "xcrun clang --print-resource-dir завершился с {}\nstdout: {}\nstderr: {}",
        output.status,
        resource,
        String::from_utf8_lossy(&output.stderr)
    );
    let native = PathBuf::from(resource.trim()).join("lib/darwin");
    let archive = native.join("libclang_rt.osx.a");
    assert!(
        archive.is_file(),
        "не найден архив Apple Clang {} (xcrun clang --print-resource-dir)\nstdout: {}\nstderr: {}",
        archive.display(),
        resource,
        String::from_utf8_lossy(&output.stderr)
    );
    println!("cargo:rustc-link-search=native={}", native.display());
    println!("cargo:rustc-link-lib=static=clang_rt.osx");
}

/// cuBLAS (≈550 МБ) в установщик не входит: приложение скачивает её при первом запуске.
/// Чтобы exe запускался без `cublas64_13.dll`, библиотека подключается отложенно
/// (см. `gpu_runtime`). Только для exe: у тестовых бинарников, где CUDA есть в PATH, всё как раньше.
fn delay_load_cublas() {
    if cfg!(windows) && std::env::var_os("CARGO_FEATURE_CUDA").is_some() {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:cublas64_13.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}

/// Тестовые exe лежат в `target/<профиль>/deps`, а DLL sherpa-onnx — на уровень выше.
/// Без копии Windows загружает `onnxruntime.dll` из System32 (другая версия) и тест
/// диаризации падает с access violation. Приложение (`target/<профиль>/*.exe`) лежит
/// рядом с DLL и в копии не нуждается.
/// Если DLL ещё не появились (build.rs sherpa-onnx-sys выполняется параллельно), копия
/// сделается при следующей сборке: отсутствующий файл заставляет cargo перезапустить скрипт.
fn copy_sherpa_dlls_for_tests() {
    if !cfg!(windows) {
        return;
    }
    let Some(out_dir) = std::env::var_os("OUT_DIR") else { return };
    // OUT_DIR = <профиль>/build/<крейт>-<хэш>/out
    let Some(profile_dir) = PathBuf::from(out_dir).ancestors().nth(3).map(PathBuf::from) else {
        return;
    };
    let deps = profile_dir.join("deps");
    for name in SHERPA_DLLS {
        let src = profile_dir.join(name);
        println!("cargo:rerun-if-changed={}", src.display());
        if !src.is_file() || !deps.is_dir() {
            continue;
        }
        let dst = deps.join(name);
        let same = std::fs::metadata(&dst)
            .and_then(|d| std::fs::metadata(&src).map(|s| d.len() == s.len()))
            .unwrap_or(false);
        if !same {
            if let Err(e) = std::fs::copy(&src, &dst) {
                println!("cargo:warning=не удалось скопировать {name} в deps: {e}");
            }
        }
    }
}
