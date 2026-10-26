//! Раздел «Хранилище» (PLAN L11): сколько места занято, удаление моделей, перенос папки данных.
//!
//! Всё, что приложение кладёт в папку данных, перечислено в `data_entries`. Больше ничего здесь
//! не копируется и не удаляется: в папке по умолчанию лежит ещё кэш окна (WebView) и указатель
//! на папку данных (`location.json`), они не часть данных пользователя.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use crate::llm::models::{CATALOG, LlmChoice};
use crate::settings::{SETTINGS_FILE, Settings};
use crate::transcribe::models::MODELS;

/// Файл с адресом папки данных. Лежит всегда в папке по умолчанию, чтобы приложение нашло его при запуске.
const POINTER_FILE: &str = "location.json";
const LOG_FILE: &str = "app.log";

/// Что приложение хранит в папке данных.
pub fn data_entries() -> [&'static str; 6] {
    ["records", "models", "llama", "cuda", SETTINGS_FILE, LOG_FILE]
}

/// Размер файла или всей папки в байтах. Ошибки чтения считаются нулём: это только оценка.
pub fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    fs::read_dir(path).into_iter().flatten().flatten().map(|e| dir_size(&e.path())).sum()
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UsageItem {
    /// Идентификатор для удаления: `whisper:small`, `llm:<файл>`, `diarize`, `search`, `llama`, `cuda`.
    pub id: String,
    /// `records`, `models` или `engine`.
    pub group: &'static str,
    pub title: String,
    pub bytes: u64,
    /// Можно удалить из этого раздела (записи удаляются в самой записи).
    pub removable: bool,
    /// Выбрана в настройках или загружена сейчас.
    pub in_use: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Usage {
    pub root: String,
    pub total_bytes: u64,
    pub free_bytes: Option<u64>,
    pub items: Vec<UsageItem>,
}

fn item(id: impl Into<String>, group: &'static str, title: impl Into<String>, bytes: u64, removable: bool, in_use: bool) -> UsageItem {
    UsageItem { id: id.into(), group, title: title.into(), bytes, removable, in_use }
}

/// Занятое место по частям. `gpu_loaded`: библиотеки CUDA загружены в процесс и заняты.
pub fn usage(root: &Path, settings: &Settings, gpu_loaded: bool, free_bytes: Option<u64>) -> Usage {
    let models = root.join("models");
    let mut items = vec![item("records", "records", "Записи и расшифровки", dir_size(&root.join("records")), false, false)];

    for m in MODELS {
        let path = m.path_in(&models);
        if path.is_file() {
            items.push(item(format!("whisper:{}", m.name), "models", format!("Whisper {}", m.name), dir_size(&path), true, settings.whisper_model == m.name));
        }
    }
    let mut ggufs: Vec<PathBuf> = fs::read_dir(models.join("llm"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gguf")))
        .collect();
    ggufs.sort();
    for path in ggufs {
        let file = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        let known = CATALOG.iter().find(|m| m.file_name == file);
        let in_use = known.is_some_and(|m| settings.llm == LlmChoice::Catalog(m.id.to_string()));
        let title = known.map_or_else(|| file.clone(), |m| m.title.to_string());
        items.push(item(format!("llm:{file}"), "models", format!("Языковая модель {title}"), dir_size(&path), true, in_use));
    }
    for (id, dir, title) in [("diarize", models.join("diarize"), "Определение говорящих"), ("search", models.join("fastembed"), "Смысловой поиск")] {
        let bytes = dir_size(&dir);
        if bytes > 0 {
            items.push(item(id, "models", title, bytes, true, false));
        }
    }
    for (id, dir, title, busy) in [("llama", root.join("llama"), "Движок языковой модели", false), ("cuda", root.join("cuda"), "Библиотеки CUDA", gpu_loaded)] {
        let bytes = dir_size(&dir);
        if bytes > 0 {
            items.push(item(id, "engine", title, bytes, !busy, busy));
        }
    }

    let total_bytes = data_entries().iter().map(|e| dir_size(&root.join(e))).sum();
    Usage { root: root.display().to_string(), total_bytes, free_bytes, items }
}

/// Удаляет один элемент хранилища по идентификатору из `usage`. Возвращает освобождённое место.
/// Путь собирается только из известных частей: идентификатор не может указать в другое место.
pub fn delete_item(root: &Path, id: &str, gpu_loaded: bool) -> Result<u64, String> {
    let models = root.join("models");
    let target: PathBuf = match id.split_once(':') {
        Some(("whisper", name)) => {
            MODELS.iter().find(|m| m.name == name).ok_or("Неизвестная модель.")?.path_in(&models)
        }
        Some(("llm", file)) => {
            let plain = !file.is_empty() && !file.contains(['/', '\\']) && file != ".." && file.to_ascii_lowercase().ends_with(".gguf");
            if !plain {
                return Err("Неизвестная модель.".into());
            }
            models.join("llm").join(file)
        }
        _ => match id {
            "diarize" => models.join("diarize"),
            "search" => models.join("fastembed"),
            "llama" => root.join("llama"),
            "cuda" if gpu_loaded => {
                return Err("Библиотеки CUDA сейчас используются. Перезапустите приложение, пока не начата обработка, и удалите их.".into());
            }
            "cuda" => root.join("cuda"),
            _ => return Err("Этот элемент удалить нельзя.".into()),
        },
    };
    let bytes = dir_size(&target);
    if !target.exists() {
        return Err("Файлов уже нет.".into());
    }
    let result = if target.is_dir() { fs::remove_dir_all(&target) } else { fs::remove_file(&target) };
    result.map_err(|e| format!("Не удалось удалить: {e}"))?;
    Ok(bytes)
}

// ---- папка данных ----

pub fn pointer_path(default_root: &Path) -> PathBuf {
    default_root.join(POINTER_FILE)
}

/// Папка данных, заданная пользователем. Если её нет на диске (отключили диск), указатель игнорируется,
/// но не удаляется: после возвращения диска приложение снова увидит данные.
pub fn read_pointer(default_root: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(pointer_path(default_root)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let dir = PathBuf::from(value.get("data_dir")?.as_str()?);
    dir.is_dir().then_some(dir)
}

pub fn write_pointer(default_root: &Path, dest: &Path) -> io::Result<()> {
    fs::create_dir_all(default_root)?;
    let tmp = default_root.join(format!("{POINTER_FILE}.tmp"));
    fs::write(&tmp, serde_json::to_vec_pretty(&serde_json::json!({ "data_dir": dest.display().to_string() }))?)?;
    fs::rename(&tmp, pointer_path(default_root))
}

pub fn clear_pointer(default_root: &Path) -> io::Result<()> {
    match fs::remove_file(pointer_path(default_root)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Откуда брать данные: переменная окружения, затем указатель, затем папка по умолчанию.
pub fn resolve_data_root(env_override: Option<std::ffi::OsString>, default_root: PathBuf) -> PathBuf {
    match env_override {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => read_pointer(&default_root).unwrap_or(default_root),
    }
}

/// Нормализация без обращения к диску: убирает `.` и `..`, чтобы сравнивать пути, которых ещё нет.
fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn same_or_inside(a: &Path, b: &Path) -> bool {
    let (a, b) = (normalized(a), normalized(b));
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    lower(&a).starts_with(lower(&b))
}

/// Проверки перед переносом. Возвращает, сколько байт нужно перенести.
pub fn check_destination(root: &Path, dest: &Path, free_bytes: Option<u64>) -> Result<u64, String> {
    if !dest.is_absolute() {
        return Err("Укажите полный путь к папке.".into());
    }
    if normalized(dest) == normalized(root) {
        return Err("Данные уже лежат в этой папке.".into());
    }
    if same_or_inside(dest, root) || same_or_inside(root, dest) {
        return Err("Новая папка не должна лежать внутри текущей папки данных, а текущая внутри новой.".into());
    }
    if dest.exists() && !dest.is_dir() {
        return Err("Выбран файл, а нужна папка.".into());
    }
    if data_entries().iter().any(|e| dest.join(e).exists()) {
        return Err("В выбранной папке уже есть данные приложения. Выберите пустую папку.".into());
    }
    let total: u64 = data_entries().iter().map(|e| dir_size(&root.join(e))).sum();
    // Запас 2%: файловая система хранит файлы кластерами.
    let need = total + total / 50;
    match free_bytes {
        Some(free) if free < need => Err(format!(
            "Не хватает места: нужно около {:.1} ГБ, свободно {:.1} ГБ.",
            need as f64 / 1e9,
            free as f64 / 1e9
        )),
        _ => Ok(total),
    }
}

/// Копирует файл или папку, сообщая о ходе и проверяя отмену на каждом блоке.
fn copy_entry(
    src: &Path,
    dst: &Path,
    cancel: &AtomicBool,
    done: &mut u64,
    total: u64,
    progress: &mut dyn FnMut(u64, u64),
) -> io::Result<()> {
    if cancel.load(Ordering::SeqCst) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "перенос отменён"));
    }
    let meta = fs::symlink_metadata(src)?;
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for e in fs::read_dir(src)? {
            let e = e?;
            copy_entry(&e.path(), &dst.join(e.file_name()), cancel, done, total, progress)?;
        }
        return Ok(());
    }
    if !meta.is_file() {
        return Ok(());
    }
    let mut from = fs::File::open(src)?;
    let mut to = fs::File::create(dst)?;
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "перенос отменён"));
        }
        let n = from.read(&mut buf)?;
        if n == 0 {
            break;
        }
        to.write_all(&buf[..n])?;
        *done += n as u64;
        progress(*done, total);
    }
    to.flush()
}

fn remove_entry(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Результат переноса: что не удалось удалить на старом месте (занятые файлы).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MoveReport {
    pub leftovers: Vec<String>,
}

/// Переносит данные из `root` в `dest`: копирует, сверяет размер, записывает указатель и только
/// потом удаляет старые данные. При ошибке и при отмене скопированное удаляется, старое остаётся.
/// `default_root`: если данные возвращают в неё, указатель убирается.
pub fn move_data(
    root: &Path,
    dest: &Path,
    default_root: &Path,
    free_bytes: Option<u64>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<MoveReport, String> {
    let total = check_destination(root, dest, free_bytes)?;
    fs::create_dir_all(dest).map_err(|e| format!("Не удалось создать папку: {e}"))?;

    let mut created: Vec<PathBuf> = Vec::new();
    let rollback = |created: &[PathBuf]| {
        for p in created {
            let _ = remove_entry(p);
        }
    };
    let mut done = 0u64;
    progress(0, total);
    for name in data_entries() {
        let src = root.join(name);
        if !src.exists() {
            continue;
        }
        let dst = dest.join(name);
        created.push(dst.clone());
        if let Err(e) = copy_entry(&src, &dst, cancel, &mut done, total, progress) {
            rollback(&created);
            return Err(if e.kind() == io::ErrorKind::Interrupted { "Перенос отменён.".to_string() } else { format!("Не удалось скопировать данные: {e}") });
        }
    }
    let copied: u64 = data_entries().iter().map(|e| dir_size(&dest.join(e))).sum();
    if copied != total {
        rollback(&created);
        return Err(format!("Копия не совпала с оригиналом ({copied} из {total} байт). Старые данные не тронуты."));
    }
    let pointer = if normalized(dest) == normalized(default_root) { clear_pointer(default_root) } else { write_pointer(default_root, dest) };
    if let Err(e) = pointer {
        rollback(&created);
        return Err(format!("Не удалось сохранить новое место: {e}"));
    }
    let mut report = MoveReport::default();
    for name in data_entries() {
        if let Err(e) = remove_entry(&root.join(name)) {
            report.leftovers.push(format!("{name}: {e}"));
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("data-test-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self, rel: &str) -> PathBuf {
            self.0.join(rel)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, bytes: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![7u8; bytes]).unwrap();
    }

    /// Папка данных с записью, моделями и движком.
    fn sample(root: &Path) {
        write(&root.join("records/a1/source.mp3"), 1000);
        write(&root.join("records/a1/meta.json"), 100);
        write(&root.join("models/ggml-small.bin"), 5000);
        write(&root.join("models/ggml-medium.bin"), 9000);
        write(&root.join("models/llm/gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf"), 4000);
        write(&root.join("models/llm/custom.gguf"), 300);
        write(&root.join("models/diarize/seg.onnx"), 700);
        write(&root.join("models/fastembed/x/model.onnx"), 800);
        write(&root.join("llama/cpu/llama-server.exe"), 600);
        write(&root.join("cuda/cublas64_13.dll"), 2000);
        write(&root.join("settings.json"), 50);
        write(&root.join("app.log"), 20);
    }

    #[test]
    fn usage_lists_parts_marks_selected_and_sums_total() {
        let t = Tmp::new("usage");
        sample(&t.0);
        write(&t.path("EBWebView/cache.bin"), 99_999); // не данные пользователя
        let u = usage(&t.0, &Settings::default(), false, Some(123));
        let by = |id: &str| u.items.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("нет {id}"));
        assert_eq!(by("records").bytes, 1100);
        assert!(!by("records").removable);
        assert_eq!(by("whisper:medium").bytes, 9000);
        assert!(by("whisper:small").in_use, "small выбрана по умолчанию");
        assert!(!by("whisper:medium").in_use);
        assert_eq!(by("llm:custom.gguf").title, "Языковая модель custom.gguf");
        assert_eq!(by("llm:gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf").title, "Языковая модель Gemma 4 E4B");
        assert_eq!((by("diarize").bytes, by("search").bytes, by("llama").bytes), (700, 800, 600));
        assert!(by("cuda").removable && !by("cuda").in_use);
        assert_eq!(u.total_bytes, 1100 + 5000 + 9000 + 4000 + 300 + 700 + 800 + 600 + 2000 + 50 + 20, "кэш окна не считается");
        assert_eq!(u.free_bytes, Some(123));
        let busy = usage(&t.0, &Settings::default(), true, None);
        let cuda = busy.items.iter().find(|i| i.id == "cuda").unwrap();
        assert!(!cuda.removable && cuda.in_use);
    }

    #[test]
    fn selected_catalog_llm_is_in_use() {
        let t = Tmp::new("inuse");
        sample(&t.0);
        let s = Settings { llm: LlmChoice::Catalog("gemma-4-e4b".into()), ..Settings::default() };
        let u = usage(&t.0, &s, false, None);
        assert!(u.items.iter().find(|i| i.id == "llm:gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf").unwrap().in_use);
    }

    #[test]
    fn delete_removes_only_the_named_item_and_rejects_paths() {
        let t = Tmp::new("delete");
        sample(&t.0);
        assert_eq!(delete_item(&t.0, "whisper:medium", false).unwrap(), 9000);
        assert!(!t.path("models/ggml-medium.bin").exists() && t.path("models/ggml-small.bin").exists());
        assert_eq!(delete_item(&t.0, "llm:custom.gguf", false).unwrap(), 300);
        assert_eq!(delete_item(&t.0, "diarize", false).unwrap(), 700);
        assert_eq!(delete_item(&t.0, "search", false).unwrap(), 800);
        assert_eq!(delete_item(&t.0, "llama", false).unwrap(), 600);
        assert!(delete_item(&t.0, "cuda", true).unwrap_err().contains("используются"));
        assert!(t.path("cuda/cublas64_13.dll").exists());
        assert_eq!(delete_item(&t.0, "cuda", false).unwrap(), 2000);
        for bad in ["llm:../records/a1/meta.json", "llm:..\\x.gguf", "llm:notes.txt", "llm:", "whisper:нет", "records", "settings", "../models", ""] {
            assert!(delete_item(&t.0, bad, false).is_err(), "{bad}");
        }
        assert!(t.path("records/a1/meta.json").exists() && t.path("settings.json").exists());
        assert!(delete_item(&t.0, "whisper:medium", false).unwrap_err().contains("нет"), "повторное удаление");
    }

    #[test]
    fn pointer_resolution_order_and_missing_target() {
        let t = Tmp::new("pointer");
        let default = t.path("default");
        let custom = t.path("custom");
        fs::create_dir_all(&default).unwrap();
        assert_eq!(resolve_data_root(None, default.clone()), default);
        write_pointer(&default, &custom).unwrap();
        assert_eq!(resolve_data_root(None, default.clone()), default, "папки нет: указатель игнорируется");
        assert!(pointer_path(&default).exists(), "но не удаляется");
        fs::create_dir_all(&custom).unwrap();
        assert_eq!(resolve_data_root(None, default.clone()), custom);
        assert_eq!(resolve_data_root(Some("D:\\env".into()), default.clone()), PathBuf::from("D:\\env"), "окружение главнее");
        assert_eq!(resolve_data_root(Some("".into()), default.clone()), custom, "пустое значение не считается");
        clear_pointer(&default).unwrap();
        clear_pointer(&default).unwrap();
        assert_eq!(resolve_data_root(None, default.clone()), default);
    }

    #[test]
    fn destination_checks() {
        let t = Tmp::new("check");
        let root = t.path("root");
        sample(&root);
        let dest_ok = t.path("elsewhere");
        let total = check_destination(&root, &dest_ok, None).unwrap();
        assert_eq!(total, dir_size(&root) - 0, "записано всё из data_entries");
        assert!(check_destination(&root, &root, None).unwrap_err().contains("уже лежат"));
        assert!(check_destination(&root, &root.join("sub"), None).unwrap_err().contains("внутри"));
        assert!(check_destination(&root, &t.0, None).unwrap_err().contains("внутри"), "родитель текущей папки");
        assert!(check_destination(&root, Path::new("relative"), None).unwrap_err().contains("полный путь"));
        let file = t.path("file.txt");
        fs::write(&file, b"x").unwrap();
        assert!(check_destination(&root, &file, None).unwrap_err().contains("файл"));
        let busy = t.path("busy");
        write(&busy.join("records/x/meta.json"), 1);
        assert!(check_destination(&root, &busy, None).unwrap_err().contains("уже есть данные"));
        assert!(check_destination(&root, &dest_ok, Some(100)).unwrap_err().contains("Не хватает места"));
        assert!(check_destination(&root, &dest_ok, Some(u64::MAX)).is_ok());
    }

    #[test]
    fn move_copies_verifies_points_and_removes_old_data_only() {
        let t = Tmp::new("move");
        let default = t.path("default");
        sample(&default);
        write(&default.join("EBWebView/cache.bin"), 500);
        let dest = t.path("new/place");
        let calls = std::cell::RefCell::new(Vec::new());
        let report = move_data(&default, &dest, &default, None, &AtomicBool::new(false), &mut |d, tot| calls.borrow_mut().push((d, tot))).unwrap();
        assert!(report.leftovers.is_empty(), "{:?}", report.leftovers);
        let total = calls.borrow().last().unwrap().1;
        assert_eq!(*calls.borrow().last().unwrap(), (total, total), "ход дошёл до конца");
        assert_eq!(dir_size(&dest.join("models")), 5000 + 9000 + 4000 + 300 + 700 + 800);
        assert!(dest.join("records/a1/meta.json").is_file() && dest.join("settings.json").is_file());
        for name in data_entries() {
            assert!(!default.join(name).exists(), "{name} остался");
        }
        assert!(default.join("EBWebView/cache.bin").exists(), "кэш окна не тронут");
        assert_eq!(resolve_data_root(None, default.clone()), dest, "указатель записан");
        // Возврат в папку по умолчанию убирает указатель.
        move_data(&dest, &default, &default, None, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert!(default.join("models/ggml-small.bin").is_file());
        assert_eq!(resolve_data_root(None, default.clone()), default);
        assert!(!pointer_path(&default).exists());
    }

    #[test]
    fn cancelled_or_failed_move_leaves_old_data_and_no_copy() {
        let t = Tmp::new("cancel");
        let default = t.path("default");
        sample(&default);
        let dest = t.path("dest");
        let cancel = AtomicBool::new(false);
        // Отмена посреди копирования.
        let err = move_data(&default, &dest, &default, None, &cancel, &mut |done, _| {
            if done > 3000 {
                cancel.store(true, Ordering::SeqCst);
            }
        })
        .unwrap_err();
        assert!(err.contains("отменён"), "{err}");
        for name in data_entries() {
            assert!(!dest.join(name).exists(), "{name} осталась в новой папке");
            assert!(default.join(name).exists(), "{name} пропала в старой");
        }
        assert!(!pointer_path(&default).exists(), "указатель не записан");
        // Нехватка места ничего не копирует.
        assert!(move_data(&default, &dest, &default, Some(10), &AtomicBool::new(false), &mut |_, _| {}).unwrap_err().contains("Не хватает"));
        assert!(!dest.join("models").exists());
    }
}
