//! Text helpers shared by every module's forms.

/// `s` cut to at most `max` characters (never inside a character), with
/// trailing spaces dropped where it was cut.
pub fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((cut, _)) => s[..cut].trim_end().to_string(),
        None => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::clip;

    #[test]
    fn clips_by_characters_not_bytes() {
        assert_eq!(clip("أرض للبيع", 3), "أرض");
        assert_eq!(clip("أرض للبيع", 4), "أرض");
        assert_eq!(clip("قصير", 100), "قصير");
        assert_eq!(clip("", 0), "");
    }
}
