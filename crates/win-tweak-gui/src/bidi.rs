//! Arabic text reshaping and Bidirectional layout reordering for egui.

use std::borrow::Borrow;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock, RwLock};

use ar_reshaper::ArabicReshaper;
use eframe::egui;
use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};

const MAX_SHAPE_CACHE_ENTRIES: usize = 2048;
const MAX_WRAPPED_CACHE_ENTRIES: usize = 1024;
const MAX_FONT_WRAPPED_CACHE_ENTRIES: usize = 1024;
const MIN_WRAP_WIDTH_PX: f32 = 48.0;
const WRAP_WIDTH_BUCKET_PX: f32 = 4.0;

#[derive(Clone, Debug)]
enum TextRepr {
    Shared(Arc<str>),
    Owned(String),
}

impl TextRepr {
    #[inline]
    fn as_str(&self) -> &str {
        match self {
            TextRepr::Shared(s) => s,
            TextRepr::Owned(s) => s,
        }
    }
}

/// Dual-representation text pairing visually shaped/reordered glyphs for `egui`
/// painting with logical Unicode text for AccessKit screen readers and clipboard actions.
#[derive(Clone, Debug)]
pub struct LocalizedText {
    /// Visually shaped and BiDi-reordered string for painting in `egui`.
    /// `None` means `logical` is already suitable for visual rendering (e.g. plain/ASCII text),
    /// avoiding a second heap allocation.
    visual: Option<TextRepr>,
    /// Original unshaped logical Unicode string for AccessKit and clipboard copy.
    logical: TextRepr,
}

impl PartialEq for LocalizedText {
    fn eq(&self, other: &Self) -> bool {
        self.visual() == other.visual() && self.logical() == other.logical()
    }
}

impl Eq for LocalizedText {}

impl LocalizedText {
    /// Creates a `LocalizedText` from explicit visual and logical strings.
    pub fn new(visual: impl Into<String>, logical: impl Into<String>) -> Self {
        Self {
            visual: Some(TextRepr::Owned(visual.into())),
            logical: TextRepr::Owned(logical.into()),
        }
    }

    /// Creates a `LocalizedText` whose visual and logical strings are identical (e.g. English/ASCII),
    /// storing a single buffer without cloning.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            visual: None,
            logical: TextRepr::Owned(text.into()),
        }
    }

    /// Shapes Arabic text for visual display using `SHAPE_CACHE` while preserving logical Unicode.
    /// Cache hits reuse shared `Arc<str>` handles with zero heap allocations.
    pub fn shaped(text: impl AsRef<str>) -> Self {
        let s = text.as_ref();
        if let Some((logical, visual)) = shape_arabic_cached_pair(s) {
            Self {
                visual: Some(TextRepr::Shared(visual)),
                logical: TextRepr::Shared(logical),
            }
        } else {
            Self {
                visual: None,
                logical: TextRepr::Owned(s.to_owned()),
            }
        }
    }

    /// Wraps and shapes Arabic text using `WRAPPED_SHAPE_CACHE` while preserving logical Unicode.
    /// Cache hits reuse shared `Arc<str>` handles with zero heap allocations.
    pub fn shaped_wrapped(text: impl AsRef<str>, max_chars_per_line: usize) -> Self {
        let s = text.as_ref();
        if let Some((logical, visual)) = shape_arabic_wrapped_cached_pair(s, max_chars_per_line) {
            Self {
                visual: Some(TextRepr::Shared(visual)),
                logical: TextRepr::Shared(logical),
            }
        } else {
            Self {
                visual: None,
                logical: TextRepr::Owned(s.to_owned()),
            }
        }
    }

    /// Returns the visually shaped string for `egui` rendering.
    #[inline]
    pub fn visual(&self) -> &str {
        match &self.visual {
            Some(v) => v.as_str(),
            None => self.logical.as_str(),
        }
    }

    /// Returns the unshaped logical Unicode string for AccessKit and clipboard actions.
    #[inline]
    pub fn logical(&self) -> &str {
        self.logical.as_str()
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

#[derive(Clone, Eq)]
struct WrappedCacheKey(Arc<str>, usize);

impl PartialEq for WrappedCacheKey {
    fn eq(&self, other: &Self) -> bool {
        self.1 == other.1 && self.0 == other.0
    }
}

impl Hash for WrappedCacheKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.as_ref().hash(state);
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

struct BoundedCache<K> {
    map: HashMap<K, Arc<str>>,
    order: VecDeque<K>,
    max_entries: usize,
}

impl<K: Eq + Hash + Clone> BoundedCache<K> {
    fn new(max_entries: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            max_entries,
        }
    }

    fn get_key_value<Q>(&self, key: &Q) -> Option<(&K, &Arc<str>)>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.map.get_key_value(key)
    }

    fn insert(&mut self, key: K, value: Arc<str>) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = value;
            return;
        }
        while self.map.len() >= self.max_entries {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.map.insert(key, value);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.map.len()
    }

    #[cfg(test)]
    fn get<Q>(&self, key: &Q) -> Option<&Arc<str>>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.map.get(key)
    }

    #[cfg(test)]
    fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.map.contains_key(key)
    }
}

static RESHAPER: OnceLock<ArabicReshaper> = OnceLock::new();
static SHAPE_CACHE: OnceLock<RwLock<BoundedCache<Arc<str>>>> = OnceLock::new();
static WRAPPED_SHAPE_CACHE: OnceLock<RwLock<BoundedCache<WrappedCacheKey>>> = OnceLock::new();
static FONT_WRAPPED_SHAPE_CACHE: OnceLock<RwLock<HashMap<FontWrappedCacheKey, String>>> =
    OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct FontMetricsKey {
    width_bucket: u32,
    font_size_tenths: u32,
    font_family_hash: u64,
    pixels_per_point_hundredths: u32,
}

trait FontWrappedKeyRef {
    fn text(&self) -> &str;
    fn metrics(&self) -> FontMetricsKey;
}

impl PartialEq for dyn FontWrappedKeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.metrics() == other.metrics() && self.text() == other.text()
    }
}

impl Eq for dyn FontWrappedKeyRef + '_ {}

impl Hash for dyn FontWrappedKeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.text().hash(state);
        self.metrics().hash(state);
    }
}

#[derive(Eq)]
struct FontWrappedCacheKey {
    text: String,
    metrics: FontMetricsKey,
}

impl PartialEq for FontWrappedCacheKey {
    fn eq(&self, other: &Self) -> bool {
        self.metrics == other.metrics && self.text == other.text
    }
}

impl Hash for FontWrappedCacheKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.text.as_str().hash(state);
        self.metrics.hash(state);
    }
}

impl FontWrappedKeyRef for FontWrappedCacheKey {
    fn text(&self) -> &str {
        &self.text
    }
    fn metrics(&self) -> FontMetricsKey {
        self.metrics
    }
}

struct FontWrappedKeyLookup<'a> {
    text: &'a str,
    metrics: FontMetricsKey,
}

impl FontWrappedKeyRef for FontWrappedKeyLookup<'_> {
    fn text(&self) -> &str {
        self.text
    }
    fn metrics(&self) -> FontMetricsKey {
        self.metrics
    }
}

impl<'a> Borrow<dyn FontWrappedKeyRef + 'a> for FontWrappedCacheKey {
    fn borrow(&self) -> &(dyn FontWrappedKeyRef + 'a) {
        self
    }
}

fn get_reshaper() -> &'static ArabicReshaper {
    RESHAPER.get_or_init(ArabicReshaper::default)
}

fn get_cache() -> &'static RwLock<BoundedCache<Arc<str>>> {
    SHAPE_CACHE.get_or_init(|| RwLock::new(BoundedCache::new(MAX_SHAPE_CACHE_ENTRIES)))
}

fn get_wrapped_cache() -> &'static RwLock<BoundedCache<WrappedCacheKey>> {
    WRAPPED_SHAPE_CACHE.get_or_init(|| RwLock::new(BoundedCache::new(MAX_WRAPPED_CACHE_ENTRIES)))
}

fn get_font_wrapped_cache() -> &'static RwLock<HashMap<FontWrappedCacheKey, String>> {
    FONT_WRAPPED_SHAPE_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Returns `true` when `text` contains Arabic characters requiring cursive shaping and BiDi
/// reordering. Pure ASCII and empty strings take a zero-allocation fast path returning `false`.
pub fn needs_arabic_shaping(text: &str) -> bool {
    if text.is_empty() || text.is_ascii() {
        return false;
    }
    get_reshaper().need_reshape(text)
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

fn shape_arabic_cached_pair(text: &str) -> Option<(Arc<str>, Arc<str>)> {
    shape_arabic_cached_pair_with(get_cache(), text)
}

fn shape_arabic_cached_pair_with(
    cache: &RwLock<BoundedCache<Arc<str>>>,
    text: &str,
) -> Option<(Arc<str>, Arc<str>)> {
    if text.is_empty() || text.is_ascii() {
        return None;
    }

    let cached = {
        let guard = cache.read().unwrap_or_else(|p| p.into_inner());
        guard
            .get_key_value(text)
            .map(|(k, v)| (Arc::clone(k), Arc::clone(v)))
    };

    if let Some(pair) = cached {
        return Some(pair);
    }

    let reshaper = get_reshaper();
    if !reshaper.need_reshape(text) {
        return None;
    }

    let shaped: Arc<str> = Arc::from(shape_arabic_core(text, reshaper));
    let logical: Arc<str> = Arc::from(text);

    let mut guard = cache.write().unwrap_or_else(|p| p.into_inner());
    guard.insert(Arc::clone(&logical), Arc::clone(&shaped));

    Some((logical, shaped))
}

/// Shapes Arabic text and returns a shared `Arc<str>` handle, reusing cached buffers on hits.
pub fn shape_arabic_shared(text: &str) -> Arc<str> {
    match shape_arabic_cached_pair(text) {
        Some((_, visual)) => visual,
        None => Arc::from(text),
    }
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
    match shape_arabic_cached_pair(text) {
        Some((_, visual)) => visual.as_ref().to_owned(),
        None => text.to_owned(),
    }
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

fn shape_arabic_wrapped_cached_pair(
    text: &str,
    max_chars_per_line: usize,
) -> Option<(Arc<str>, Arc<str>)> {
    shape_arabic_wrapped_cached_pair_with(get_wrapped_cache(), text, max_chars_per_line)
}

fn shape_arabic_wrapped_cached_pair_with(
    cache: &RwLock<BoundedCache<WrappedCacheKey>>,
    text: &str,
    max_chars_per_line: usize,
) -> Option<(Arc<str>, Arc<str>)> {
    if text.is_empty() || text.is_ascii() {
        return None;
    }

    let max_chars = max_chars_per_line.max(20);
    let lookup = WrappedKeyLookup(text, max_chars);
    let key_ref: &dyn WrappedKeyRef = &lookup;

    // Check WRAPPED_SHAPE_CACHE before running reshape detection so hot cache hits
    // skip scanning the string in `need_reshape`.
    let cached = {
        let guard = cache.read().unwrap_or_else(|p| p.into_inner());
        guard
            .get_key_value(key_ref)
            .map(|(k, v)| (Arc::clone(&k.0), Arc::clone(v)))
    };
    if let Some(pair) = cached {
        return Some(pair);
    }

    let reshaper = get_reshaper();
    if !reshaper.need_reshape(text) {
        return None;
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

    let shaped: Arc<str> = Arc::from(shape_arabic_core(&wrapped_buf, reshaper));
    let logical: Arc<str> = Arc::from(text);

    let mut guard = cache.write().unwrap_or_else(|p| p.into_inner());
    guard.insert(
        WrappedCacheKey(Arc::clone(&logical), max_chars),
        Arc::clone(&shaped),
    );

    Some((logical, shaped))
}

/// Wraps and shapes Arabic text, returning a shared `Arc<str>` handle on cache hits.
pub fn shape_arabic_wrapped_shared(text: &str, max_chars_per_line: usize) -> Arc<str> {
    match shape_arabic_wrapped_cached_pair(text, max_chars_per_line) {
        Some((_, visual)) => visual,
        None => Arc::from(text),
    }
}

/// Wraps raw Arabic text at word boundaries *before* shaping and BiDi reordering,
/// ensuring multi-line Arabic paragraphs read top-to-bottom without line-order inversion.
/// Pure Latin/ASCII text is returned unchanged so `egui` can wrap it natively.
pub fn shape_arabic_wrapped(text: &str, max_chars_per_line: usize) -> String {
    if text.is_empty() {
        return String::new();
    }
    match shape_arabic_wrapped_cached_pair(text, max_chars_per_line) {
        Some((_, visual)) => visual.as_ref().to_owned(),
        None => text.to_owned(),
    }
}

fn hash_font_family(family: &egui::FontFamily) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    family.hash(&mut hasher);
    hasher.finish()
}

fn measure_shaped_line_width(
    fonts: &egui::text::Fonts,
    font_id: &egui::FontId,
    logical_line: &str,
    reshaper: &ArabicReshaper,
) -> f32 {
    if logical_line.is_empty() {
        return 0.0;
    }
    let measured_text = if !logical_line.is_ascii() && reshaper.need_reshape(logical_line) {
        reshaper.reshape(logical_line)
    } else {
        logical_line.to_owned()
    };
    fonts
        .layout_no_wrap(measured_text, font_id.clone(), egui::Color32::WHITE)
        .size()
        .x
}

fn push_wrapped_line(buf: &mut String, has_lines: &mut bool, line: &str) {
    if *has_lines {
        buf.push('\n');
    }
    buf.push_str(line);
    *has_lines = true;
}

fn split_oversized_token(
    token: &str,
    mut fits: impl FnMut(&str) -> bool,
    mut emit: impl FnMut(&str),
) -> &str {
    use unicode_segmentation::UnicodeSegmentation as _;

    let mut start = 0;
    let mut previous_end = 0;
    for (end, _) in token
        .grapheme_indices(true)
        .skip(1)
        .chain(std::iter::once((token.len(), "")))
    {
        if previous_end > start && !fits(&token[start..end]) {
            emit(&token[start..previous_end]);
            start = previous_end;
        }
        previous_end = end;
    }
    &token[start..]
}

/// Wraps raw logical Arabic text at word boundaries using actual `egui::Fonts` glyph
/// measurements for `font_id` and `max_width_px`, then runs `shape_arabic_core` once on the
/// pre-wrapped logical lines.
///
/// - Parenthesized groups and mixed Arabic-English tokens stay intact when they fit on one line,
///   falling back to whitespace or grapheme boundaries when needed.
/// - Pure Latin/ASCII or non-Arabic text is returned unchanged so `egui` wraps it natively.
/// - Non-finite, zero, or very narrow widths are clamped to `MIN_WRAP_WIDTH_PX` to avoid panics
///   or infinite loops.
/// - Results are memoized in a strictly bounded cache keyed by logical text, quantized pixel
///   width bucket, and font metrics.
pub fn shape_arabic_wrapped_for_fonts(
    text: &str,
    fonts: &egui::text::Fonts,
    font_id: &egui::FontId,
    max_width_px: f32,
) -> String {
    if text.is_empty() || text.is_ascii() {
        return text.to_string();
    }

    let reshaper = get_reshaper();
    if !reshaper.need_reshape(text) {
        return text.to_string();
    }

    if max_width_px.is_infinite() && max_width_px.is_sign_positive() {
        return shape_arabic(text);
    }

    let safe_width = if max_width_px.is_finite() {
        max_width_px.max(MIN_WRAP_WIDTH_PX)
    } else {
        MIN_WRAP_WIDTH_PX
    };
    let width_bucket =
        ((safe_width - 1.0).max(MIN_WRAP_WIDTH_PX) / WRAP_WIDTH_BUCKET_PX).floor() as u32;
    let effective_width = (width_bucket as f32 * WRAP_WIDTH_BUCKET_PX).max(MIN_WRAP_WIDTH_PX);

    let metrics = FontMetricsKey {
        width_bucket,
        font_size_tenths: (font_id.size.max(1.0) * 10.0).round() as u32,
        font_family_hash: hash_font_family(&font_id.family),
        pixels_per_point_hundredths: (fonts.pixels_per_point().max(0.5) * 100.0).round() as u32,
    };

    let lookup = FontWrappedKeyLookup { text, metrics };
    let key_ref: &dyn FontWrappedKeyRef = &lookup;

    let cache = get_font_wrapped_cache();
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
    let mut candidate = String::new();

    for raw_line in text.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty()
            || measure_shaped_line_width(fonts, font_id, line, reshaper) <= effective_width
        {
            push_wrapped_line(&mut wrapped_buf, &mut has_lines, line);
            continue;
        }

        current.clear();

        for group in split_preserving_parens(line) {
            let split_group = group.contains(char::is_whitespace)
                && measure_shaped_line_width(fonts, font_id, group, reshaper) > effective_width;
            let words = std::iter::once(group)
                .filter(|_| !split_group)
                .chain(group.split_whitespace().filter(|_| split_group));
            for word in words {
                if measure_shaped_line_width(fonts, font_id, word, reshaper) > effective_width {
                    if !current.is_empty() {
                        push_wrapped_line(&mut wrapped_buf, &mut has_lines, &current);
                        current.clear();
                    }
                    let tail = split_oversized_token(
                        word,
                        |part| {
                            measure_shaped_line_width(fonts, font_id, part, reshaper)
                                <= effective_width
                        },
                        |part| push_wrapped_line(&mut wrapped_buf, &mut has_lines, part),
                    );
                    current.push_str(tail);
                    continue;
                }
                if current.is_empty() {
                    current.push_str(word);
                } else {
                    candidate.clear();
                    candidate.push_str(&current);
                    candidate.push(' ');
                    candidate.push_str(word);
                    if measure_shaped_line_width(fonts, font_id, &candidate, reshaper)
                        <= effective_width
                    {
                        current.push(' ');
                        current.push_str(word);
                    } else {
                        push_wrapped_line(&mut wrapped_buf, &mut has_lines, &current);
                        current.clear();
                        current.push_str(word);
                    }
                }
            }
        }

        if !current.is_empty() {
            push_wrapped_line(&mut wrapped_buf, &mut has_lines, &current);
        }
    }

    // Run single-pass shaping and BiDi reordering once on the pre-wrapped logical lines.
    let shaped = shape_arabic_core(&wrapped_buf, reshaper);

    let mut guard = cache.write().unwrap_or_else(|p| p.into_inner());
    if !guard.contains_key(key_ref) && guard.len() >= MAX_FONT_WRAPPED_CACHE_ENTRIES {
        guard.clear();
    }
    guard.insert(
        FontWrappedCacheKey {
            text: text.to_string(),
            metrics,
        },
        shaped.clone(),
    );

    shaped
}

/// Normalizes Arabic and Latin text for case-insensitive, diacritic-insensitive search matching.
///
/// - Trims leading and trailing whitespace
/// - Strips Arabic diacritics (tashkeel / Quranic marks) and tatweel (U+0640)
/// - Folds Alef variants (`آ`, `أ`, `إ`, `ٱ`) to plain Alef (`ا`)
/// - Folds Ta Marbuta (`ة`) to Ha (`ه`)
/// - Folds Alif Maqsura (`ى`) to Ya (`ي`)
/// - Lowercases Latin and other Unicode characters
pub fn normalize_search_text(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        match ch {
            // Arabic diacritics (tashkeel), superscript alef, Quranic marks, and tatweel
            '\u{0610}'..='\u{061A}'
            | '\u{0640}'
            | '\u{064B}'..='\u{065F}'
            | '\u{0670}'
            | '\u{06D6}'..='\u{06ED}' => continue,
            // Fold Alef variants to plain Alef
            '\u{0622}' | '\u{0623}' | '\u{0625}' | '\u{0671}' => out.push('\u{0627}'),
            // Fold Ta Marbuta to Ha
            '\u{0629}' => out.push('\u{0647}'),
            // Fold Alif Maqsura to Ya
            '\u{0649}' => out.push('\u{064A}'),
            // Fast path for ASCII letters
            'A'..='Z' => out.push(ch.to_ascii_lowercase()),
            other if other.is_ascii() => out.push(other),
            other => {
                for lc in other.to_lowercase() {
                    out.push(lc);
                }
            }
        }
    }
    out
}

/// Returns `true` when the first strong directional character (UAX #9 P2/P3) is RTL.
///
/// Skips neutral and weak characters such as spaces, digits, punctuation, and emoji
/// (e.g. `"🔍 ابحث..."` returns `true`, `"🔍 Search..."` returns `false`).
pub fn starts_with_rtl(text: &str) -> bool {
    for ch in text.chars() {
        match bidi_class(ch) {
            BidiClass::R | BidiClass::AL | BidiClass::RLE | BidiClass::RLO | BidiClass::RLI => {
                return true;
            }
            BidiClass::L | BidiClass::LRE | BidiClass::LRO | BidiClass::LRI => {
                return false;
            }
            _ => {}
        }
    }
    false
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
        assert_eq!(guard.get(input).map(|v| v.as_ref()), Some(res1.as_str()));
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
        assert_eq!(
            cache_guard.get(raw).map(|v| v.as_ref()),
            Some(localized.visual())
        );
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

        // Plain constructor leaves visual and logical identical with single buffer
        let en = LocalizedText::plain("Apply Selected");
        assert_eq!(en.visual(), "Apply Selected");
        assert_eq!(en.logical(), "Apply Selected");
        assert!(en.visual.is_none());
        assert_eq!(en, LocalizedText::new("Apply Selected", "Apply Selected"));
    }

    #[test]
    fn test_bidi_cache_returns_shared_handles_and_evicts_incrementally() {
        let ar = "اختبار مشاركة الذاكرة في التخزين المؤقت";
        let shape_cache = RwLock::new(BoundedCache::new(3));
        let (_, h1) = shape_arabic_cached_pair_with(&shape_cache, ar).unwrap();
        let (_, h2) = shape_arabic_cached_pair_with(&shape_cache, ar).unwrap();
        assert!(
            Arc::ptr_eq(&h1, &h2),
            "Repeated SHAPE_CACHE hits must share the same Arc<str> allocation"
        );

        let wrapped_ar = "نص عربي طويل لاختبار مشاركة الذاكرة المؤقتة عند الالتفاف المتكرر.";
        let wrap_cache = RwLock::new(BoundedCache::new(3));
        let (_, w1) = shape_arabic_wrapped_cached_pair_with(&wrap_cache, wrapped_ar, 32).unwrap();
        let (_, w2) = shape_arabic_wrapped_cached_pair_with(&wrap_cache, wrapped_ar, 32).unwrap();
        assert!(
            Arc::ptr_eq(&w1, &w2),
            "Repeated WRAPPED_SHAPE_CACHE hits must share the same Arc<str> allocation"
        );

        let (_, wider) =
            shape_arabic_wrapped_cached_pair_with(&wrap_cache, wrapped_ar, 60).unwrap();
        assert_eq!(wrap_cache.read().unwrap().len(), 2);
        assert!(!Arc::ptr_eq(&w1, &wider));

        // Verify BoundedCache evicts one oldest entry instead of wiping all entries
        let mut cache = BoundedCache::new(3);
        cache.insert(Arc::from("a"), Arc::from("A"));
        cache.insert(Arc::from("b"), Arc::from("B"));
        cache.insert(Arc::from("c"), Arc::from("C"));
        cache.insert(Arc::from("d"), Arc::from("D"));
        assert_eq!(cache.len(), 3);
        assert!(!cache.contains_key("a"));
        assert!(cache.contains_key("b"));
        assert!(cache.contains_key("c"));
        assert!(cache.contains_key("d"));
    }

    fn with_test_fonts<R>(pixels_per_point: f32, f: impl FnOnce(&egui::text::Fonts) -> R) -> R {
        let ctx = egui::Context::default();
        let mut raw_input = egui::RawInput::default();
        raw_input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(pixels_per_point);
        let mut f = Some(f);
        let mut result = None;
        let _ = ctx.run(raw_input, |ctx| {
            if let Some(cb) = f.take() {
                result = Some(ctx.fonts(cb));
            }
        });
        result.expect("font closure must run")
    }

    #[test]
    fn measured_wrapping_splits_oversized_arabic_words() {
        let raw = "تَجْرِبَة".repeat(24);
        let font_id = egui::FontId::proportional(14.0);
        with_test_fonts(1.0, |fonts| {
            let wrapped = shape_arabic_wrapped_for_fonts(&raw, fonts, &font_id, 120.0);
            assert!(wrapped.lines().count() > 1);
            for line in wrapped.lines() {
                let galley =
                    fonts.layout_no_wrap(line.to_owned(), font_id.clone(), egui::Color32::WHITE);
                assert!(galley.size().x <= 121.0);
            }
        });
    }

    #[test]
    fn oversized_words_split_only_between_graphemes() {
        use unicode_segmentation::UnicodeSegmentation as _;

        let mut emitted = Vec::new();
        let tail = split_oversized_token(
            "بَتُثِ",
            |part| part.graphemes(true).count() <= 1,
            |part| emitted.push(part.to_owned()),
        );
        assert_eq!(emitted, ["بَ", "تُ"]);
        assert_eq!(tail, "ثِ");
    }

    #[test]
    fn test_shape_arabic_wrapped_for_fonts_respects_width_and_reading_order() {
        let raw = "وضع الاختبار مفعّل (Testsigning). جميع برامج مكافحة الغش (EAC, Vanguard) تمنع تشغيل اللعبة فوراً.";
        let font_id = egui::FontId::proportional(14.0);

        with_test_fonts(1.0, |fonts| {
            let max_width = 240.0;
            let wrapped = shape_arabic_wrapped_for_fonts(raw, fonts, &font_id, max_width);
            let lines: Vec<&str> = wrapped.lines().collect();
            assert!(
                lines.len() >= 2,
                "Expected narrow pixel width to wrap into multiple lines, got {:?}",
                lines
            );

            // Top-to-bottom logical reading order: Testsigning appears before EAC, Vanguard
            let testsigning_line = lines
                .iter()
                .position(|l| l.contains("Testsigning"))
                .expect("Testsigning token must remain intact");
            let eac_line = lines
                .iter()
                .position(|l| l.contains("EAC, Vanguard"))
                .expect("Parenthesized (EAC, Vanguard) group must stay intact when it fits");
            assert!(
                testsigning_line <= eac_line,
                "Expected top-to-bottom logical order, got Testsigning on line {} and EAC on line {}",
                testsigning_line,
                eac_line
            );

            // Each wrapped line must fit within the requested pixel width
            for line in &lines {
                let width = fonts
                    .layout_no_wrap((*line).to_owned(), font_id.clone(), egui::Color32::WHITE)
                    .size()
                    .x;
                assert!(
                    width <= max_width + 1.0,
                    "Wrapped line {:?} width {:.1} exceeded max_width {:.1}",
                    line,
                    width,
                    max_width
                );
            }

            // Pure ASCII / English returns unchanged
            let en = "System is compliant with all anti-cheat engines.";
            assert_eq!(
                shape_arabic_wrapped_for_fonts(en, fonts, &font_id, 120.0),
                en
            );
        });
    }

    #[test]
    fn test_shape_arabic_wrapped_for_fonts_splits_oversized_parens_and_handles_narrow_widths() {
        let font_id = egui::FontId::proportional(14.0);
        with_test_fonts(1.0, |fonts| {
            // Oversized parenthesized group falls back to word splitting
            let long_parens = "اختبار (alpha beta gamma delta epsilon zeta eta theta) نهاية";
            let wrapped = shape_arabic_wrapped_for_fonts(long_parens, fonts, &font_id, 140.0);
            assert!(wrapped.lines().count() >= 2);

            // Zero, negative, NaN, and very narrow widths must not panic or loop infinitely
            let sample = "تحذير: بعض التعديلات تتطلب إعادة تشغيل ويندوز.";
            for width in [0.0, -50.0, f32::NAN, 1.0, 12.0, f32::INFINITY] {
                let out = shape_arabic_wrapped_for_fonts(sample, fonts, &font_id, width);
                assert!(!out.is_empty());
            }
        });
    }

    #[test]
    fn test_shape_arabic_wrapped_for_fonts_single_pass_no_double_shaping() {
        let font_id = egui::FontId::proportional(14.0);
        let raw =
            "إعادة التشغيل مطلوبة: تعديلات مطبّقة تحتاج إلى إعادة تشغيل ويندوز لتفعيلها بالكامل.";
        with_test_fonts(1.0, |fonts| {
            let wrapped = shape_arabic_wrapped_for_fonts(raw, fonts, &font_id, 200.0);
            assert!(wrapped.lines().count() >= 2);
            // Each produced visual line must already be shaped (contain Presentation Forms)
            // and must match shaping a single logical line once (no double-shaping corruption).
            let reshaper = get_reshaper();
            for line in wrapped.lines() {
                assert!(
                    line.chars().any(|c| ('\u{FE70}'..='\u{FEFF}').contains(&c)),
                    "Expected shaped Arabic glyphs on line {:?}",
                    line
                );
                // Re-running shape_arabic_core on an already-shaped Presentation Forms line
                // must be a no-op because `need_reshape` is false for Presentation Forms.
                assert_eq!(shape_arabic_core(line, reshaper), line);
            }
        });
    }

    #[test]
    fn test_font_wrapped_cache_is_bounded() {
        let font_id = egui::FontId::proportional(14.0);
        with_test_fonts(1.5, |fonts| {
            for i in 0..(MAX_FONT_WRAPPED_CACHE_ENTRIES + 48) {
                let s = format!(
                    "رسالة حالة تجريبية طويلة رقم {} للتحقق من سعة ذاكرة التخزين المؤقت",
                    i
                );
                let w1 = shape_arabic_wrapped_for_fonts(&s, fonts, &font_id, 220.0);
                let w2 = shape_arabic_wrapped_for_fonts(&s, fonts, &font_id, 220.0);
                assert_eq!(w1, w2);
            }
        });
        let len = get_font_wrapped_cache().read().unwrap().len();
        assert!(
            len <= MAX_FONT_WRAPPED_CACHE_ENTRIES,
            "FONT_WRAPPED_SHAPE_CACHE exceeded bound: {} > {}",
            len,
            MAX_FONT_WRAPPED_CACHE_ENTRIES
        );
    }

    #[test]
    fn test_normalize_search_text_arabic_and_latin() {
        // Diacritics (shadda, fathatan, damma) and tatweel stripped
        assert_eq!(normalize_search_text("يسرّع"), "يسرع");
        assert_eq!(normalize_search_text("تلقائياً"), "تلقائيا");
        assert_eq!(normalize_search_text("حالياً"), "حاليا");
        assert_eq!(normalize_search_text("المساعدة عن بُعد"), "المساعده عن بعد");
        assert_eq!(normalize_search_text("المسرّعة بالعتاد"), "المسرعه بالعتاد");
        assert_eq!(normalize_search_text("تـسـريـع"), "تسريع");

        // Alef variants folded to plain Alef
        assert_eq!(normalize_search_text("الألعاب"), "الالعاب");
        assert_eq!(
            normalize_search_text("إعدادات آمنة ٱلنظام"),
            "اعدادات امنه النظام"
        );

        // Ta Marbuta -> Ha, Alif Maqsura -> Ya
        assert_eq!(
            normalize_search_text("الخصوصية"),
            normalize_search_text("الخصوصيه")
        );
        assert_eq!(normalize_search_text("أعلى مستوى"), "اعلي مستوي");

        // Latin lowercasing and whitespace trimming
        assert_eq!(normalize_search_text("  Game Mode DNS  "), "game mode dns");
        assert_eq!(normalize_search_text("   "), "");
    }

    #[test]
    fn test_starts_with_rtl_detection() {
        assert!(starts_with_rtl("يسرع"));
        assert!(starts_with_rtl("🔍 ابحث في التعديلات..."));
        assert!(starts_with_rtl("  123 الألعاب"));
        assert!(!starts_with_rtl("🔍 Search tweaks..."));
        assert!(!starts_with_rtl("Game Mode الألعاب"));
        assert!(!starts_with_rtl(""));
        assert!(!starts_with_rtl("12345"));
    }
}
