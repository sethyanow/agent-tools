use std::borrow::Cow;

pub fn quote(s: &str) -> Cow<'_, str> {
    if !s.is_empty() && s.bytes().all(is_safe) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    Cow::Owned(out)
}

// The same characters as Python's `shlex.quote`.
fn is_safe(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'-'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_are_left_unquoted() {
        for word in ["claude", "--model", "sonnet", "a.b/c-d_e", "K=v", "1234"] {
            assert_eq!(quote(word), word, "{word} should pass through unquoted");
        }
    }

    #[test]
    fn empty_string_becomes_visible_quotes() {
        assert_eq!(quote(""), "''");
    }

    #[test]
    fn spaces_and_specials_are_single_quoted() {
        assert_eq!(quote("arg two"), "'arg two'");
        assert_eq!(quote("a$b`c"), "'a$b`c'");
        assert_eq!(quote("say \"hi\""), "'say \"hi\"'");
    }

    #[test]
    fn embedded_single_quote_is_escaped() {
        assert_eq!(quote("it's"), "'it'\\''s'");
    }
}
