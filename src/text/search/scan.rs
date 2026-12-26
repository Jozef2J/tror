use super::*;

pub(super) struct Batch {
    pub matches: Vec<(usize, usize)>,
    pub percent: usize,
    pub done: bool,
    pub truncated: bool,
}

pub(super) fn scan(
    rope: &Rope,
    re: &Regex,
    literal_chars: Option<usize>,
    cancel: &AtomicBool,
    mut emit: impl FnMut(Batch),
) {
    let len = rope.len_chars();
    let mut batch = Vec::new();
    let mut count = 0;
    let mut next = 0;
    let mut last = std::time::Instant::now();
    let mut report = |pos: usize, matches: &mut Vec<_>, first: bool| {
        if first || last.elapsed().as_millis() >= 40 {
            emit(Batch {
                matches: std::mem::take(matches),
                percent: (pos as u64 * 100 / len.max(1) as u64).min(99) as usize,
                done: false,
                truncated: false,
            });
            last = std::time::Instant::now();
        }
    };
    let mut base = 0;
    while base < len {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let limit = if literal_chars.is_some() {
            (base + 65536).min(len)
        } else {
            len
        };
        let start = base.saturating_sub(1);
        let end = (limit + literal_chars.unwrap_or(0) + 1).min(len);
        let slice = rope.slice(start..end);
        let mut text = String::with_capacity(slice.len_bytes());
        for chunk in slice.chunks() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            text.push_str(chunk);
        }
        let mut byte = slice.char_to_byte(next.max(base) - start);
        let cutoff = slice.char_to_byte(limit - start);
        let mut pos = next.max(base);
        while byte < cutoff {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let Some(m) = re.find_at(&text, byte) else { break };
            if m.start() >= cutoff {
                break;
            }
            pos += text[byte..m.start()].chars().count();
            if m.is_empty() {
                let Some(ch) = text[m.end()..].chars().next() else { break };
                byte = m.end() + ch.len_utf8();
                pos += 1;
                continue;
            }
            if count == MAX_MATCHES {
                emit(Batch { matches: batch, percent: 100, done: true, truncated: true });
                return;
            }
            next = pos + m.as_str().chars().count();
            batch.push((pos, next));
            pos = next;
            byte = m.end();
            count += 1;
            if count == 1 || count % 256 == 0 {
                report(pos, &mut batch, count == 1);
            }
        }
        base = limit;
        report(base.max(next), &mut batch, false);
    }
    emit(Batch { matches: batch, percent: 100, done: true, truncated: false });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_keep_unicode_words_and_overlapping_boundaries() {
        for (needle, word) in [("ёж", true), ("ёж\nяблоко", false), ("ааа", false)] {
            let text = format!("{}ЁЖ\nяблоко {}аёж ёж", " ".repeat(65535), "а".repeat(65540));
            let rope = Rope::from_str(&text);
            let re = pattern(needle, false, false, word).unwrap();
            let cancel = AtomicBool::new(false);
            let expected = find_all(&rope, &re, &cancel).unwrap();
            let mut found = Vec::new();
            scan(&rope, &re, Some(needle.chars().count()), &cancel, |b| found.extend(b.matches));
            assert_eq!(found, expected.matches);
        }
    }

    #[test]
    fn cancelled_scan_keeps_first_match_and_never_completes() {
        let rope = Rope::from_str(&"ёж ".repeat(120000));
        let re = pattern("ёж", false, false, false).unwrap();
        let cancel = AtomicBool::new(false);
        let mut results = Vec::new();
        scan(&rope, &re, Some(2), &cancel, |b| {
            assert!(!b.done);
            results.extend(b.matches);
            cancel.store(true, Ordering::Relaxed);
        });
        assert_eq!(results, [(0, 2)]);
    }
}
