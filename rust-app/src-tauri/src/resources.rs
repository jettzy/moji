//! Поиск файлов поставки без зависимости от рабочего каталога Finder.
use std::path::{Path, PathBuf};

pub fn licenses(exe: &Path) -> Option<PathBuf> {
    exe.ancestors().skip(1).take(6).find_map(|dir| {
        let resources = (dir.file_name().is_some_and(|name| name == "Contents"))
            .then(|| dir.join("Resources"));
        std::iter::once(dir.to_path_buf()).chain(resources).find_map(|base| {
            ["THIRD-PARTY-NOTICES.txt", "THIRD-PARTY-NOTICES.md"]
                .iter().map(|name| base.join(name)).find(|path| path.is_file())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_licenses_in_macos_resources() {
        let root = std::env::temp_dir().join(format!("moji-licenses-{}", std::process::id()));
        let resources = root.join("moji.app/Contents/Resources");
        std::fs::create_dir_all(&resources).unwrap();
        let notice = resources.join("THIRD-PARTY-NOTICES.txt");
        std::fs::write(&notice, "MIT").unwrap();
        assert_eq!(licenses(&root.join("moji.app/Contents/MacOS/moji")), Some(notice));
        std::fs::remove_dir_all(root).unwrap();
    }
}
