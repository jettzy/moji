//! Смысловой поиск: эмбеддинги окон через fastembed-rs и индекс в папке записи.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use fastembed::{EmbeddingModel, TextEmbedding, TextInitOptions};

/// Модель эмбеддингов (многоязычная, квантованная, 384 измерения). Тот же кэш fastembed,
/// что был у Python-версии: `<models>/fastembed`.
pub const MODEL_ID: &str = "paraphrase-multilingual-MiniLM-L12-v2-onnx-Q";

/// Имя файла индекса в папке записи.
pub const INDEX_FILE: &str = "embeddings.bin";

const MAGIC: &[u8; 4] = b"EMB1";

#[derive(Debug)]
pub enum EmbedError {
    /// Модель не загрузилась (нет файлов в кэше и сети, ошибка ONNX Runtime).
    Model(String),
    Io(io::Error),
    /// Файл индекса повреждён или построен другой моделью.
    BadIndex(&'static str),
}

impl fmt::Display for EmbedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(e) => write!(f, "модель смыслового поиска недоступна: {e}"),
            Self::Io(e) => write!(f, "ошибка диска: {e}"),
            Self::BadIndex(why) => write!(f, "индекс смыслового поиска повреждён: {why}"),
        }
    }
}

impl std::error::Error for EmbedError {}

impl From<io::Error> for EmbedError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Каталог кэша fastembed внутри каталога моделей.
pub fn cache_dir(models_dir: &Path) -> PathBuf {
    models_dir.join("fastembed")
}

pub struct Embedder {
    model: TextEmbedding,
}

impl Embedder {
    /// Загружает модель из `cache_dir`, при отсутствии скачивает с Hugging Face.
    pub fn new(cache_dir: &Path) -> Result<Self, EmbedError> {
        let opts = TextInitOptions::new(EmbeddingModel::ParaphraseMLMiniLML12V2Q)
            .with_cache_dir(cache_dir.to_path_buf())
            .with_show_download_progress(false);
        let model = TextEmbedding::try_new(opts).map_err(|e| EmbedError::Model(e.to_string()))?;
        Ok(Self { model })
    }

    /// Эмбеддинги, нормированные до единичной длины: скалярное произведение даёт косинус.
    pub fn embed<S: AsRef<str> + Send + Sync>(
        &mut self,
        texts: &[S],
    ) -> Result<Vec<Vec<f32>>, EmbedError> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let mut out =
            self.model.embed(texts, None).map_err(|e| EmbedError::Model(e.to_string()))?;
        out.iter_mut().for_each(|v| normalize(v));
        Ok(out)
    }
}

fn normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        v.iter_mut().for_each(|x| *x /= norm);
    }
}

/// Векторы окон одной записи.
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddingIndex {
    pub dim: usize,
    pub vectors: Vec<Vec<f32>>,
}

impl EmbeddingIndex {
    pub fn new(vectors: Vec<Vec<f32>>) -> Self {
        let dim = vectors.first().map_or(0, Vec::len);
        Self { dim, vectors }
    }

    /// Сходство запроса с каждым окном, обрезанное до [0, 1].
    pub fn scores(&self, query: &[f32]) -> Vec<f32> {
        self.vectors
            .iter()
            .map(|v| v.iter().zip(query).map(|(a, b)| a * b).sum::<f32>().clamp(0.0, 1.0))
            .collect()
    }

    /// Формат: `EMB1`, u32 длина id модели, id, u32 размерность, u32 число векторов, f32 LE.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(16 + self.vectors.len() * self.dim * 4);
        b.extend_from_slice(MAGIC);
        b.extend_from_slice(&(MODEL_ID.len() as u32).to_le_bytes());
        b.extend_from_slice(MODEL_ID.as_bytes());
        b.extend_from_slice(&(self.dim as u32).to_le_bytes());
        b.extend_from_slice(&(self.vectors.len() as u32).to_le_bytes());
        for v in &self.vectors {
            for x in v {
                b.extend_from_slice(&x.to_le_bytes());
            }
        }
        b
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self, EmbedError> {
        let bad = EmbedError::BadIndex;
        let u32_at = |pos: usize| -> Result<usize, EmbedError> {
            b.get(pos..pos + 4)
                .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
                .ok_or(bad("файл обрезан"))
        };
        if b.get(..4) != Some(MAGIC.as_slice()) {
            return Err(bad("не тот формат"));
        }
        let id_len = u32_at(4)?;
        let id_end = 8usize.checked_add(id_len).ok_or(bad("файл обрезан"))?;
        if b.get(8..id_end) != Some(MODEL_ID.as_bytes()) {
            return Err(bad("индекс построен другой моделью"));
        }
        let dim = u32_at(id_end)?;
        let count = u32_at(id_end + 4)?;
        let data = b.get(id_end + 8..).ok_or(bad("файл обрезан"))?;
        let expected =
            dim.checked_mul(count).and_then(|n| n.checked_mul(4)).ok_or(bad("размер"))?;
        if data.len() != expected {
            return Err(bad("размер не совпал"));
        }
        let mut vectors = Vec::with_capacity(count);
        for i in 0..count {
            let row = &data[i * dim * 4..(i + 1) * dim * 4];
            vectors.push(
                row.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
            );
        }
        Ok(Self { dim, vectors })
    }

    /// Атомарная запись: во временный файл, затем переименование.
    pub fn save(&self, record_dir: &Path) -> Result<(), EmbedError> {
        let tmp = record_dir.join(format!("{INDEX_FILE}.tmp"));
        fs::write(&tmp, self.to_bytes())?;
        fs::rename(&tmp, record_dir.join(INDEX_FILE))?;
        Ok(())
    }

    /// Читает индекс; `Ok(None)`, если файла нет (индекс ещё не строился).
    pub fn load(record_dir: &Path) -> Result<Option<Self>, EmbedError> {
        match fs::read(record_dir.join(INDEX_FILE)) {
            Ok(b) => Self::from_bytes(&b).map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rust-app-embed-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn unit(v: &[f32]) -> Vec<f32> {
        let mut v = v.to_vec();
        normalize(&mut v);
        v
    }

    #[test]
    fn index_roundtrips_through_bytes_and_disk() {
        let idx = EmbeddingIndex::new(vec![unit(&[1.0, 2.0, 3.0]), unit(&[0.0, 1.0, 0.0])]);
        assert_eq!(EmbeddingIndex::from_bytes(&idx.to_bytes()).unwrap(), idx);
        let dir = tmp_dir("rt");
        assert_eq!(EmbeddingIndex::load(&dir).unwrap(), None);
        idx.save(&dir).unwrap();
        assert_eq!(EmbeddingIndex::load(&dir).unwrap(), Some(idx));
        assert!(!dir.join("embeddings.bin.tmp").exists());
    }

    #[test]
    fn broken_or_foreign_files_are_rejected() {
        let idx = EmbeddingIndex::new(vec![unit(&[1.0, 0.0])]);
        let good = idx.to_bytes();
        assert!(EmbeddingIndex::from_bytes(b"").is_err());
        assert!(EmbeddingIndex::from_bytes(b"XXXX0000").is_err());
        assert!(EmbeddingIndex::from_bytes(&good[..good.len() - 1]).is_err());
        let mut foreign = good.clone();
        foreign[8] ^= 0xff; // испорчен id модели
        assert!(EmbeddingIndex::from_bytes(&foreign).is_err());
        let mut extra = good;
        extra.push(0);
        assert!(EmbeddingIndex::from_bytes(&extra).is_err());
    }

    #[test]
    fn empty_index_roundtrips() {
        let idx = EmbeddingIndex::new(vec![]);
        assert_eq!(EmbeddingIndex::from_bytes(&idx.to_bytes()).unwrap(), idx);
    }

    #[test]
    fn scores_are_cosines_clipped_to_unit_range() {
        let idx =
            EmbeddingIndex::new(vec![unit(&[1.0, 0.0]), unit(&[1.0, 1.0]), unit(&[-1.0, 0.0])]);
        let s = idx.scores(&unit(&[1.0, 0.0]));
        assert!((s[0] - 1.0).abs() < 1e-6);
        assert!((s[1] - 0.707_106_77).abs() < 1e-5);
        assert_eq!(s[2], 0.0);
    }

    /// Реальная модель из кэша (`EMBED_TEST_CACHE`, каталог `fastembed`; если файлов нет,
    /// скачает). Запуск: `cargo test real_embeddings -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_embeddings_rank_related_text_first() {
        let cache = PathBuf::from(std::env::var("EMBED_TEST_CACHE").unwrap());
        let mut e = Embedder::new(&cache).unwrap();
        let docs = [
            "Мы обсудили бюджет проекта и сроки поставки",
            "Вчера была отличная погода, светило солнце",
            "Договорились подготовить смету на следующей неделе",
        ];
        let v = e.embed(&docs).unwrap();
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].len(), 384);
        let idx = EmbeddingIndex::new(v);
        let q = e.embed(&["сколько стоит проект?"]).unwrap();
        let s = idx.scores(&q[0]);
        println!("{s:?}");
        assert!(s[0] > s[1] && s[2] > s[1]);
    }
}
