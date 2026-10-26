//! Нарезка расшифровки на окна по времени.
//!
//! Соседние сегменты склеиваются в окна длиной около `target_ms`. Каждое следующее окно
//! начинается с последнего сегмента предыдущего (перекрытие в один сегмент), чтобы мысль
//! на границе окон не терялась.

use serde::{Deserialize, Serialize};

use crate::transcribe::whisper::Segment;

/// Целевая длина окна, как в удалённой Python-версии (25 с).
pub const DEFAULT_TARGET_MS: u64 = 25_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// Диапазон сегментов `[seg_from, seg_to)` в расшифровке.
    pub seg_from: usize,
    pub seg_to: usize,
}

/// Режет `segments` на окна. Окно всегда содержит хотя бы один сегмент, даже если тот
/// длиннее `target_ms`. Пустой вход даёт пустой результат.
pub fn make_chunks(segments: &[Segment], target_ms: u64) -> Vec<Chunk> {
    let n = segments.len();
    let mut chunks = Vec::new();
    let mut i = 0;
    while i < n {
        let start = segments[i].start_ms;
        let mut j = i;
        while j < n && segments[j].end_ms.saturating_sub(start) <= target_ms {
            j += 1;
        }
        if j == i {
            j = i + 1;
        }
        let part = &segments[i..j];
        chunks.push(Chunk {
            start_ms: part[0].start_ms,
            end_ms: part[part.len() - 1].end_ms,
            text: part.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" "),
            seg_from: i,
            seg_to: j,
        });
        if j >= n {
            break;
        }
        // Перекрытие в один сегмент, но не меньше шага на один сегмент вперёд.
        i = (i + 1).max(j - 1);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start_ms: u64, end_ms: u64, text: &str) -> Segment {
        Segment { start_ms, end_ms, text: text.into(), speaker: None }
    }

    /// n сегментов по `len_ms` подряд.
    fn run(n: usize, len_ms: u64) -> Vec<Segment> {
        (0..n)
            .map(|k| seg(k as u64 * len_ms, (k as u64 + 1) * len_ms, &format!("s{k}")))
            .collect()
    }

    #[test]
    fn empty_input_gives_no_chunks() {
        assert!(make_chunks(&[], DEFAULT_TARGET_MS).is_empty());
    }

    #[test]
    fn short_recording_is_one_chunk() {
        let c = make_chunks(&run(3, 5000), DEFAULT_TARGET_MS);
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].start_ms, c[0].end_ms, c[0].seg_from, c[0].seg_to), (0, 15_000, 0, 3));
        assert_eq!(c[0].text, "s0 s1 s2");
    }

    #[test]
    fn windows_overlap_by_one_segment() {
        // Сегменты по 10 с, окно 25 с: в окно влезают 2 сегмента (до 20 с).
        let c = make_chunks(&run(5, 10_000), 25_000);
        let ranges: Vec<_> = c.iter().map(|c| (c.seg_from, c.seg_to)).collect();
        assert_eq!(ranges, vec![(0, 2), (1, 3), (2, 4), (3, 5)]);
        assert_eq!(c[1].start_ms, 10_000);
        assert_eq!(c[3].end_ms, 50_000);
    }

    #[test]
    fn overlong_segment_forms_its_own_window_and_progress_is_made() {
        let segs = vec![seg(0, 60_000, "long"), seg(60_000, 62_000, "tail")];
        let c = make_chunks(&segs, 25_000);
        assert_eq!((c[0].seg_from, c[0].seg_to), (0, 1));
        assert_eq!(c.last().unwrap().seg_to, 2);
        assert!(c.len() <= 3);
    }

    #[test]
    fn every_segment_is_covered_and_order_is_kept() {
        let segs = run(40, 3000);
        let c = make_chunks(&segs, 25_000);
        let mut covered = vec![false; segs.len()];
        for w in &c {
            for k in w.seg_from..w.seg_to {
                covered[k] = true;
            }
        }
        assert!(covered.iter().all(|&x| x));
        assert!(c.windows(2).all(|w| w[0].start_ms < w[1].start_ms && w[0].seg_from < w[1].seg_from));
        assert!(c.iter().all(|w| w.end_ms - w.start_ms <= 25_000 || w.seg_to - w.seg_from == 1));
    }

    #[test]
    fn single_segment_gives_single_chunk() {
        let c = make_chunks(&[seg(0, 1000, "x")], 25_000);
        assert_eq!(c.len(), 1);
    }
}
