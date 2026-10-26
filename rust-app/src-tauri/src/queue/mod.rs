//! Очередь обработки записей: один воркер, порядок поставки.
//!
//! Состояние живёт в `meta.json`: при старте записи в статусе `processing` (приложение
//! закрыли посреди работы) возвращаются в очередь, вместе с `queued` они ставятся по
//! времени создания. Сама обработка вынесена в `Processor`, поэтому очередь проверяется
//! тестами без моделей и ffmpeg.

pub mod pipeline;

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use serde::Serialize;

use crate::storage::{Meta, Status, Storage, StorageError};
use crate::transcribe::whisper::Device;

/// Чем закончилась обработка одной записи.
#[derive(Debug)]
pub enum JobError {
    /// Остановлена флагом отмены: запись получает статус `interrupted`.
    Cancelled,
    /// Ошибка с текстом для пользователя: статус `error`.
    Failed(String),
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "обработка прервана"),
            Self::Failed(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for JobError {}

/// Этап обработки записи.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Decoding,
    Transcribing,
    Diarizing,
    Saving,
}

/// Сведения о ходе обработки.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Progress {
    pub stage: Stage,
    /// Процент этапа, если он известен.
    pub percent: Option<i32>,
    /// Устройство расшифровки, когда оно уже выбрано.
    pub device: Option<Device>,
}

/// Куда обработчик сообщает о ходе работы.
pub type ProgressFn = Arc<dyn Fn(Progress) + Send + Sync>;

/// Событие очереди для интерфейса.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Статус записи изменился.
    State { id: String, status: Status, error: Option<String> },
    Progress { id: String, progress: Progress },
    /// Этап ответа на вопрос по записи («Запускаю модель», «Читаю запись»).
    /// `part`: номер читаемой части и сколько их всего (длинная запись читается по частям).
    Ask { id: String, stage: AskStage, part: Option<(usize, usize)> },
}

/// Этапы ответа на вопрос, которые видит пользователь.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AskStage {
    /// Ищу подходящие места в записи.
    Searching,
    /// Запускается языковая модель (первый вопрос или смена настроек).
    StartingModel,
    /// Модель читает запись целиком (общий вопрос или нет совпадений по словам).
    Reading,
    /// Модель пишет ответ по найденным местам.
    Answering,
}

/// Получатель событий. Вызывается из потоков очереди, не должен блокироваться надолго.
pub type Sink = Arc<dyn Fn(Event) + Send + Sync>;

/// Получатель, который ничего не делает.
pub fn no_events() -> Sink {
    Arc::new(|_| {})
}

/// Обработка одной записи. Вызывается только из потока воркера, по одной за раз.
pub trait Processor: Send + 'static {
    /// `cancel` проверять по ходу работы; при взведённом флаге вернуть `Cancelled`.
    /// `progress` сообщает об этапах и проценте.
    fn process(
        &mut self,
        meta: &Meta,
        cancel: &Arc<AtomicBool>,
        progress: &ProgressFn,
    ) -> Result<(), JobError>;
}

#[derive(Default)]
struct State {
    pending: VecDeque<String>,
    /// Идентификатор записи в работе и её флаг отмены.
    current: Option<(String, Arc<AtomicBool>)>,
    shutdown: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    sink: Sink,
}

impl Shared {
    fn state_event(&self, meta: &Meta) {
        (self.sink)(Event::State {
            id: meta.id.clone(),
            status: meta.status,
            error: meta.error.clone(),
        });
    }
}

/// Очередь с одним воркером. При `Drop` останавливается как `shutdown()`.
pub struct Queue {
    storage: Storage,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Queue {
    /// Возвращает в очередь недоделанные записи и запускает воркер.
    pub fn start(
        storage: Storage,
        mut processor: impl Processor,
        sink: Sink,
    ) -> Result<Self, StorageError> {
        let pending = recover(&storage)?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State { pending, ..State::default() }),
            wake: Condvar::new(),
            sink,
        });
        let worker = {
            let (storage, shared) = (storage.clone(), shared.clone());
            std::thread::spawn(move || run_worker(&storage, &shared, &mut processor))
        };
        Ok(Self { storage, shared, worker: Some(worker) })
    }

    /// Ставит запись в конец очереди. Запись должна существовать; статус становится `queued`.
    /// Если запись уже в очереди или в работе, ничего не меняется.
    pub fn enqueue(&self, id: &str) -> Result<(), StorageError> {
        let mut meta = self.storage.read_meta(id)?;
        let mut st = self.shared.state.lock().unwrap();
        let known = st.pending.iter().any(|p| p == id)
            || st.current.as_ref().is_some_and(|(c, _)| c == id);
        if known {
            return Ok(());
        }
        meta.status = Status::Queued;
        meta.error = None;
        self.storage.write_meta(&meta)?;
        self.shared.state_event(&meta);
        st.pending.push_back(id.to_string());
        self.shared.wake.notify_one();
        Ok(())
    }

    /// Отменяет запись: ту, что в работе, останавливает флагом, ожидающую убирает из очереди.
    /// В обоих случаях статус станет `interrupted`.
    pub fn cancel(&self, id: &str) -> Result<(), StorageError> {
        let mut st = self.shared.state.lock().unwrap();
        if let Some((cur, flag)) = &st.current {
            if cur == id {
                flag.store(true, Ordering::Relaxed);
                return Ok(());
            }
        }
        if let Some(pos) = st.pending.iter().position(|p| p == id) {
            st.pending.remove(pos);
            let mut meta = self.storage.read_meta(id)?;
            meta.status = Status::Interrupted;
            self.storage.write_meta(&meta)?;
            self.shared.state_event(&meta);
        }
        Ok(())
    }

    /// Идентификаторы по порядку обработки: сначала текущая, потом ожидающие.
    pub fn snapshot(&self) -> Vec<String> {
        let st = self.shared.state.lock().unwrap();
        st.current.iter().map(|(id, _)| id.clone()).chain(st.pending.iter().cloned()).collect()
    }

    /// Останавливает воркер: текущая запись отменяется, остальные остаются `queued`
    /// и подхватятся при следующем старте. Ждёт завершения потока.
    pub fn shutdown(&mut self) {
        self.signal_shutdown();
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }

    /// Как `shutdown`, но ждёт не дольше `limit`: этапы без проверки отмены (разбор файла
    /// ffmpeg, диаризация) могут идти минуты, а закрытие окна ждать их не должно.
    /// Если воркер не успел, текущая запись помечается `interrupted` здесь, поток бросается
    /// (процесс всё равно завершается). Возвращает `true`, если воркер остановился сам.
    pub fn shutdown_within(&mut self, limit: std::time::Duration) -> bool {
        let current = self.signal_shutdown();
        let Some(h) = self.worker.take() else { return true };
        let deadline = std::time::Instant::now() + limit;
        while !h.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if h.is_finished() {
            let _ = h.join();
            return true;
        }
        if let Some(id) = current {
            if let Ok(mut meta) = self.storage.read_meta(&id) {
                meta.status = Status::Interrupted;
                let _ = self.storage.write_meta(&meta);
                self.shared.state_event(&meta);
            }
        }
        false
    }

    /// Просит воркер остановиться и отменяет текущую запись. Возвращает её идентификатор.
    fn signal_shutdown(&self) -> Option<String> {
        let mut st = self.shared.state.lock().unwrap();
        st.shutdown = true;
        let current = st.current.as_ref().map(|(id, flag)| {
            flag.store(true, Ordering::Relaxed);
            id.clone()
        });
        self.shared.wake.notify_all();
        current
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Записи `processing` возвращаются в `queued`; все `queued` по времени создания.
fn recover(storage: &Storage) -> Result<VecDeque<String>, StorageError> {
    let mut waiting: Vec<Meta> = Vec::new();
    for mut meta in storage.list()? {
        match meta.status {
            Status::Processing => {
                meta.status = Status::Queued;
                storage.write_meta(&meta)?;
                waiting.push(meta);
            }
            Status::Queued => waiting.push(meta),
            _ => {}
        }
    }
    waiting.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
    Ok(waiting.into_iter().map(|m| m.id).collect())
}

fn run_worker(storage: &Storage, shared: &Shared, processor: &mut impl Processor) {
    loop {
        let (id, cancel) = {
            let mut st = shared.state.lock().unwrap();
            loop {
                if st.shutdown {
                    return;
                }
                if let Some(id) = st.pending.pop_front() {
                    let cancel = Arc::new(AtomicBool::new(false));
                    st.current = Some((id.clone(), cancel.clone()));
                    break (id, cancel);
                }
                st = shared.wake.wait(st).unwrap();
            }
        };
        if let Err(e) = process_one(storage, shared, processor, &id, &cancel) {
            // Статус не записан: запись останется `processing` и вернётся в очередь при старте.
            tracing::error!(%id, "очередь: не записан статус: {e}");
        }
        shared.state.lock().unwrap().current = None;
    }
}

fn process_one(
    storage: &Storage,
    shared: &Shared,
    processor: &mut impl Processor,
    id: &str,
    cancel: &Arc<AtomicBool>,
) -> Result<(), StorageError> {
    let mut meta = match storage.read_meta(id) {
        Ok(m) => m,
        // Запись удалили, пока она ждала.
        Err(StorageError::NotFound(_)) => return Ok(()),
        Err(e) => return Err(e),
    };
    meta.status = Status::Processing;
    meta.error = None;
    storage.write_meta(&meta)?;
    shared.state_event(&meta);

    let result = if cancel.load(Ordering::Relaxed) {
        Err(JobError::Cancelled)
    } else {
        let progress: ProgressFn = {
            let (sink, id) = (shared.sink.clone(), id.to_string());
            Arc::new(move |progress| sink(Event::Progress { id: id.clone(), progress }))
        };
        processor.process(&meta, cancel, &progress)
    };
    // Процессор мог обновить meta.json (длительность, говорящие): читаем заново.
    let mut meta = match storage.read_meta(id) {
        Ok(m) => m,
        Err(StorageError::NotFound(_)) => return Ok(()),
        Err(e) => return Err(e),
    };
    match result {
        Ok(()) => {
            tracing::info!(%id, "запись обработана");
            meta.status = Status::Done;
        }
        Err(JobError::Cancelled) => {
            tracing::info!(%id, "обработка прервана");
            meta.status = Status::Interrupted;
        }
        Err(JobError::Failed(e)) => {
            tracing::error!(%id, "ошибка обработки: {e}");
            meta.status = Status::Error;
            meta.error = Some(e);
        }
    }
    storage.write_meta(&meta)?;
    shared.state_event(&meta);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::Duration;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("queue-test-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Запоминает порядок вызовов; `fail` — имя, на котором падает; `block` ждёт отмены.
    struct Fake {
        seen: mpsc::Sender<String>,
        fail: Option<String>,
        block: Option<String>,
    }
    impl Processor for Fake {
        fn process(
            &mut self,
            meta: &Meta,
            cancel: &Arc<AtomicBool>,
            progress: &ProgressFn,
        ) -> Result<(), JobError> {
            self.seen.send(meta.name.clone()).unwrap();
            if self.block.as_deref() == Some(&meta.name) {
                while !cancel.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                return Err(JobError::Cancelled);
            }
            progress(Progress { stage: Stage::Transcribing, percent: Some(50), device: None });
            if self.fail.as_deref() == Some(&meta.name) {
                return Err(JobError::Failed("сломалось".into()));
            }
            Ok(())
        }
    }

    fn fake(fail: Option<&str>, block: Option<&str>) -> (Fake, mpsc::Receiver<String>) {
        let (tx, rx) = mpsc::channel();
        (Fake { seen: tx, fail: fail.map(Into::into), block: block.map(Into::into) }, rx)
    }

    fn wait_status(st: &Storage, id: &str, want: Status) {
        for _ in 0..400 {
            if st.read_meta(id).unwrap().status == want {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("запись {id} не стала {want:?}: {:?}", st.read_meta(id).unwrap().status);
    }

    #[test]
    fn processes_in_order_of_submission() {
        let dir = TempDir::new("order");
        let st = Storage::open(&dir.0).unwrap();
        let (p, rx) = fake(None, None);
        let mut q = Queue::start(st.clone(), p, no_events()).unwrap();
        let ids: Vec<_> =
            ["a", "b", "c"].iter().map(|n| st.create(n, "tiny", None).unwrap().id).collect();
        for id in &ids {
            q.enqueue(id).unwrap();
        }
        wait_status(&st, &ids[2], Status::Done);
        q.shutdown();
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["a", "b", "c"]);
    }

    #[test]
    fn failure_marks_error_and_queue_continues() {
        let dir = TempDir::new("fail");
        let st = Storage::open(&dir.0).unwrap();
        let a = st.create("a", "tiny", None).unwrap().id;
        let b = st.create("b", "tiny", None).unwrap().id;
        let (p, _rx) = fake(Some("a"), None);
        let q = Queue::start(st.clone(), p, no_events()).unwrap();
        wait_status(&st, &b, Status::Done);
        let meta = st.read_meta(&a).unwrap();
        assert_eq!(meta.status, Status::Error);
        assert_eq!(meta.error.as_deref(), Some("сломалось"));
        drop(q);
    }

    #[test]
    fn restart_requeues_processing_records() {
        let dir = TempDir::new("restart");
        let st = Storage::open(&dir.0).unwrap();
        let mut stuck = st.create("stuck", "tiny", None).unwrap();
        stuck.status = Status::Processing;
        st.write_meta(&stuck).unwrap();
        let mut finished = st.create("finished", "tiny", None).unwrap();
        finished.status = Status::Done;
        st.write_meta(&finished).unwrap();
        let (p, rx) = fake(None, None);
        let q = Queue::start(st.clone(), p, no_events()).unwrap();
        wait_status(&st, &stuck.id, Status::Done);
        drop(q);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["stuck"]);
        assert_eq!(st.read_meta(&finished.id).unwrap().status, Status::Done);
    }

    #[test]
    fn cancel_current_and_pending() {
        let dir = TempDir::new("cancel");
        let st = Storage::open(&dir.0).unwrap();
        let (p, rx) = fake(None, Some("long"));
        let q = Queue::start(st.clone(), p, no_events()).unwrap();
        let long = st.create("long", "tiny", None).unwrap().id;
        let next = st.create("next", "tiny", None).unwrap().id;
        q.enqueue(&long).unwrap();
        q.enqueue(&next).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "long");
        assert_eq!(q.snapshot(), [long.clone(), next.clone()]);
        q.cancel(&next).unwrap();
        assert_eq!(st.read_meta(&next).unwrap().status, Status::Interrupted);
        q.cancel(&long).unwrap();
        wait_status(&st, &long, Status::Interrupted);
        assert!(rx.try_recv().is_err(), "отменённая ожидающая запись не должна запускаться");
    }

    #[test]
    fn shutdown_interrupts_current_and_keeps_rest_queued() {
        let dir = TempDir::new("shutdown");
        let st = Storage::open(&dir.0).unwrap();
        let (p, rx) = fake(None, Some("long"));
        let mut q = Queue::start(st.clone(), p, no_events()).unwrap();
        let long = st.create("long", "tiny", None).unwrap().id;
        let next = st.create("next", "tiny", None).unwrap().id;
        q.enqueue(&long).unwrap();
        q.enqueue(&next).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "long");
        q.shutdown();
        assert_eq!(st.read_meta(&long).unwrap().status, Status::Interrupted);
        assert_eq!(st.read_meta(&next).unwrap().status, Status::Queued);
    }

    #[test]
    fn events_report_state_changes_and_progress() {
        let dir = TempDir::new("events");
        let st = Storage::open(&dir.0).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink: Sink = {
            let events = events.clone();
            Arc::new(move |e| events.lock().unwrap().push(e))
        };
        let (p, _rx) = fake(None, None);
        let mut q = Queue::start(st.clone(), p, sink).unwrap();
        let id = st.create("a", "tiny", None).unwrap().id;
        q.enqueue(&id).unwrap();
        wait_status(&st, &id, Status::Done);
        q.shutdown();
        let got = events.lock().unwrap().clone();
        let state = |status| Event::State { id: id.clone(), status, error: None };
        let progress = Event::Progress {
            id: id.clone(),
            progress: Progress { stage: Stage::Transcribing, percent: Some(50), device: None },
        };
        assert_eq!(
            got,
            [state(Status::Queued), state(Status::Processing), progress, state(Status::Done)]
        );
    }

    /// Обработчик, не проверяющий отмену: имитирует ffmpeg или диаризацию.
    struct Deaf;
    impl Processor for Deaf {
        fn process(
            &mut self,
            _meta: &Meta,
            _cancel: &Arc<AtomicBool>,
            _progress: &ProgressFn,
        ) -> Result<(), JobError> {
            std::thread::sleep(Duration::from_millis(600));
            Ok(())
        }
    }

    #[test]
    fn shutdown_within_marks_interrupted_when_worker_does_not_stop() {
        let dir = TempDir::new("deaf");
        let st = Storage::open(&dir.0).unwrap();
        let mut q = Queue::start(st.clone(), Deaf, no_events()).unwrap();
        let id = st.create("a", "tiny", None).unwrap().id;
        q.enqueue(&id).unwrap();
        wait_status(&st, &id, Status::Processing);
        let clean = q.shutdown_within(Duration::from_millis(50));
        assert!(!clean);
        assert_eq!(st.read_meta(&id).unwrap().status, Status::Interrupted);
    }

    #[test]
    fn shutdown_within_is_clean_when_worker_stops_in_time() {
        let dir = TempDir::new("clean");
        let st = Storage::open(&dir.0).unwrap();
        let (p, rx) = fake(None, Some("long"));
        let mut q = Queue::start(st.clone(), p, no_events()).unwrap();
        let id = st.create("long", "tiny", None).unwrap().id;
        q.enqueue(&id).unwrap();
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(q.shutdown_within(Duration::from_secs(2)));
        assert_eq!(st.read_meta(&id).unwrap().status, Status::Interrupted);
    }

    #[test]
    fn deleted_record_is_skipped() {
        let dir = TempDir::new("deleted");
        let st = Storage::open(&dir.0).unwrap();
        let gone = st.create("gone", "tiny", None).unwrap().id;
        let kept = st.create("kept", "tiny", None).unwrap().id;
        st.delete(&gone).unwrap();
        let (p, rx) = fake(None, None);
        let q = Queue::start(st.clone(), p, no_events()).unwrap();
        wait_status(&st, &kept, Status::Done);
        drop(q);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["kept"]);
    }
}
