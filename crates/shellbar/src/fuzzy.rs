//! Fuzzy matching for the start menu search box.
//!
//! A query matches a name when its letters appear in the name in order (not necessarily next to
//! each other): "vsc" finds "Visual Studio Code", "chr" finds "Google Chrome". The score says how
//! good the match is, so results can be ranked: letters that sit together, letters that start a
//! word and a match at the very start of the name all score higher, and gaps cost a little.

/// `None` if `query` does not match `text`; otherwise a score where higher is better.
/// An empty query matches everything with score 0. Case-insensitive.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let q: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if q.is_empty() {
        return Some(0);
    }
    let original: Vec<char> = text.chars().collect();
    let t: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    // Lower-casing can change the length for a few exotic characters; then word starts would no
    // longer line up, so fall back to treating the lower-cased text as its own source.
    let source = if original.len() == t.len() {
        &original
    } else {
        &t
    };
    if q.len() > t.len() {
        return None;
    }

    // best[i][j]: the best score for matching q[..=i] with q[i] sitting on t[j]; None = impossible.
    let mut best: Vec<Vec<Option<i32>>> = vec![vec![None; t.len()]; q.len()];
    for j in 0..t.len() {
        for i in 0..q.len() {
            if t[j] != q[i] {
                continue;
            }
            let word_start = j == 0 || !source[j - 1].is_alphanumeric() || starts_camel(source, j);
            let mut gain = 10;
            if word_start {
                gain += 20;
            }
            if j == 0 {
                gain += 10;
            }

            let carried = if i == 0 {
                // Letters skipped before the first match cost a little (capped).
                Some(-(j.min(10) as i32))
            } else {
                // Best earlier match of the previous query letter: adjacent is rewarded, a gap
                // costs one point per skipped letter (capped).
                (0..j)
                    .filter_map(|k| {
                        best[i - 1][k].map(|score| {
                            if k + 1 == j {
                                score + 15
                            } else {
                                score - (j - k - 1).min(6) as i32
                            }
                        })
                    })
                    .max()
            };
            if let Some(carried) = carried {
                best[i][j] = Some(carried + gain);
            }
        }
    }
    best[q.len() - 1].iter().flatten().copied().max()
}

/// "visualStudio": the capital S starts a word even though nothing separates it.
fn starts_camel(chars: &[char], index: usize) -> bool {
    chars[index].is_uppercase() && chars[index - 1].is_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_matches_everything() {
        assert_eq!(score("", "Anything"), Some(0));
        assert_eq!(score("   ", "Anything"), Some(0));
    }

    #[test]
    fn letters_must_appear_in_order() {
        assert!(score("chr", "Google Chrome").is_some());
        assert!(score("vsc", "Visual Studio Code").is_some());
        assert_eq!(score("xyz", "Google Chrome"), None);
        // Right letters, wrong order.
        assert_eq!(score("rhc", "Chrome"), None);
        // More letters than the name has.
        assert_eq!(score("calculators", "Calc"), None);
    }

    #[test]
    fn matching_ignores_case() {
        assert_eq!(score("CALC", "calculator"), score("calc", "CALCULATOR"));
        assert!(score("CALC", "calculator").is_some());
    }

    #[test]
    fn prefix_beats_middle_of_word() {
        let prefix = score("calc", "Calculator").unwrap();
        let inside = score("calc", "Wincalc").unwrap();
        assert!(prefix > inside, "{prefix} should beat {inside}");
    }

    #[test]
    fn contiguous_beats_scattered() {
        // Neither name has a word start inside the match, so only contiguity differs.
        let together = score("abc", "xxabcxx").unwrap();
        let apart = score("abc", "xaxbxcx").unwrap();
        assert!(together > apart, "{together} should beat {apart}");
    }

    #[test]
    fn word_initials_rank_well() {
        let initials = score("vsc", "Visual Studio Code").unwrap();
        let buried = score("vsc", "Navisecure").unwrap();
        assert!(initials > buried, "{initials} should beat {buried}");
    }

    #[test]
    fn camel_case_humps_count_as_word_starts() {
        let hump = score("ss", "SnippingSketch").unwrap();
        let flat = score("ss", "Passport").unwrap();
        assert!(hump > flat, "{hump} should beat {flat}");
    }
}
