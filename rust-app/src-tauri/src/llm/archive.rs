//! Распаковка проверенного tar.gz без новых зависимостей Rust.
//! Разрешён только плоский каталог релиза; ссылки ведут только на соседние файлы.
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use super::{InstallError, LLAMA_TAG};

fn tar(archive: &Path, args: &[&str]) -> Result<String, InstallError> {
    let output = Command::new("/usr/bin/tar")
        .env("LC_ALL", "C").env_remove("TAR_OPTIONS")
        .args(args).arg(archive).output()?;
    if !output.status.success() {
        return Err(InstallError::BadArchive(String::from_utf8_lossy(&output.stderr).into_owned()));
    }
    String::from_utf8(output.stdout).map_err(|e| InstallError::BadArchive(e.to_string()))
}

fn leaf(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".."
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn validate_listing(names: &str, verbose: &str) -> Result<(), InstallError> {
    let root = format!("llama-{LLAMA_TAG}");
    let names: Vec<_> = names.lines().collect();
    let lines: Vec<_> = verbose.lines().collect();
    if names.len() != lines.len() || names.is_empty() {
        return Err(InstallError::BadArchive("несогласованный список tar".into()));
    }
    let mut seen = HashSet::new();
    let mut files = HashSet::new();
    let mut links = HashMap::new();
    for (name, line) in names.iter().zip(lines) {
        let canonical = name.trim_end_matches('/');
        if !seen.insert(canonical) {
            return Err(InstallError::UnsafePath((*name).into()));
        }
        if canonical == root && line.starts_with('d') && line.ends_with(name) {
            continue;
        }
        let prefix = format!("{root}/");
        let file = name.strip_prefix(&prefix).filter(|n| leaf(n))
            .ok_or_else(|| InstallError::UnsafePath((*name).into()))?;
        if line.starts_with('-') && line.ends_with(&format!(" {name}")) {
            files.insert(file);
        } else if line.starts_with('l') {
            let (left, target) = line.rsplit_once(" -> ")
                .ok_or_else(|| InstallError::UnsafePath(line.into()))?;
            if !left.ends_with(&format!(" {name}")) || !leaf(target) {
                return Err(InstallError::UnsafePath(line.into()));
            }
            links.insert(file, target);
        } else {
            return Err(InstallError::UnsafePath(line.into()));
        }
    }
    for target in links.values() {
        let mut current = *target;
        let mut visited = HashSet::new();
        while let Some(next) = links.get(current) {
            if !visited.insert(current) {
                return Err(InstallError::UnsafePath(current.into()));
            }
            current = next;
        }
        if !files.contains(current) {
            return Err(InstallError::UnsafePath(current.into()));
        }
    }
    Ok(())
}

pub(super) fn extract_tar_gz(archive: &Path, dest: &Path) -> Result<(), InstallError> {
    // Не извлекаем в дерево с уже существующими ссылками/файлами.
    if fs::read_dir(dest)?.next().is_some() {
        return Err(InstallError::BadArchive("каталог распаковки не пуст".into()));
    }
    validate_listing(&tar(archive, &["-tzf"])?, &tar(archive, &["-tvzf"])?)?;
    let output = Command::new("/usr/bin/tar")
        .env("LC_ALL", "C").env_remove("TAR_OPTIONS")
        .args(["-xzf"]).arg(archive)
        .args(["--strip-components=1", "--no-same-owner", "--no-same-permissions", "-C"])
        .arg(dest).output()?;
    if !output.status.success() {
        return Err(InstallError::BadArchive(String::from_utf8_lossy(&output.stderr).into_owned()));
    }
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        let exe = dest.join("llama-server");
        if exe.is_file() {
            fs::set_permissions(exe, fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_flat_release_and_relative_library_chain() {
        assert!(validate_listing("llama-b11882/\nllama-b11882/a\nllama-b11882/b\nllama-b11882/c\n",
            "drwxr-xr-x 0 0 0 llama-b11882/\n-rwxr-xr-x 0 0 0 llama-b11882/a\nlrwxr-xr-x 0 0 0 llama-b11882/b -> a\nlrwxr-xr-x 0 0 0 llama-b11882/c -> b\n").is_ok());
    }
    #[test]
    fn rejects_escape_special_files_duplicates_and_link_cycles() {
        for (names, listing) in [
            ("llama-b11882/../evil\n", "-rw 0 llama-b11882/../evil\n"),
            ("/evil\n", "-rw 0 /evil\n"),
            ("llama-b11882/a\n", "lrw 0 llama-b11882/a -> ../evil\n"),
            ("llama-b11882/a\n", "hrw 0 llama-b11882/a link to /evil\n"),
            ("llama-b11882/a\n", "prw 0 llama-b11882/a\n"),
            ("llama-b11882/a\n", "lrw 0 llama-b11882/a -> a\n"),
            ("llama-b11882/a\n", "lrw 0 llama-b11882/a -> missing\n"),
            ("llama-b11882/a\nllama-b11882/a\n", "-rw 0 llama-b11882/a\n-rw 0 llama-b11882/a\n"),
        ] { assert!(validate_listing(names, listing).is_err(), "{listing}"); }
    }
}
