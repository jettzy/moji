//! Аудио через внешний ffmpeg: декодирование в 16 кГц моно PCM.
//!
//! ffmpeg пишет `s16le` в stdout, stderr читается параллельно (иначе буфер канала
//! заполнится и процесс зависнет) и идёт в сообщение об ошибке.

use std::fmt;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Частота дискретизации для whisper.
pub const SAMPLE_RATE: u32 = 16_000;

/// Сколько последних байт stderr хранить для сообщения об ошибке.
const STDERR_KEEP: usize = 4096;

#[derive(Debug)]
pub enum AudioError {
    /// ffmpeg не удалось запустить.
    Spawn(io::Error),
    /// Превышено время ожидания, процесс остановлен.
    Timeout(Duration),
    /// ffmpeg завершился с ошибкой: код и последняя строка stderr.
    Ffmpeg { code: Option<i32>, message: String },
    /// Декодирование прошло, но звука нет.
    Empty,
    /// ffmpeg не найден ни рядом с приложением, ни в PATH.
    FfmpegNotFound,
    /// Некорректные границы отрезка.
    BadRange { start: f64, end: f64 },
    /// Формат вырезки не поддерживается (поддерживаются wav и mp3).
    BadFormat(String),
    Io(io::Error),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spawn(e) => write!(f, "не удалось запустить ffmpeg: {e}"),
            Self::Timeout(d) => {
                write!(f, "ffmpeg не уложился в {} с и был остановлен", d.as_secs())
            }
            Self::Ffmpeg { code, message } => match code {
                Some(c) => write!(f, "ffmpeg завершился с ошибкой (код {c}): {message}"),
                None => write!(f, "ffmpeg завершился с ошибкой: {message}"),
            },
            Self::Empty => write!(f, "в файле нет звука"),
            Self::FfmpegNotFound => write!(
                f,
                "ffmpeg не найден: положите {FFMPEG_NAME} рядом с приложением или добавьте его в PATH"
            ),
            Self::BadRange { start, end } => {
                write!(f, "некорректный отрезок: от {start} до {end} с")
            }
            Self::BadFormat(ext) => {
                write!(f, "формат {ext:?} не поддерживается, нужен wav или mp3")
            }
            Self::Io(e) => write!(f, "ошибка чтения вывода ffmpeg: {e}"),
        }
    }
}

impl std::error::Error for AudioError {}

impl From<io::Error> for AudioError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

#[cfg(windows)]
pub const FFMPEG_NAME: &str = "ffmpeg.exe";
#[cfg(not(windows))]
pub const FFMPEG_NAME: &str = "ffmpeg";

/// Ищет ffmpeg: сначала в `app_dir` (каталог с exe), потом в каталогах `path_var`.
pub fn find_ffmpeg(
    app_dir: Option<&Path>,
    path_var: Option<&std::ffi::OsStr>,
) -> Result<std::path::PathBuf, AudioError> {
    let from_path = path_var.into_iter().flat_map(std::env::split_paths);
    // Finder запускает .app без shell PATH. Ресурсы Tauri лежат не рядом с
    // Contents/MacOS/moji, а в Contents/Resources.
    let resources = app_dir
        .filter(|dir| dir.file_name().is_some_and(|n| n == "MacOS"))
        .and_then(Path::parent)
        .filter(|dir| dir.file_name().is_some_and(|n| n == "Contents"))
        .map(|dir| dir.join("Resources"));
    app_dir
        .map(Path::to_path_buf)
        .into_iter()
        .chain(resources)
        .chain(from_path)
        .map(|dir| dir.join(FFMPEG_NAME))
        .find(|p| p.is_file())
        .ok_or(AudioError::FfmpegNotFound)
}

/// Поиск ffmpeg для запущенного приложения: каталог текущего exe, затем `PATH`.
pub fn locate_ffmpeg() -> Result<std::path::PathBuf, AudioError> {
    let exe = std::env::current_exe().ok();
    let dir = exe.as_deref().and_then(Path::parent);
    find_ffmpeg(dir, std::env::var_os("PATH").as_deref())
}

/// Запускает ffmpeg, возвращает stdout. Ненулевой код и тайм-аут превращаются в ошибки.
fn run(mut cmd: Command, timeout: Duration) -> Result<Vec<u8>, AudioError> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    hide_window(&mut cmd);

    let mut child = cmd.spawn().map_err(AudioError::Spawn)?;
    let mut stdout = child.stdout.take().expect("stdout запрошен как piped");
    let mut stderr = child.stderr.take().expect("stderr запрошен как piped");

    let out_reader = thread::spawn(move || {
        let mut buf = Vec::new();
        stdout.read_to_end(&mut buf).map(|_| buf)
    });
    let err_reader = thread::spawn(move || read_tail(&mut stderr, STDERR_KEEP));

    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            // Каналы закрылись вместе с процессом, потоки завершатся сами.
            let _ = out_reader.join();
            let _ = err_reader.join();
            return Err(AudioError::Timeout(timeout));
        }
        thread::sleep(Duration::from_millis(20));
    };

    let bytes = out_reader.join().expect("поток чтения stdout")?;
    let stderr_tail = err_reader.join().expect("поток чтения stderr").unwrap_or_default();

    if !status.success() {
        return Err(AudioError::Ffmpeg { code: status.code(), message: last_line(&stderr_tail) });
    }
    Ok(bytes)
}

/// Декодирует `input` в моно 16 кГц, отсчёты в диапазоне [-1, 1].
/// `ffmpeg` — путь к исполняемому файлу, `timeout` — предельное время работы.
pub fn decode(ffmpeg: &Path, input: &Path, timeout: Duration) -> Result<Vec<f32>, AudioError> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-nostdin", "-v", "error", "-i"])
        .arg(input)
        .args(["-vn", "-f", "s16le", "-ar"])
        .arg(SAMPLE_RATE.to_string())
        .args(["-ac", "1", "pipe:1"]);
    let samples = pcm_s16le_to_f32(&run(cmd, timeout)?);
    if samples.is_empty() {
        return Err(AudioError::Empty);
    }
    Ok(samples)
}

/// Вырезает отрезок `[start_sec, end_sec]` из `input` в файл `output`.
/// Формат берётся из расширения `output`: `wav` или `mp3`. Запись идёт во временный
/// файл `<output>.tmp` и затем переименовывается, поэтому обрыв не оставляет полуфайла.
pub fn clip(
    ffmpeg: &Path,
    input: &Path,
    start_sec: f64,
    end_sec: f64,
    output: &Path,
    timeout: Duration,
) -> Result<(), AudioError> {
    if !(start_sec.is_finite() && end_sec.is_finite() && start_sec >= 0.0 && end_sec > start_sec) {
        return Err(AudioError::BadRange { start: start_sec, end: end_sec });
    }
    let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let codec: &[&str] = match ext.as_str() {
        "wav" => &["-c:a", "pcm_s16le"],
        "mp3" => &["-c:a", "libmp3lame", "-q:a", "4"],
        _ => return Err(AudioError::BadFormat(ext)),
    };
    let mut tmp = output.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);

    let mut cmd = Command::new(ffmpeg);
    // `-ss` перед `-i` ищет по входу быстро; с перекодированием точность до кадра.
    cmd.args(["-nostdin", "-v", "error", "-y", "-ss"])
        .arg(format!("{start_sec:.3}"))
        .arg("-t")
        .arg(format!("{:.3}", end_sec - start_sec))
        .arg("-i")
        .arg(input)
        .arg("-vn")
        .args(codec)
        .args(["-f", &ext])
        .arg(&tmp);
    if let Err(e) = run(cmd, timeout) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, output)?;
    Ok(())
}

/// Байты `s16le` в отсчёты `f32`. Лишний нечётный байт в конце отбрасывается.
pub fn pcm_s16le_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
        .collect()
}

/// Читает поток до конца, оставляя только последние `keep` байт.
fn read_tail(r: &mut impl Read, keep: usize) -> io::Result<Vec<u8>> {
    let mut tail: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = r.read(&mut chunk)?;
        if n == 0 {
            return Ok(tail);
        }
        tail.extend_from_slice(&chunk[..n]);
        if tail.len() > keep {
            tail.drain(..tail.len() - keep);
        }
    }
}

/// Последняя непустая строка stderr: у ffmpeg причина обычно в конце.
fn last_line(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    text.lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("причина не указана")
        .to_string()
}

#[cfg(windows)]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_cmd: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn ffmpeg_is_found_inside_macos_bundle_without_path() {
        let root = std::env::temp_dir().join(format!("audio-macos-bundle-{}", std::process::id()));
        let macos = root.join("moji.app/Contents/MacOS");
        let resources = root.join("moji.app/Contents/Resources");
        fs::create_dir_all(&macos).unwrap();
        fs::create_dir_all(&resources).unwrap();
        fs::write(resources.join(FFMPEG_NAME), b"test").unwrap();
        assert_eq!(find_ffmpeg(Some(&macos), None).unwrap(), resources.join(FFMPEG_NAME));
        fs::remove_dir_all(root).unwrap();
    }

    /// ffmpeg из PATH. Если его нет, тесты с ним пропускаются.
    fn ffmpeg() -> Option<PathBuf> {
        let ok = Command::new("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        ok.then(|| PathBuf::from("ffmpeg"))
    }

    /// WAV 8 кГц моно 16 бит: тишина длиной `secs` секунд, чтобы проверить передискретизацию.
    fn write_wav(path: &Path, secs: u32) {
        let rate = 8000u32;
        let data_len = rate * secs * 2;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes()); // PCM
        b.extend_from_slice(&1u16.to_le_bytes()); // моно
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * 2).to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        // Меандр, чтобы звук не был нулевым.
        for i in 0..rate * secs {
            let v: i16 = if (i / 40) % 2 == 0 { 8000 } else { -8000 };
            b.extend_from_slice(&v.to_le_bytes());
        }
        fs::write(path, b).unwrap();
    }

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rust-app-audio-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn pcm_conversion_scales_and_drops_odd_byte() {
        let bytes = [0x00, 0x00, 0x00, 0x40, 0x00, 0x80, 0x7f];
        assert_eq!(pcm_s16le_to_f32(&bytes), vec![0.0, 0.5, -1.0]);
    }

    #[test]
    fn last_line_takes_last_nonempty() {
        assert_eq!(last_line("a\nb: нет файла\n\n".as_bytes()), "b: нет файла");
        assert_eq!(last_line(b""), "причина не указана");
    }

    #[test]
    fn read_tail_keeps_only_end() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        let tail = read_tail(&mut &data[..], 100).unwrap();
        assert_eq!(tail, data[data.len() - 100..]);
    }

    #[test]
    fn missing_ffmpeg_binary_is_spawn_error() {
        let r = decode(Path::new("нет-такого-ffmpeg"), Path::new("x.wav"), Duration::from_secs(1));
        assert!(matches!(r, Err(AudioError::Spawn(_))));
    }

    #[test]
    fn decode_resamples_wav_to_16k() {
        let Some(ff) = ffmpeg() else { return };
        let wav = tmp("tone.wav");
        write_wav(&wav, 2);
        let samples = decode(&ff, &wav, Duration::from_secs(30)).unwrap();
        // 2 с при 16 кГц; допускаем небольшой допуск ffmpeg на краях.
        assert!((samples.len() as i64 - 32_000).abs() < 400, "{}", samples.len());
        assert!(samples.iter().any(|s| s.abs() > 0.1));
    }

    #[test]
    fn decode_reports_ffmpeg_error_for_garbage() {
        let Some(ff) = ffmpeg() else { return };
        let bad = tmp("garbage.wav");
        fs::write(&bad, b"not audio at all").unwrap();
        match decode(&ff, &bad, Duration::from_secs(30)) {
            Err(AudioError::Ffmpeg { message, .. }) => assert!(!message.is_empty()),
            other => panic!("ожидалась ошибка ffmpeg, получено {other:?}"),
        }
    }

    #[test]
    fn find_ffmpeg_prefers_app_dir_then_path() {
        let base = tmp("find");
        let (app, other) = (base.join("app"), base.join("other"));
        for d in [&app, &other] {
            let _ = fs::remove_dir_all(d);
            fs::create_dir_all(d).unwrap();
        }
        let path_var = std::env::join_paths([&other]).unwrap();
        assert!(matches!(
            find_ffmpeg(Some(&app), Some(&path_var)),
            Err(AudioError::FfmpegNotFound)
        ));
        // Только в PATH.
        fs::write(other.join(FFMPEG_NAME), b"x").unwrap();
        assert_eq!(find_ffmpeg(Some(&app), Some(&path_var)).unwrap(), other.join(FFMPEG_NAME));
        // Рядом с приложением важнее PATH.
        fs::write(app.join(FFMPEG_NAME), b"x").unwrap();
        assert_eq!(find_ffmpeg(Some(&app), Some(&path_var)).unwrap(), app.join(FFMPEG_NAME));
        assert!(find_ffmpeg(None, None).is_err());
    }

    #[test]
    fn not_found_message_names_the_binary() {
        let msg = AudioError::FfmpegNotFound.to_string();
        assert!(msg.contains(FFMPEG_NAME) && msg.contains("PATH"));
    }

    #[test]
    fn clip_rejects_bad_range_and_format_before_running() {
        let ff = Path::new("нет-такого-ffmpeg");
        let t = Duration::from_secs(1);
        for (s, e) in [(2.0, 1.0), (-1.0, 1.0), (1.0, 1.0), (f64::NAN, 1.0)] {
            let r = clip(ff, Path::new("a.wav"), s, e, Path::new("o.wav"), t);
            assert!(matches!(r, Err(AudioError::BadRange { .. })), "{s} {e}");
        }
        let r = clip(ff, Path::new("a.wav"), 0.0, 1.0, Path::new("o.ogg"), t);
        assert!(matches!(r, Err(AudioError::BadFormat(_))));
    }

    #[test]
    fn clip_cuts_wav_segment() {
        let Some(ff) = ffmpeg() else { return };
        let src = tmp("clip-src.wav");
        let out = tmp("clip-out.wav");
        let _ = fs::remove_file(&out);
        write_wav(&src, 4);
        clip(&ff, &src, 1.0, 2.5, &out, Duration::from_secs(30)).unwrap();
        let samples = decode(&ff, &out, Duration::from_secs(30)).unwrap();
        // 1,5 с при 16 кГц.
        assert!((samples.len() as i64 - 24_000).abs() < 800, "{}", samples.len());
        assert!(!out.with_extension("wav.tmp").exists());
    }

    #[test]
    fn clip_failure_leaves_no_output_or_tmp() {
        let Some(ff) = ffmpeg() else { return };
        let bad = tmp("clip-bad.wav");
        let out = tmp("clip-bad-out.wav");
        fs::write(&bad, b"not audio").unwrap();
        assert!(matches!(
            clip(&ff, &bad, 0.0, 1.0, &out, Duration::from_secs(30)),
            Err(AudioError::Ffmpeg { .. })
        ));
        assert!(!out.exists());
        assert!(!out.with_extension("wav.tmp").exists());
    }

    #[test]
    fn decode_times_out_and_kills_process() {
        let Some(ff) = ffmpeg() else { return };
        let wav = tmp("long.wav");
        write_wav(&wav, 1);
        // Нулевой тайм-аут срабатывает на первой проверке, пока ffmpeg ещё работает.
        // Если ffmpeg успел завершиться раньше, результат тоже допустим.
        match decode(&ff, &wav, Duration::ZERO) {
            Err(AudioError::Timeout(_)) | Ok(_) => {}
            other => panic!("неожиданный результат: {other:?}"),
        }
    }
}
