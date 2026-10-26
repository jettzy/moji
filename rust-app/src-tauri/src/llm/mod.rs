//! LLM через `llama-server` (llama.cpp): установка сборок (G6) и моделей (G7), запуск
//! процесса (G1), выбор сборки (G2), HTTP-клиент (G3) и ответ без модели (G4).

pub mod answer;
pub mod client;
pub mod decisions;
pub mod general;
pub mod install;
pub mod models;
pub mod setup;
pub mod server;
