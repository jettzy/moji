//! Автономный запуск тестов распаковщика: rustc --test archive_harness.rs -o <путь>.
//! Это не заглушка приложения: подключается настоящий production-распаковщик.
#![allow(dead_code)]
use std::io;
const LLAMA_TAG: &str = "b11882";
#[derive(Debug)]
enum InstallError { Io(io::Error), BadArchive(String), UnsafePath(String) }
impl From<io::Error> for InstallError { fn from(e: io::Error) -> Self { Self::Io(e) } }
#[path = "archive.rs"]
mod archive;

#[test]
#[ignore = "нужны скачанные официальные архивы в MOJI_UPSTREAM_ARCHIVE_DIR"]
fn extracts_actual_upstream_layout_and_preserves_libraries() {
    use std::fs;
    use std::path::Path;
    use std::os::unix::fs::PermissionsExt;
    let input = std::env::var_os("MOJI_UPSTREAM_ARCHIVE_DIR").expect("задайте каталог официальных архивов");
    for arch in ["arm64", "x64"] {
        let archive_path = Path::new(&input).join(format!("llama-b11882-bin-macos-{arch}.tar.gz"));
        let dest = Path::new(&input).join(format!("extracted-{arch}"));
        let _ = fs::remove_dir_all(&dest);
        fs::create_dir(&dest).unwrap();
        archive::extract_tar_gz(&archive_path, &dest).unwrap();
        assert!(dest.join("llama-server").is_file());
        assert_eq!(fs::metadata(dest.join("llama-server")).unwrap().permissions().mode() & 0o777, 0o755);
        assert!(dest.join("libllama.dylib").is_file());
        assert!(dest.join("libggml-cpu.dylib").is_file());
        assert_eq!(dest.join("libggml-metal.dylib").is_file(), arch == "arm64");
        assert!(archive::extract_tar_gz(&archive_path, &dest).is_err());
        fs::remove_dir_all(dest).unwrap();
    }
}
