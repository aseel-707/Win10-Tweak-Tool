//! Arabic text reshaping and Bidirectional layout reordering for egui.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{OnceLock, RwLock};

use ar_reshaper::ArabicReshaper;
use unicode_bidi::{BidiInfo, Level};

const MAX_SHAPE_CACHE_ENTRIES: usize = 2048;
const MAX_WRAPPED_CACHE_ENTRIES: usize = 1024;

/// Dual-representation text pairing visually shaped/reordered glyphs for `egui`
/// painting with logical Unicode text for AccessKit screen readers and clipboard actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalizedText {
    /// Visually shaped and BiDi-reordered string for painting in `egui`.
    pub visual: String,
    /// Original unshaped logical Unicode string for AccessKit and clipboard copy.
    pub logical: String,
}

impl LocalizedText {
    /// Creates a `LocalizedText` from explicit visual and logical strings.
    pub fn new(visual: impl Into<String>, logical: impl Into<String>) -> Self {
        Self {
            visual: visual.into(),
            logical: logical.into(),
        }
    }

    /// Creates a `LocalizedText` whose visual and logical strings are identical (e.g. English/ASCII).
    pub fn plain(text: impl Into<String>) -> Self {
        let logical = text.into();
        Self {
            visual: logical.clone(),
            logical,
        }
    }

    /// Shapes Arabic text for visual display using `SHAPE_CACHE` while preserving logical Unicode.
    pub fn shaped(text: impl Into<String>) -> Self {
        let logical = text.into();
        let visual = shape_arabic(&logical);
        Self { visual, logical }
    }

    /// Wraps and shapes Arabic text using `WRAPPED_SHAPE_CACHE` while preserving logical Unicode.
    pub fn shaped_wrapped(text: impl Into<String>, max_chars_per_line: usize) -> Self {
        let logical = text.into();
        let visual = shape_arabic_wrapped(&logical, max_chars_per_line);
        Self { visual, logical }
    }

    /// Returns the visually shaped string for `egui` rendering.
    pub fn visual(&self) -> &str {
        &self.visual
    }

    /// Returns the unshaped logical Unicode string for AccessKit and clipboard actions.
    pub fn logical(&self) -> &str {
        &self.logical
    }
}

trait WrappedKeyRef {
    fn text(&self) -> &str;
    fn max_chars(&self) -> usize;
}

impl PartialEq for dyn WrappedKeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.max_chars() == other.max_chars() && self.text() == other.text()
    }
}

impl Eq for dyn WrappedKeyRef + '_ {}

impl Hash for dyn WrappedKeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.text().hash(state);
        self.max_chars().hash(state);
    }
}

#[derive(Eq)]
struct WrappedCacheKey(String, usize);

impl PartialEq for WrappedCacheKey {
    fn eq(&self, other: &Self) -> bool {
        self.1 == other.1 && self.0 == other.0
    }
}

impl Hash for WrappedCacheKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.as_str().hash(state);
        self.1.hash(state);
    }
}

impl WrappedKeyRef for WrappedCacheKey {
    fn text(&self) -> &str {
        &self.0
    }
    fn max_chars(&self) -> usize {
        self.1
    }
}

struct WrappedKeyLookup<'a>(&'a str, usize);

impl WrappedKeyRef for WrappedKeyLookup<'_> {
    fn text(&self) -> &str {
        self.0
    }
    fn max_chars(&self) -> usize {
        self.1
    }
}

impl<'a> Borrow<dyn WrappedKeyRef + 'a> for WrappedCacheKey {
    fn borrow(&self) -> &(dyn WrappedKeyRef + 'a) {
        self
    }
}

static RESHAPER: OnceLock<ArabicReshaper> = OnceLock::new();
static SHAPE_CACHE: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();
static WRAPPED_SHAPE_CACHE: OnceLock<RwLock<HashMap<WrappedCacheKey, String>>> = OnceLock::new();

fn get_reshaper() -> &'static ArabicReshaper {
    RESHAPER.get_or_init(ArabicReshaper::default)
}

fn get_cache() -> &'static RwLock<HashMap<String, String>> {
    SHAPE_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn get_wrapped_cache() -> &'static RwLock<HashMap<WrappedCacheKey, String>> {
    WRAPPED_SHAPE_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn mirror_bidi_char(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        '‹' => '›',
        '›' => '‹',
        _ => c,
    }
}

fn is_combining_or_modifier(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036F}'
            | '\u{0610}'..='\u{061A}'
            | '\u{064B}'..='\u{065F}'
            | '\u{0670}'
            | '\u{06D6}'..='\u{06ED}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{200D}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FE20}'..='\u{FE2F}'
            | '\u{1F3FB}'..='\u{1F3FF}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

fn split_clusters(s: &str) -> Vec<&str> {
    let mut clusters = Vec::new();
    let mut start = 0usize;
    let mut prev_was_zwj = false;

    for (idx, ch) in s.char_indices() {
        if idx == 0 {
            prev_was_zwj = ch == '\u{200D}';
            continue;
        }
        if prev_was_zwj || is_combining_or_modifier(ch) {
            prev_was_zwj = ch == '\u{200D}';
        } else {
            clusters.push(&s[start..idx]);
            start = idx;
            prev_was_zwj = false;
        }
    }
    if start < s.len() {
        clusters.push(&s[start..]);
    }
    clusters
}

fn shape_arabic_core(text: &str, reshaper: &ArabicReshaper) -> String {
    let mut out = String::with_capacity(text.len());
    for (idx, raw_line) in text.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() || !reshaper.need_reshape(line) {
            out.push_str(line);
            continue;
        }
        let reshaped = reshaper.reshape(line);
        let bidi_info = BidiInfo::new(&reshaped, Some(Level::rtl()));
        if let Some(para) = bidi_info.paragraphs.first() {
            let r = para.range.clone();
            if r.is_empty() {
                out.push_str(&reshaped);
                continue;
            }
            let (levels, runs) = bidi_info.visual_runs(para, r);
            for run in runs {
                let slice = &reshaped[run.clone()];
                if levels[run.start].is_rtl() {
                    for cluster in split_clusters(slice).into_iter().rev() {
                        let mut chars = cluster.chars();
                        if let (Some(first), None) = (chars.next(), chars.next()) {
                            out.push(mirror_bidi_char(first));
                        } else {
                            out.push_str(cluster);
                        }
                    }
                } else {
                    out.push_str(slice);
                }
            }
        } else {
            out.push_str(&reshaped);
        }
    }
    out
}

/// Shapes Arabic text by connecting cursive letters and reordering for visual RTL display
/// within LTR rendering engines like `egui`.
///
/// Implements UAX #9 Rule L2 (visual runs), Rule L3 (preserving combining marks and emoji
/// variation selectors attached to their base codepoint), and Rule L4 (mirroring brackets
/// in RTL runs). Uses a singleton `ArabicReshaper` and bounded thread-safe memoization cache.
pub fn shape_arabic(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    if text.is_ascii() {
        return text.to_string();
    }

    let cache = get_cache();
    let cached = match cache.read() {
        Ok(guard) => guard.get(text).cloned(),
        Err(poisoned) => poisoned.into_inner().get(text).cloned(),
    };

    if let Some(res) = cached {
        return res;
    }

    let reshaper = get_reshaper();
    if !reshaper.need_reshape(text) {
        return text.to_string();
    }

    let shaped = shape_arabic_core(text, reshaper);

    let mut guard = cache.write().unwrap_or_else(|p| p.into_inner());
    if !guard.contains_key(text) && guard.len() >= MAX_SHAPE_CACHE_ENTRIES {
        guard.clear();
    }
    guard.insert(text.to_string(), shaped.clone());

    shaped
}

fn split_preserving_parens(line: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut start: Option<usize> = None;
    let mut paren_depth: usize = 0;

    for (idx, ch) in line.char_indices() {
        if ch == '(' {
            if start.is_none() {
                start = Some(idx);
            }
            paren_depth += 1;
        } else if ch == ')' {
            if start.is_none() {
                start = Some(idx);
            }
            paren_depth = paren_depth.saturating_sub(1);
        } else if ch.is_whitespace() && paren_depth == 0 {
            if let Some(s) = start.take() {
                tokens.push(&line[s..idx]);
            }
        } else if start.is_none() {
            start = Some(idx);
        }
    }
    if let Some(s) = start {
        tokens.push(&line[s..]);
    }
    tokens
}

/// Wraps raw Arabic text at word boundaries *before* shaping and BiDi reordering,
/// ensuring multi-line Arabic paragraphs read top-to-bottom without line-order inversion.
/// Pure Latin/ASCII text is returned unchanged so `egui` can wrap it natively.
pub fn shape_arabic_wrapped(text: &str, max_chars_per_line: usize) -> String {
    if text.is_empty() {
        return String::new();
    }
    if text.is_ascii() {
        return text.to_string();
    }

    let reshaper = get_reshaper();
    if !reshaper.need_reshape(text) {
        return text.to_string();
    }

    let max_chars = max_chars_per_line.max(20);
    let lookup = WrappedKeyLookup(text, max_chars);
    let key_ref: &dyn WrappedKeyRef = &lookup;

    let cache = get_wrapped_cache();
    let cached = match cache.read() {
        Ok(guard) => guard.get(key_ref).cloned(),
        Err(poisoned) => poisoned.into_inner().get(key_ref).cloned(),
    };
    if let Some(res) = cached {
        return res;
    }

    let mut wrapped_buf = String::with_capacity(text.len() + 16);
    let mut has_lines = false;
    let mut current = String::new();

    for raw_line in text.lines() {
        if raw_line.chars().count() <= max_chars {
            if has_lines {
                wrapped_buf.push('\n');
            }
            wrapped_buf.push_str(raw_line);
            has_lines = true;
            continue;
        }

        current.clear();
        let mut current_len = 0usize;

        for tok in split_preserving_parens(raw_line) {
            let tok_len = tok.chars().count();
            if tok_len > max_chars && tok.contains(char::is_whitespace) {
                for sub in tok.split_whitespace() {
                    let sub_len = sub.chars().count();
                    if current.is_empty() {
                        current.push_str(sub);
                        current_len = sub_len;
                    } else if current_len + 1 + sub_len <= max_chars {
                        current.push(' ');
                        current.push_str(sub);
                        current_len += 1 + sub_len;
                    } else {
                        if has_lines {
                            wrapped_buf.push('\n');
                        }
                        wrapped_buf.push_str(&current);
                        has_lines = true;
                        current.clear();
                        current.push_str(sub);
                        current_len = sub_len;
                    }
                }
            } else if current.is_empty() {
                current.push_str(tok);
                current_len = tok_len;
            } else if current_len + 1 + tok_len <= max_chars {
                current.push(' ');
                current.push_str(tok);
                current_len += 1 + tok_len;
            } else {
                if has_lines {
                    wrapped_buf.push('\n');
                }
                wrapped_buf.push_str(&current);
                has_lines = true;
                current.clear();
                current.push_str(tok);
                current_len = tok_len;
            }
        }
        if !current.is_empty() {
            if has_lines {
                wrapped_buf.push('\n');
            }
            wrapped_buf.push_str(&current);
            has_lines = true;
        }
    }

    let shaped = shape_arabic_core(&wrapped_buf, reshaper);

    let mut guard = cache.write().unwrap_or_else(|p| p.into_inner());
    if !guard.contains_key(key_ref) && guard.len() >= MAX_WRAPPED_CACHE_ENTRIES {
        guard.clear();
    }
    guard.insert(WrappedCacheKey(text.to_string(), max_chars), shaped.clone());

    shaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shape_arabic_empty_and_ascii() {
        assert_eq!(shape_arabic(""), "");
        assert_eq!(shape_arabic("Hello World 123"), "Hello World 123");
    }

    #[test]
    fn test_shape_arabic_mixed_text() {
        let input = "تطبيق التعديلات المختارة";
        let output = shape_arabic(input);
        assert_ne!(input, output);
        assert!(!output.is_empty());
    }

    #[test]
    fn test_shape_arabic_multiline() {
        let input = "السطر الأول\nالسطر الثاني\nEnglish 123";
        let output = shape_arabic(input);
        let lines: Vec<&str> = output.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[2], "English 123");
    }

    #[test]
    fn test_shape_arabic_cache_hit_and_consistency() {
        let input = "تسريع الأداء وتثبيت التردد";
        let res1 = shape_arabic(input);
        let res2 = shape_arabic(input);
        assert_eq!(res1, res2);

        // Verify it was stored in the memoization cache
        let cache = get_cache();
        let guard = cache.read().unwrap();
        assert_eq!(guard.get(input), Some(&res1));
    }

    #[test]
    fn test_double_shaping_mixed_corrupts_while_single_shaping_is_clean() {
        let raw = "تم إنشاء نقطة استعادة ويندوز بنجاح.";
        let once = shape_arabic(raw);
        assert!(once.chars().any(|c| ('\u{FE70}'..='\u{FEFF}').contains(&c)));

        // If an already-shaped Presentation Forms string is later combined with unshaped Arabic,
        // `need_reshape` becomes true and a second `BidiInfo` pass flips the already-reversed part.
        let mixed_double = format!("{} خطأ", once);
        let corrupted = shape_arabic(&mixed_double);
        assert!(
            !corrupted.contains(&once),
            "Second BiDi pass reverses already-shaped segment"
        );
    }

    #[test]
    fn test_shape_arabic_wrapped_preserves_line_order_and_parens() {
        let raw = "وضع الاختبار مفعّل (Testsigning). جميع برامج مكافحة الغش (EAC, Vanguard, BattlEye) تمنع تشغيل اللعبة فوراً.";
        let wrapped = shape_arabic_wrapped(raw, 55);
        let lines: Vec<&str> = wrapped.lines().collect();
        assert!(lines.len() >= 2);
        // Line 1 must contain shaped form of "(Testsigning)" while line 2 contains "(EAC, Vanguard, BattlEye)"
        assert!(lines[0].contains("Testsigning"));
        assert!(lines.iter().any(|l| l.contains("EAC, Vanguard, BattlEye")));

        // ASCII-only text passes through unchanged
        let en = "System is 100% compliant with all anti-cheat engines.";
        assert_eq!(shape_arabic_wrapped(en, 20), en);
    }

    #[test]
    fn test_bidi_rule_l4_mirroring_and_l3_clusters() {
        // 1. RTL parentheses and square brackets must not invert visually
        let ar_parens = shape_arabic("حظر البرامج (غير الموثوقة)");
        assert!(ar_parens.find('(').unwrap() < ar_parens.find(')').unwrap());

        let mixed_title = shape_arabic("🚀 أداة تحسين ويندوز 10 و 11 (نسخة Rust الأصلية)");
        assert!(mixed_title.find('(').unwrap() < mixed_title.find(')').unwrap());

        let badge = shape_arabic("[PASS - آمن للعب]");
        assert!(badge.find('[').unwrap() < badge.find(']').unwrap());

        // 2. Emoji variation selector (U+FE0F) must remain AFTER its base emoji (Rule L3)
        let warn_ar = shape_arabic("⚠️ قراءة فقط");
        assert!(
            warn_ar.contains("\u{26A0}\u{FE0F}"),
            "Variation selector must stay attached after base emoji, got {:?}",
            warn_ar
        );
        assert!(
            !warn_ar.contains("\u{FE0F}\u{26A0}"),
            "Variation selector must not be reversed before base emoji"
        );

        let shield_ar = shape_arabic("🛡️ الأمان والخصوصية (5)");
        assert!(shield_ar.contains("\u{1F6E1}\u{FE0F}"));
        assert!(shield_ar.find('(').unwrap() < shield_ar.find(')').unwrap());

        // 3. Embedded LTR function call keeps LTR orientation and unmirrored parens
        let nested_ltr = shape_arabic("استدعاء foo(bar) هنا");
        assert!(nested_ltr.contains("foo(bar)"));

        // 4. Oversized parenthesized group in shape_arabic_wrapped still wraps below max_chars
        let long_parens = "اختبار (alpha beta gamma delta epsilon zeta eta theta) نهاية";
        let wrapped = shape_arabic_wrapped(long_parens, 25);
        assert!(wrapped.lines().count() >= 2);
    }

    #[test]
    fn test_ascii_fast_path_skips_shape_cache() {
        let unique_ascii = "ASCII_ONLY_TELEMETRY_TEST_9876543210";
        assert_eq!(shape_arabic(unique_ascii), unique_ascii);
        let guard = get_cache().read().unwrap();
        assert!(
            !guard.contains_key(unique_ascii),
            "Pure ASCII strings must bypass SHAPE_CACHE"
        );
    }

    #[test]
    fn test_shape_and_wrapped_caches_are_bounded() {
        for i in 0..(MAX_SHAPE_CACHE_ENTRIES + 64) {
            let s = format!("قراءة الذاكرة {}", i);
            let shaped = shape_arabic(&s);
            assert!(!shaped.is_empty());
        }
        let shape_len = get_cache().read().unwrap().len();
        assert!(
            shape_len <= MAX_SHAPE_CACHE_ENTRIES,
            "SHAPE_CACHE exceeded bound: {} > {}",
            shape_len,
            MAX_SHAPE_CACHE_ENTRIES
        );

        for i in 0..(MAX_WRAPPED_CACHE_ENTRIES + 32) {
            let s = format!(
                "وصف تجريبي طويل لبطاقة التحسين رقم {} لضمان عدم تسرب الذاكرة",
                i
            );
            let w1 = shape_arabic_wrapped(&s, 36);
            let w2 = shape_arabic_wrapped(&s, 36);
            assert_eq!(w1, w2);
        }
        let wrapped_len = get_wrapped_cache().read().unwrap().len();
        assert!(
            wrapped_len <= MAX_WRAPPED_CACHE_ENTRIES,
            "WRAPPED_SHAPE_CACHE exceeded bound: {} > {}",
            wrapped_len,
            MAX_WRAPPED_CACHE_ENTRIES
        );
    }

    #[test]
    fn test_localized_text_separates_visual_and_logical() {
        let raw = "تطبيق التعديلات المختارة";
        let localized = LocalizedText::shaped(raw);
        assert_eq!(localized.logical(), raw);
        assert_eq!(localized.visual(), shape_arabic(raw));
        assert!(localized
            .visual()
            .chars()
            .any(|c| ('\u{FE70}'..='\u{FEFF}').contains(&c)));
        assert!(!localized
            .logical()
            .chars()
            .any(|c| ('\u{FE70}'..='\u{FEFF}').contains(&c)));

        // Reuses SHAPE_CACHE
        let cache_guard = get_cache().read().unwrap();
        assert_eq!(cache_guard.get(raw), Some(&localized.visual));
        drop(cache_guard);

        // Wrapped constructor preserves logical Unicode and reuses WRAPPED_SHAPE_CACHE
        let long_raw =
            "وضع الاختبار مفعّل (Testsigning). جميع برامج مكافحة الغش (EAC, Vanguard) تمنع التشغيل.";
        let wrapped = LocalizedText::shaped_wrapped(long_raw, 40);
        assert_eq!(wrapped.logical(), long_raw);
        assert_eq!(wrapped.visual(), shape_arabic_wrapped(long_raw, 40));
        assert!(!wrapped
            .logical()
            .chars()
            .any(|c| ('\u{FE70}'..='\u{FEFF}').contains(&c)));

        // Plain constructor leaves visual and logical identical
        let en = LocalizedText::plain("Apply Selected");
        assert_eq!(en.visual(), "Apply Selected");
        assert_eq!(en.logical(), "Apply Selected");
    }
}
