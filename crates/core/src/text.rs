//! Safe rendering of untrusted text for terminals.

/// Escape characters that a terminal could interpret: C0 controls (except
/// newline and tab), DEL, C1 controls, and Unicode bidirectional overrides and
/// isolates (which can visually reorder text). Escaped characters are shown as
/// `\u{XXXX}`. Everything else is unchanged.
pub fn sanitize_for_terminal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let dangerous = (c.is_control() && c != '\n' && c != '\t')
            || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
        if dangerous {
            out.push_str(&format!("\\u{{{:04x}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_terminal_controls() {
        let s = sanitize_for_terminal("a\u{1b}]0;x\u{7}b\u{1b}[2Jc\u{9b}d\u{202e}e\nf\tg");
        assert!(
            !s.contains('\u{1b}')
                && !s.contains('\u{7}')
                && !s.contains('\u{9b}')
                && !s.contains('\u{202e}')
        );
        assert!(s.contains("\\u{001b}"));
        assert!(s.ends_with("e\nf\tg"));
        assert_eq!(sanitize_for_terminal("plain text €"), "plain text €");
    }
}
