// Local, private speech adaptation: extracts personal vocabulary from past
// dictations, learns word/phrase corrections from user edits, and builds a
// compact conditioning prompt for Whisper without any external service.
use std::collections::HashSet;

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "that", "this", "with", "from", "have", "were", "been", "they", "them",
    "their", "there", "where", "when", "what", "which", "while", "about", "would", "could",
    "should", "into", "just", "like", "know", "really", "think", "going", "want", "need", "make",
    "some", "more", "very", "much", "also", "then", "than", "here", "only", "well", "good",
    "yeah", "okay", "right", "still", "because", "before", "after", "other", "these", "those",
    "your", "you're", "don't", "can't", "won't", "it's", "that's", "there's", "i'm", "we're",
    "les", "des", "une", "que", "qui", "pour", "dans", "avec", "mais", "pas", "plus", "tout",
    "vous", "nous", "sont", "cette", "comme", "fait", "être", "avoir", "bien", "très", "aussi",
];

/// Extract distinctive personal terms (proper nouns, acronyms, camelCase/tech
/// words, hyphenated terms) from a completed transcript.
pub fn extract_terms(text: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = HashSet::new();
    for sentence in text.split(['.', '!', '?', '\n']) {
        let words: Vec<&str> = sentence.split_whitespace().collect();
        for (i, raw) in words.iter().enumerate() {
            let token = raw.trim_matches(|c: char| {
                !c.is_alphanumeric() && c != '\'' && c != '-' && c != '_' && c != '+' && c != '#'
            });
            if token.len() < 2 || token.len() > 40 {
                continue;
            }
            if token.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let lower = token.to_lowercase();
            if STOPWORDS.contains(&lower.as_str()) {
                continue;
            }
            let has_inner_upper = token.chars().skip(1).any(char::is_uppercase);
            let is_acronym = token.len() >= 2
                && token.len() <= 8
                && token.chars().all(|c| !c.is_lowercase())
                && token.chars().any(char::is_alphabetic);
            let is_mid_sentence_cap = i > 0
                && token.chars().next().is_some_and(char::is_uppercase)
                && token.chars().any(char::is_lowercase);
            let is_tech_compound = token.contains('_')
                || token.contains('+')
                || token.contains('#')
                || (token.contains('-') && token.len() >= 5)
                || (token.chars().any(char::is_alphabetic)
                    && token.chars().any(|c| c.is_ascii_digit()));
            if (has_inner_upper || is_acronym || is_mid_sentence_cap || is_tech_compound)
                && seen.insert(lower)
            {
                terms.push(token.to_string());
            }
        }
    }
    terms
}

fn strip_edges(word: &str) -> &str {
    word.trim_matches(|c: char| {
        !c.is_alphanumeric() && c != '\'' && c != '-' && c != '_' && c != '+' && c != '#'
    })
}

/// Compare an original transcript with a user-corrected version and extract
/// clean, high-signal word or short-phrase replacements (e.g. "mobile" -> "model",
/// "soto" -> "Sotto"). Ignores full rewrites and pure punctuation edits.
pub fn extract_corrections(original: &str, corrected: &str) -> Vec<(String, String)> {
    let a: Vec<&str> = original
        .split_whitespace()
        .map(strip_edges)
        .filter(|w| !w.is_empty())
        .collect();
    let b: Vec<&str> = corrected
        .split_whitespace()
        .map(strip_edges)
        .filter(|w| !w.is_empty())
        .collect();
    if a.is_empty() || b.is_empty() || a == b {
        return Vec::new();
    }
    // Case-sensitive LCS alignment so adjacent capitalization + word edits
    // stay grouped into a single phrase (e.g. "t three code" -> "T3 Code")
    // rather than creating a noisy standalone rule like "code" -> "Code".
    let m = a.len();
    let n = b.len();
    if m > 400 || n > 400 {
        return Vec::new();
    }
    let mut dp = vec![vec![0u16; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut matches = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < m && j < n {
        if a[i] == b[j] {
            matches.push((i, j));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut prev_a = 0;
    let mut prev_b = 0;
    let sentinel = [(m, n)];
    for &(ai, bj) in matches.iter().chain(sentinel.iter()) {
        let span_a = &a[prev_a..ai];
        let span_b = &b[prev_b..bj];
        if !span_a.is_empty() && !span_b.is_empty() && span_a.len() <= 3 && span_b.len() <= 3 {
            let from = span_a.join(" ");
            let to = span_b.join(" ");
            let from_low = from.to_lowercase();
            let to_low = to.to_lowercase();
            let is_case_only = from_low == to_low;
            let case_worth_learning = if is_case_only {
                let special_case = to.chars().skip(1).any(char::is_uppercase)
                    || (to.len() >= 2 && to.chars().all(|c| !c.is_lowercase()));
                to.chars().any(char::is_uppercase) && (special_case || prev_a > 0)
            } else {
                true
            };
            let ok = case_worth_learning
                && (span_a.len() >= 2 || !STOPWORDS.contains(&from_low.as_str()))
                && from.len() >= 2
                && from.len() <= 64
                && to.len() <= 64;
            if ok && seen.insert(from_low.clone()) {
                out.push((from_low, to));
            }
        }
        prev_a = ai + 1;
        prev_b = bj + 1;
    }

    // If almost everything changed (full rewrite), don't pollute dictionary.
    if out.len() > 6 {
        return Vec::new();
    }
    out
}

/// Build a compact conditioning prompt for Whisper that teaches it the user's
/// personal vocabulary, spelling preferences, speaking cadence, and ongoing
/// utterance context. Kept under ~550 chars to fit comfortably in Whisper's
/// 224-token prompt window with negligible latency.
pub fn build_prompt(
    style_notes: &str,
    dictionary_targets: &[String],
    learned_terms: &[String],
    recent_transcripts: &[String],
    session_tail: &str,
) -> String {
    const BUDGET: usize = 540;
    let mut parts: Vec<String> = Vec::new();
    let mut used = 0usize;

    let mut push_part = |s: String| {
        if s.is_empty() || used >= BUDGET {
            return;
        }
        let avail = BUDGET.saturating_sub(used);
        let piece: String = if s.chars().count() > avail {
            s.chars().take(avail).collect()
        } else {
            s
        };
        if !piece.is_empty() {
            used += piece.chars().count() + 1;
            parts.push(piece);
        }
    };

    // 1. Explicit personal notes / vocabulary hints first.
    let notes = style_notes.trim();
    if !notes.is_empty() {
        push_part(notes.chars().take(180).collect());
    }

    // 2. Unique vocabulary terms from Dictionary targets + auto-learned profile.
    let mut vocab = Vec::new();
    let mut seen = HashSet::new();
    for term in dictionary_targets.iter().chain(learned_terms.iter()) {
        let t = term.trim();
        if !t.is_empty() && seen.insert(t.to_lowercase()) {
            vocab.push(t.to_string());
            if vocab.len() >= 24 {
                break;
            }
        }
    }
    if !vocab.is_empty() {
        push_part(vocab.join(", ") + ".");
    }

    // 3. Ongoing utterance tail (highest priority for chunk continuity) or recent speaking style.
    let tail = session_tail.trim();
    if !tail.is_empty() {
        let chars: Vec<char> = tail.chars().collect();
        let keep = chars.len().min(200);
        let snippet: String = chars[chars.len() - keep..].iter().collect();
        push_part(snippet);
    } else if !recent_transcripts.is_empty() {
        let mut style_sample = String::new();
        for t in recent_transcripts.iter().take(3) {
            let trimmed = t.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !style_sample.is_empty() {
                style_sample.push(' ');
            }
            style_sample.push_str(trimmed);
            if style_sample.chars().count() >= 180 {
                break;
            }
        }
        push_part(style_sample);
    }

    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_personal_terms() {
        let terms = extract_terms(
            "I'm building Sotto with Tauri and SQLite on macOS, using whisper-rs and API hooks.",
        );
        for expected in ["Sotto", "Tauri", "SQLite", "macOS", "whisper-rs", "API"] {
            assert!(
                terms.iter().any(|t| t == expected),
                "missing {expected} in {terms:?}"
            );
        }
        assert!(!terms.iter().any(|t| t.eq_ignore_ascii_case("building")));
    }

    #[test]
    fn extracts_localized_corrections() {
        let c = extract_corrections(
            "We need to load the mobile fast in soto.",
            "We need to load the model fast in Sotto.",
        );
        assert!(c.contains(&("mobile".into(), "model".into())), "{c:?}");
        assert!(c.contains(&("soto".into(), "Sotto".into())), "{c:?}");
    }

    #[test]
    fn extracts_multiword_and_casing_corrections() {
        let c = extract_corrections(
            "Open t three code and check the api.",
            "Open T3 Code and check the API.",
        );
        assert!(c.contains(&("t three code".into(), "T3 Code".into())), "{c:?}");
        assert!(c.contains(&("api".into(), "API".into())), "{c:?}");
    }

    #[test]
    fn prompt_respects_budget_and_dedups() {
        let prompt = build_prompt(
            "Casual dev dictation.",
            &["Sotto".into(), "T3 Code".into()],
            &["sotto".into(), "Parakeet".into()],
            &["Hey, let's ship this today.".into()],
            "",
        );
        assert!(prompt.contains("Casual dev dictation."));
        assert!(prompt.contains("Sotto, T3 Code, Parakeet."));
        assert!(prompt.contains("Hey, let's ship this today."));
        assert!(prompt.chars().count() <= 550);
    }
}
