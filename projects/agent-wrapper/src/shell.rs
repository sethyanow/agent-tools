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

// Every shell reads a command word like `a=b` as an assignment, and zsh expands
// `=ls` to the path of `ls`.
fn is_safe(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'_' | b'@' | b'%' | b'+' | b':' | b',' | b'.' | b'/' | b'-'
        )
}

pub fn is_variable_name(s: &str) -> bool {
    !s.starts_with(|c: char| c.is_ascii_digit())
        && !s.is_empty()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_are_left_unquoted() {
        for word in ["claude", "--model", "sonnet", "a.b/c-d_e", "1234"] {
            assert_eq!(quote(word), word, "{word} should pass through unquoted");
        }
    }

    #[test]
    fn words_with_an_equals_sign_are_quoted() {
        assert_eq!(quote("name=value"), "'name=value'");
        assert_eq!(quote("=ls"), "'=ls'");
        assert_eq!(quote("x:=ls"), "'x:=ls'");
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
