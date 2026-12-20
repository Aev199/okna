/// Keep printable Unicode scalars from the Windows keyboard's UTF-16 result.
pub(crate) fn decoded_text(units: &[u16]) -> impl Iterator<Item = char> + '_ {
    char::decode_utf16(units.iter().copied())
        .filter_map(Result::ok)
        .filter(|c| !c.is_control())
}

// Normalize for matching only: the displayed name and launch target are not changed.
fn search_chars(value: &str) -> impl Iterator<Item = char> + '_ {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ё' { 'е' } else { c })
}

/// Fuzzy subsequence score. Favors contiguous runs, word starts, earlier
/// matches and shorter names. The positions are Unicode scalars, not bytes.
pub(crate) fn fuzzy_score(query: &str, cand: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let mut qi = search_chars(query);
    let mut want = qi.next();
    let mut score = 0i32;
    let mut run = 0i32;
    let mut matched_first = false;
    let mut previous = ' ';
    for (i, c) in search_chars(cand).enumerate() {
        let Some(w) = want else { break };
        let is_boundary = matches!(previous, ' ' | '-' | '_');
        previous = c;
        if c == w {
            if i == 0 {
                matched_first = true;
            }
            run += 1;
            score += 8 + run * 4;
            if is_boundary {
                score += 12;
            }
            score -= (i as i32) / 4;
            want = qi.next();
        } else {
            run = 0;
        }
    }
    if want.is_some() {
        return None;
    }
    score -= cand.chars().count() as i32 / 8;
    if matched_first {
        score += 10;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_ranking_is_unchanged() {
        assert_eq!(fuzzy_score("NoT", "Notepad"), Some(70));
        assert_eq!(fuzzy_score("NP", "Notepad"), Some(45));
        assert!(fuzzy_score("cod", "Visual Studio Code") < fuzzy_score("cod", "Code"));
        assert_eq!(fuzzy_score("z", "Notepad"), None);
        assert_eq!(fuzzy_score("", "Notepad"), Some(0));
    }

    #[test]
    fn finds_cyrillic_app_names_regardless_of_case() {
        assert!(fuzzy_score("кАЛЬК", "Калькулятор").is_some());
        assert!(fuzzy_score("ПРВД", "проводник").is_some());
        assert!(fuzzy_score("bim-ПРО", "BIM-Проект").is_some());
        assert!(fuzzy_score("зап", "Записки") > fuzzy_score("зап", "Новые записки"));
        assert_eq!(fuzzy_score("код", "Code"), None);
    }

    #[test]
    fn finds_russian_names_with_or_without_yo() {
        assert_eq!(
            fuzzy_score("съемка", "Съёмка экрана"),
            fuzzy_score("съёмка", "Съёмка экрана")
        );
        assert!(fuzzy_score("СЪЁМКА", "Съемка экрана").is_some());
    }

    #[test]
    fn translates_utf16_into_the_same_query_used_by_the_matcher() {
        let keys: Vec<u16> = "КаЛ".encode_utf16().collect();
        let query: String = decoded_text(&keys).collect();
        assert_eq!(query, "КаЛ");
        assert!(fuzzy_score(&query, "Калькулятор").is_some());
        assert_eq!(
            decoded_text(&[0x041a, 0xd83d, 0xde00, 0xd800, 0x0008, 0x0430]).collect::<String>(),
            "К😀а"
        );
    }
}
