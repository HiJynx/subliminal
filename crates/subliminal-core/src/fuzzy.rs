//! Fuzzy matching for Goto Anything and the command palette.
//!
//! A small Smith-Waterman style scorer: every query char must appear in order;
//! consecutive runs, word starts and path-segment starts earn bonuses.

const SCORE_MATCH: i32 = 16;
const BONUS_BOUNDARY: i32 = 10;
const BONUS_SEGMENT: i32 = 14;
const BONUS_CONSECUTIVE: i32 = 12;
const BONUS_BASENAME: i32 = 6;
const PENALTY_GAP: i32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzyMatch {
    pub score: i32,
    /// Char indices into the candidate that matched.
    pub indices: Vec<usize>,
}

fn bonus(prev: Option<char>, cur: char) -> i32 {
    match prev {
        None => BONUS_SEGMENT,
        Some('/') | Some('\\') => BONUS_SEGMENT,
        Some(p) if !p.is_alphanumeric() => BONUS_BOUNDARY,
        Some(p) if p.is_lowercase() && cur.is_uppercase() => BONUS_BOUNDARY,
        _ => 0,
    }
}

/// Scores `candidate` against `query` (case-insensitive). `None` if not all chars match.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<FuzzyMatch> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    if q.is_empty() {
        return Some(FuzzyMatch { score: 0, indices: Vec::new() });
    }
    let orig: Vec<char> = candidate.chars().collect();
    let c: Vec<char> = orig.iter().map(|ch| ch.to_lowercase().next().unwrap_or(*ch)).collect();
    let (n, m) = (c.len(), q.len());
    if m > n {
        return None;
    }

    // Quick subsequence check before the quadratic pass.
    let mut qi = 0;
    for ch in &c {
        if qi < m && *ch == q[qi] {
            qi += 1;
        }
    }
    if qi < m {
        return None;
    }

    // Matches inside the file name count for more than matches in its directories.
    let basename_start = orig.iter().rposition(|ch| *ch == '/' || *ch == '\\').map_or(0, |p| p + 1);
    let bonuses: Vec<i32> = (0..n)
        .map(|j| {
            let in_basename = if j >= basename_start { BONUS_BASENAME } else { 0 };
            bonus(j.checked_sub(1).map(|p| orig[p]), orig[j]) + in_basename
        })
        .collect();

    // best[i][j]: best score with q[..=i] matched and q[i] matched at c[j].
    const NONE: i32 = i32::MIN / 2;
    let mut best = vec![vec![NONE; n]; m];
    let mut from = vec![vec![usize::MAX; n]; m];
    for i in 0..m {
        // Running best over earlier columns of row i-1, with gap penalty applied.
        let mut run_best = NONE;
        let mut run_idx = usize::MAX;
        for j in 0..n {
            if i > 0 && j > 0 {
                let prev = best[i - 1][j - 1];
                if prev > run_best {
                    run_best = prev;
                    run_idx = j - 1;
                }
                run_best -= PENALTY_GAP;
            }
            if c[j] != q[i] {
                continue;
            }
            let score = SCORE_MATCH + bonuses[j];
            if i == 0 {
                best[i][j] = score - j as i32 / 4;
                continue;
            }
            // Consecutive with previous query char?
            let consecutive =
                if j > 0 && best[i - 1][j - 1] > NONE { best[i - 1][j - 1] + score + BONUS_CONSECUTIVE } else { NONE };
            let gapped = if run_best > NONE / 2 { run_best + score } else { NONE };
            if consecutive >= gapped && consecutive > NONE {
                best[i][j] = consecutive;
                from[i][j] = j - 1;
            } else if gapped > NONE {
                best[i][j] = gapped;
                from[i][j] = run_idx;
            }
        }
    }

    let (end, score) = best[m - 1]
        .iter()
        .enumerate()
        .filter(|(_, s)| **s > NONE / 2)
        .max_by_key(|(j, s)| (**s, std::cmp::Reverse(*j)))?;
    let mut indices = vec![0; m];
    let mut j = end;
    for i in (0..m).rev() {
        indices[i] = j;
        if i > 0 {
            j = from[i][j];
            if j == usize::MAX {
                return None;
            }
        }
    }
    // Prefer shorter candidates when scores tie.
    let score = *score - (n as i32 / 8);
    Some(FuzzyMatch { score, indices })
}

/// Filters and ranks `items` by fuzzy score, best first.
pub fn rank<'a, T>(query: &str, items: &'a [T], key: impl Fn(&T) -> &str) -> Vec<(&'a T, FuzzyMatch)> {
    let mut out: Vec<(&T, FuzzyMatch)> =
        items.iter().filter_map(|it| fuzzy_match(query, key(it)).map(|m| (it, m))).collect();
    out.sort_by_key(|(_, m)| std::cmp::Reverse(m.score));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_all_chars_in_order() {
        assert!(fuzzy_match("abc", "a_b_c").is_some());
        assert!(fuzzy_match("acb", "abc").is_none());
        assert!(fuzzy_match("", "anything").is_some());
    }

    #[test]
    fn prefers_word_starts_and_consecutive_runs() {
        let files = ["src/main.rs", "src/document_manager.rs", "docs/readme.md", "src/doc.rs"];
        let ranked = rank("doc", &files, |s| s);
        assert_eq!(*ranked[0].0, "src/doc.rs");
        let ranked = rank("dm", &files, |s| s);
        assert_eq!(*ranked[0].0, "src/document_manager.rs");
    }

    #[test]
    fn reports_match_indices() {
        let m = fuzzy_match("mr", "main.rs").unwrap();
        assert_eq!(m.indices, vec![0, 5]);
    }
}
