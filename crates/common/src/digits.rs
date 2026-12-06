//! Arabic-Indic digit helpers (٠١٢٣٤٥٦٧٨٩).

const ARABIC_INDIC: [char; 10] = ['٠', '١', '٢', '٣', '٤', '٥', '٦', '٧', '٨', '٩'];
const EXTENDED: [char; 10] = ['۰', '۱', '۲', '۳', '۴', '۵', '۶', '۷', '۸', '۹'];

/// The ASCII digit for one Arabic-Indic (or Persian) digit, `None` for anything else.
pub fn ascii_digit(c: char) -> Option<char> {
    ARABIC_INDIC
        .iter()
        .zip('0'..='9')
        .chain(EXTENDED.iter().zip('0'..='9'))
        .find_map(|(&d, ascii)| (d == c).then_some(ascii))
}

/// Converts any Arabic-Indic (or Persian) digits to ASCII, leaving the rest untouched.
pub fn to_ascii_digits(s: &str) -> String {
    s.chars().map(|c| ascii_digit(c).unwrap_or(c)).collect()
}

/// Renders ASCII digits as Arabic-Indic, as in the original Word table's م column.
pub fn to_arabic_indic(s: &str) -> String {
    s.chars()
        .map(|c| {
            c.to_digit(10)
                .map(|d| ARABIC_INDIC[d as usize])
                .unwrap_or(c)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        assert_eq!(to_ascii_digits("١٢٣/٤٥"), "123/45");
        assert_eq!(to_ascii_digits("۱۲"), "12");
        assert_eq!(to_arabic_indic("12"), "١٢");
    }

    #[test]
    fn every_digit_maps_and_other_text_is_untouched() {
        assert_eq!(to_ascii_digits("٠١٢٣٤٥٦٧٨٩"), "0123456789");
        assert_eq!(to_ascii_digits("۰۱۲۳۴۵۶۷۸۹"), "0123456789");
        assert_eq!(to_ascii_digits("شقة ٣ غرف - 5"), "شقة 3 غرف - 5");
        assert_eq!(to_arabic_indic("0123456789x"), "٠١٢٣٤٥٦٧٨٩x");
    }

    #[test]
    fn ascii_digit_only_maps_digits() {
        assert_eq!(ascii_digit('٧'), Some('7'));
        assert_eq!(ascii_digit('۹'), Some('9'));
        assert_eq!(ascii_digit('7'), None);
        assert_eq!(ascii_digit('ا'), None);
    }
}
