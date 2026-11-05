//! Библиотеки CUDA (cuBLAS) для расшифровки на видеокарте.
//!
//! Они весят около 550 МБ и не сжимаются, поэтому в установщик не входят: приложение скачивает
//! их на экране «Подготовка к работе» в `<данные>/cuda`. Чтобы exe запускался и без них,
//! `cublas64_13.dll` подключена отложенно (`/DELAYLOAD`, см. `build.rs`). До первого вызова
//! cuBLAS библиотеку нужно загрузить самим: тогда загрузчик найдёт уже загруженный модуль
//! по имени. Если библиотеки нет, GPU считается недоступным и расшифровка идёт на процессоре.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Имя библиотеки, на которую ссылается whisper.cpp.
pub const CUBLAS: &str = "cublas64_13.dll";

static LOADED: AtomicBool = AtomicBool::new(false);

/// Видеокарта отключена: прошлая расшифровка на ней оборвалась аварией (см. `diagnostics`).
static BLOCKED: AtomicBool = AtomicBool::new(false);

/// `cublas64_13.dll` загружена, можно создавать контекст whisper на GPU.
pub fn loaded() -> bool {
    LOADED.load(Ordering::SeqCst)
}

pub fn blocked() -> bool {
    BLOCKED.load(Ordering::SeqCst)
}

pub fn set_blocked(value: bool) {
    BLOCKED.store(value, Ordering::SeqCst);
}

#[cfg(windows)]
mod sys {
    use std::ffi::c_void;
    unsafe extern "system" {
        pub fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    }
    /// Зависимости (cublasLt) ищутся в каталоге самой библиотеки.
    pub const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;
}

#[cfg(windows)]
fn load(path: &str, altered: bool) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = std::ffi::OsStr::new(path).encode_wide().chain(std::iter::once(0)).collect();
    let flags = if altered { sys::LOAD_WITH_ALTERED_SEARCH_PATH } else { 0 };
    // Загруженный модуль остаётся в процессе до его завершения, выгружать его не нужно.
    !unsafe { sys::LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), flags) }.is_null()
}

#[cfg(not(windows))]
fn load(_path: &str, _altered: bool) -> bool {
    false
}

/// Загружает cuBLAS: сначала из `cuda_dir` (скачанные приложением), затем обычным поиском
/// (рядом с exe и в PATH, например при установленном CUDA Toolkit). Возвращает, получилось ли.
pub fn preload(cuda_dir: &Path) -> bool {
    if loaded() {
        return true;
    }
    let own = cuda_dir.join(CUBLAS);
    let ok = (own.is_file() && load(&own.to_string_lossy(), true)) || load(CUBLAS, false);
    if ok {
        LOADED.store(true, Ordering::SeqCst);
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_directory_does_not_panic() {
        // Результат зависит от того, есть ли CUDA в PATH на этой машине; важно, что не падает.
        let _ = preload(Path::new("нет-такой-папки"));
        assert_eq!(loaded(), loaded());
    }
}
