use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};

// Preserve line breaks, URLs, decimals and abbreviations. Only repair unambiguous
// spacing; a dictated period is not a request to change a file extension.
fn normalize(input: &str) -> String {
    static BEFORE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" +([,.;:!?%\)\]\}])").unwrap());
    static AFTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([\(\[\{]) +").unwrap());
    static COMMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([,;])(\p{L})").unwrap());
    let mut result = String::new();
    for line in input.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            if !result.is_empty() && !result.ends_with("\n\n") {
                result.push('\n')
            }
            continue;
        }
        let line = BEFORE.replace_all(&line, "$1");
        let line = AFTER.replace_all(&line, "$1");
        result.push_str(&COMMA.replace_all(&line, "$1 $2"));
        result.push('\n');
    }
    result.trim_end().to_owned()
}

#[derive(Default)]
pub struct Dictionary {
    rules: Vec<(String, String)>,
    lookup: HashMap<String, String>,
    pattern: Option<Regex>,
}
impl Dictionary {
    pub fn clean(&mut self, raw: &str, rules: Vec<(String, String)>) -> Result<String, String> {
        if self.rules != rules {
            let lookup: HashMap<_, _> = rules
                .iter()
                .map(|(from, to)| (normalize(from).to_lowercase(), to.clone()))
                .collect();
            let mut keys: Vec<_> = lookup.keys().filter(|k| !k.is_empty()).collect();
            keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
            let pattern = if keys.is_empty() {
                None
            } else {
                let alternatives = keys
                    .into_iter()
                    .map(|k| regex::escape(k))
                    .collect::<Vec<_>>()
                    .join("|");
                Some(Regex::new(&format!("(?i:{alternatives})")).map_err(|e| e.to_string())?)
            };
            *self = Self {
                rules,
                lookup,
                pattern,
            };
        }
        let input = normalize(raw);
        let Some(re) = &self.pattern else {
            return Ok(input);
        };
        let mut out = String::with_capacity(input.len());
        let mut last = 0;
        let mut search = 0;
        let word = |c: char| c.is_alphanumeric() || c == '_';
        while let Some(m) = re.find_at(&input, search) {
            if input[..m.start()].chars().next_back().is_some_and(word)
                || input[m.end()..].chars().next().is_some_and(word)
            {
                search = m.start() + m.as_str().chars().next().unwrap().len_utf8();
                continue;
            }
            search = m.end();
            let Some(replacement) = self.lookup.get(&m.as_str().to_lowercase()) else {
                continue;
            };
            out.push_str(&input[last..m.start()]);
            // Explicit capitalization (e.g. iOS, Sotto, API) is authoritative.
            if replacement.chars().any(char::is_uppercase) {
                out.push_str(replacement)
            } else if m.as_str().chars().filter(|c| c.is_alphabetic()).count() > 1
                && m.as_str().chars().all(|c| !c.is_lowercase())
            {
                out.push_str(&replacement.to_uppercase())
            } else if m.as_str().starts_with(char::is_uppercase) {
                let mut chars = replacement.chars();
                if let Some(first) = chars.next() {
                    out.extend(first.to_uppercase())
                }
                out.push_str(chars.as_str())
            } else {
                out.push_str(replacement)
            }
            last = m.end();
        }
        out.push_str(&input[last..]);
        Ok(out)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literal_whole_words_and_case() {
        let rules = [
            ("soto", "Sotto"),
            ("a p i", "API"),
            ("ios", "iOS"),
            ("cat", "kitten"),
            ("C++", "C++17"),
            ("pro", "Pro"),
            ("pro max", "Pro Max"),
            ("kitten", "dog"),
        ]
        .map(|(a, b)| (a.into(), b.into()))
        .to_vec();
        let mut d = Dictionary::default();
        assert_eq!(
            d.clean(
                " SOTO ,  a p i ,IOS. Cat CAT cat catalog _cat C++ pro max !",
                rules
            )
            .unwrap(),
            "Sotto, API, iOS. Kitten KITTEN kitten catalog _cat C++17 Pro Max!"
        );
        assert_eq!(d.clean("cat", vec![]).unwrap(), "cat");
    }
    #[test]
    fn whitespace_and_punctuation() {
        assert_eq!(
            normalize("   Hey ,there ! \n\n\n( nice  )  1,200.5  https://sotto.app/a?b=1  "),
            "Hey, there!\n\n(nice) 1,200.5 https://sotto.app/a?b=1"
        );
    }
}
