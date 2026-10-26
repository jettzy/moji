//! HTTP-клиент к `llama-server` (OpenAI-совместимый `/v1/chat/completions`):
//! тайм-аут запроса и повтор при временных ошибках.

use std::fmt;
use std::thread;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

/// Тайм-аут одного запроса: ответ маленькой модели на CPU может идти минуты.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);
/// Сколько раз повторять после первой неудачи.
pub const DEFAULT_RETRIES: u32 = 2;
/// Тайм-аут запроса, в котором модель читает часть записи целиком (до 14 тыс. токенов).
/// Замер 2026-10-27 (Gemma 4 12B, RTX 5060 Ti 8 ГБ, часть видеопамяти занята другими программами):
/// 14 тыс. токенов разбираются 170 с, на процессоре минуты: обычных 180 с не хватает.
pub const READING_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Повторов для чтения части: каждый повтор может стоить минут, поэтому не больше одного.
pub const READING_RETRIES: u32 = 1;
const DEFAULT_BACKOFF: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Message {
    pub role: &'static str,
    pub content: String,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self { role: "system", content: content.into() }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self { role: "user", content: content.into() }
    }
}

#[derive(Debug)]
pub enum ClientError {
    /// Нет соединения или оно оборвалось.
    Network(String),
    /// Ответ не пришёл за отведённое время.
    Timeout(Duration),
    /// Сервер ответил ошибкой.
    Http { status: u16, body: String },
    /// Ответ не похож на ответ чат-модели.
    BadResponse(String),
    /// Пользователь остановил ответ.
    Cancelled,
}

impl ClientError {
    /// Стоит ли повторять запрос: сеть, тайм-аут, 5xx (в том числе 503 «модель грузится») и 429.
    fn is_transient(&self) -> bool {
        match self {
            Self::Network(_) | Self::Timeout(_) => true,
            Self::Http { status, .. } => *status >= 500 || *status == 429,
            Self::BadResponse(_) | Self::Cancelled => false,
        }
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(e) => write!(f, "нет связи с языковой моделью: {e}"),
            Self::Timeout(d) => write!(f, "языковая модель не ответила за {} с", d.as_secs()),
            Self::Http { status, body } => {
                write!(f, "языковая модель вернула ошибку {status}: {body}")
            }
            Self::BadResponse(e) => write!(f, "непонятный ответ языковой модели: {e}"),
            Self::Cancelled => write!(f, "ответ остановлен"),
        }
    }
}

impl std::error::Error for ClientError {}

#[derive(Clone)]
pub struct ChatClient {
    base_url: String,
    http: reqwest::blocking::Client,
    timeout: Duration,
    retries: u32,
    backoff: Duration,
}

impl ChatClient {
    /// `base_url` вида `http://127.0.0.1:8080`, `timeout` — на каждый запрос.
    pub fn new(base_url: &str, timeout: Duration, retries: u32) -> Self {
        Self::with_backoff(base_url, timeout, retries, DEFAULT_BACKOFF)
    }

    pub fn with_backoff(base_url: &str, timeout: Duration, retries: u32, backoff: Duration) -> Self {
        let http = reqwest::blocking::Client::builder()
            .timeout(timeout)
            .connect_timeout(Duration::from_secs(5))
            // Сервер на localhost: системный прокси здесь не нужен.
            .no_proxy()
            .build()
            .expect("клиент HTTP собирается без пользовательских настроек");
        Self { base_url: base_url.trim_end_matches('/').to_string(), http, timeout, retries, backoff }
    }

    /// Просит модель ответить на `messages`. Временные ошибки повторяются
    /// до `retries` раз с растущей паузой.
    pub fn complete(&self, messages: &[Message], max_tokens: u32) -> Result<String, ClientError> {
        let mut attempt = 0;
        loop {
            match self.try_once(messages, max_tokens) {
                Ok(text) => return Ok(text),
                Err(e) if e.is_transient() && attempt < self.retries => {
                    attempt += 1;
                    thread::sleep(self.backoff * attempt);
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Как `complete`, но ждёт ответ, проверяя `cancelled` каждые 200 мс. При остановке возвращает
    /// `Cancelled` сразу; запрос в фоновом потоке доработает сам (или оборвётся, если сервер
    /// остановят). Нужно для долгих запросов: чтение часа записи занимает минуты.
    pub fn complete_cancellable(
        &self,
        messages: &[Message],
        max_tokens: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<String, ClientError> {
        let (tx, rx) = std::sync::mpsc::channel();
        let me = self.clone();
        let messages = messages.to_vec();
        thread::spawn(move || {
            let _ = tx.send(me.complete(&messages, max_tokens));
        });
        loop {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(result) => return result,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if cancelled() {
                        return Err(ClientError::Cancelled);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(ClientError::Network("поток запроса завершился".into()));
                }
            }
        }
    }

    fn try_once(&self, messages: &[Message], max_tokens: u32) -> Result<String, ClientError> {
        let body = json!({
            "messages": messages,
            "temperature": 0.2,
            "max_tokens": max_tokens,
            "stream": false,
        });
        let resp = self
            .http
            .post(format!("{}/v1/chat/completions", self.base_url))
            .json(&body)
            .send()
            .map_err(|e| {
                if e.is_timeout() {
                    ClientError::Timeout(self.timeout)
                } else {
                    ClientError::Network(e.to_string())
                }
            })?;
        let status = resp.status().as_u16();
        let text = resp.text().map_err(|e| {
            if e.is_timeout() { ClientError::Timeout(self.timeout) } else { ClientError::Network(e.to_string()) }
        })?;
        if status != 200 {
            return Err(ClientError::Http { status, body: text.chars().take(300).collect() });
        }
        let value: Value =
            serde_json::from_str(&text).map_err(|e| ClientError::BadResponse(e.to_string()))?;
        value["choices"][0]["message"]["content"]
            .as_str()
            .map(|s| s.trim().to_string())
            .ok_or_else(|| ClientError::BadResponse("в ответе нет choices[0].message.content".into()))
    }
}

#[cfg(test)]
pub(crate) mod testserver {
    //! Подставной HTTP-сервер: на каждое соединение отвечает по очереди из списка.

    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::Duration;

    #[derive(Clone)]
    pub struct Reply {
        pub status: &'static str,
        pub body: String,
        /// Пауза перед ответом.
        pub delay: Duration,
    }

    impl Reply {
        pub fn ok_chat(text: &str) -> Self {
            let body = serde_json::json!({"choices": [{"message": {"role": "assistant", "content": text}}]});
            Self { status: "200 OK", body: body.to_string(), delay: Duration::ZERO }
        }

        pub fn status(status: &'static str, body: &str) -> Self {
            Self { status, body: body.to_string(), delay: Duration::ZERO }
        }

        pub fn slow(mut self, d: Duration) -> Self {
            self.delay = d;
            self
        }
    }

    /// Запускает сервер; последний ответ повторяется, если запросов больше, чем ответов.
    /// Возвращает адрес и счётчик принятых запросов.
    pub fn serve(replies: Vec<Reply>) -> (String, Arc<AtomicUsize>) {
        let (url, count, _) = serve_sized(replies);
        (url, count)
    }

    /// То же, но ещё запоминает размер каждого запроса в байтах (по порядку приёма).
    pub fn serve_sized(replies: Vec<Reply>) -> (String, Arc<AtomicUsize>, Arc<std::sync::Mutex<Vec<usize>>>) {
        let sizes: Arc<std::sync::Mutex<Vec<usize>>> = Arc::default();
        let sizes_out = Arc::clone(&sizes);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&count);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let n = c.fetch_add(1, Ordering::SeqCst);
                let reply = replies[n.min(replies.len() - 1)].clone();
                let sizes = Arc::clone(&sizes);
                thread::spawn(move || {
                    // Читаем запрос целиком (большие запросы приходят частями), иначе клиент
                    // получит сброс соединения до ответа.
                    let mut buf = [0u8; 8192];
                    let _ = s.set_read_timeout(Some(Duration::from_millis(150)));
                    let mut total = 0;
                    while let Ok(n) = s.read(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        total += n;
                    }
                    sizes.lock().unwrap().push(total);
                    thread::sleep(reply.delay);
                    let _ = write!(
                        s,
                        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        reply.status,
                        reply.body.len(),
                        reply.body
                    );
                });
            }
        });
        (url, count, sizes_out)
    }
}

#[cfg(test)]
mod tests {
    use super::testserver::{Reply, serve};
    use super::*;
    use std::sync::atomic::Ordering;
    use std::time::Instant;

    fn client(url: &str, timeout_ms: u64, retries: u32) -> ChatClient {
        ChatClient::with_backoff(url, Duration::from_millis(timeout_ms), retries, Duration::from_millis(20))
    }

    fn msgs() -> Vec<Message> {
        vec![Message::system("s"), Message::user("вопрос")]
    }

    #[test]
    fn returns_trimmed_model_text() {
        let (url, count) = serve(vec![Reply::ok_chat("  Ответ модели.\n")]);
        let r = client(&url, 3000, 2).complete(&msgs(), 100).unwrap();
        assert_eq!(r, "Ответ модели.");
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn retries_while_server_is_loading_then_succeeds() {
        let loading = Reply::status("503 Service Unavailable", r#"{"error":"Loading model"}"#);
        let (url, count) = serve(vec![loading.clone(), loading, Reply::ok_chat("готово")]);
        let r = client(&url, 3000, 2).complete(&msgs(), 100).unwrap();
        assert_eq!(r, "готово");
        assert_eq!(count.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn gives_up_after_configured_retries() {
        let (url, count) = serve(vec![Reply::status("500 Internal Server Error", "boom")]);
        let r = client(&url, 3000, 2).complete(&msgs(), 100);
        assert!(matches!(r, Err(ClientError::Http { status: 500, .. })));
        assert_eq!(count.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn client_errors_are_not_retried() {
        let (url, count) = serve(vec![Reply::status("400 Bad Request", "плохой запрос")]);
        let r = client(&url, 3000, 5).complete(&msgs(), 100);
        match r {
            Err(ClientError::Http { status: 400, body }) => assert!(body.contains("плохой")),
            other => panic!("{other:?}"),
        }
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn slow_server_hits_timeout_and_is_retried() {
        let (url, count) = serve(vec![Reply::ok_chat("поздно").slow(Duration::from_millis(1500))]);
        let started = Instant::now();
        let r = client(&url, 300, 1).complete(&msgs(), 100);
        assert!(matches!(r, Err(ClientError::Timeout(_))), "{r:?}");
        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert!(started.elapsed() < Duration::from_millis(1400));
    }

    #[test]
    fn slow_first_reply_then_fast_one_succeeds_on_retry() {
        let (url, _) = serve(vec![Reply::ok_chat("медленно").slow(Duration::from_millis(1200)), Reply::ok_chat("быстро")]);
        assert_eq!(client(&url, 300, 1).complete(&msgs(), 100).unwrap(), "быстро");
    }

    #[test]
    fn garbage_response_is_bad_response_without_retry() {
        let (url, count) = serve(vec![Reply { status: "200 OK", body: "не json".into(), delay: Duration::ZERO }]);
        assert!(matches!(client(&url, 3000, 3).complete(&msgs(), 10), Err(ClientError::BadResponse(_))));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        let (url, _) = serve(vec![Reply { status: "200 OK", body: r#"{"choices":[]}"#.into(), delay: Duration::ZERO }]);
        assert!(matches!(client(&url, 3000, 0).complete(&msgs(), 10), Err(ClientError::BadResponse(_))));
    }

    #[test]
    fn dead_server_is_network_error() {
        let port = crate::llm::server::free_port().unwrap();
        // Отказ в соединении на Windows приходит не сразу, поэтому тайм-аут щедрый.
        let r = client(&format!("http://127.0.0.1:{port}"), 8000, 0).complete(&msgs(), 10);
        assert!(matches!(r, Err(ClientError::Network(_))), "{r:?}");
    }

    #[test]
    fn error_messages_are_russian() {
        assert!(ClientError::Timeout(Duration::from_secs(5)).to_string().contains("не ответила"));
        assert!(ClientError::Network("x".into()).to_string().contains("нет связи"));
    }
}
