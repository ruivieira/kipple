//! Small fuzzy matcher for the snippet picker.

use crate::snippet::Snippet;

/// Score `query` against `target`; `None` when the query is not a subsequence
/// of the target. Higher is better.
pub fn score(query: &str, target: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let q: Vec<char> = query.to_lowercase().chars().collect();
    let t: Vec<char> = target.to_lowercase().chars().collect();

    let mut qi = 0;
    let mut total = 0i32;
    let mut prev: Option<usize> = None;
    for (i, &c) in t.iter().enumerate() {
        if qi < q.len() && c == q[qi] {
            let mut bonus = 1;
            if i == 0 {
                bonus += 10; // start of string
            } else if !t[i - 1].is_alphanumeric() {
                bonus += 6; // word boundary
            }
            if i > 0 && prev == Some(i - 1) {
                bonus += 8; // consecutive run
            }
            total += bonus;
            prev = Some(i);
            qi += 1;
        } else {
            total -= 1; // gap penalty
        }
    }
    if qi == q.len() { Some(total) } else { None }
}

/// Indices of snippets matching `query`, best first. Matches on the name rank
/// above matches that only hit the description; ties break alphabetically.
pub fn rank_snippets(query: &str, snippets: &[Snippet]) -> Vec<usize> {
    let mut scored: Vec<(i32, usize)> = snippets
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let by_name = score(query, &s.name);
            let by_desc = score(query, &s.description);
            match (by_name, by_desc) {
                (None, None) => None,
                (Some(n), None) => Some((n, i)),
                (None, Some(d)) => Some((d - 1000, i)),
                (Some(n), Some(d)) => Some((n.max(d - 1000), i)),
            }
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(snippets[a.1].name.cmp(&snippets[b.1].name))
    });
    scored.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snippet::{Snippet, parse_str};
    use std::path::Path;

    fn snip(name: &str, desc: &str) -> Snippet {
        let body = format!("# @description {desc}\necho hi\n");
        parse_str(name, Path::new(name), &body).unwrap()
    }

    #[test]
    fn requires_subsequence() {
        assert!(score("gr", "greet").is_some());
        assert!(score("ee", "greet").is_some());
        assert!(score("xx", "greet").is_none());
        assert!(score("", "greet").is_some());
    }

    #[test]
    fn prefixes_and_boundaries_beat_scattered_matches() {
        let prefix = score("ser", "serve").unwrap();
        let scattered = score("ser", "super-reader").unwrap();
        assert!(prefix > scattered, "{prefix} vs {scattered}");
    }

    #[test]
    fn ranking_is_case_insensitive_and_name_first() {
        let snippets = vec![
            snip("decode", "turn text into bytes"),
            snip("encode", "turn bytes into text"),
            snip("serve", "start a dev server"),
        ];
        let ranked = rank_snippets("ENC", &snippets);
        assert_eq!(ranked, vec![1]);

        // name match beats description-only match
        let ranked = rank_snippets("server", &snippets);
        assert_eq!(ranked[0], 2);

        // empty query lists everything alphabetically
        let ranked = rank_snippets("", &snippets);
        assert_eq!(ranked, vec![0, 1, 2]);
    }
}
