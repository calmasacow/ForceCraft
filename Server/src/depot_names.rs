//! Depot spelling for local file names containing revision or wildcard
//! characters. Only `%`, `@`, `#` and `*` are escaped, with uppercase hex.

/// The depot spelling of a local name or path component.
pub(super) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '@' => out.push_str("%40"),
            '#' => out.push_str("%23"),
            '*' => out.push_str("%2A"),
            other => out.push(other),
        }
    }
    out
}

/// The local spelling of a depot path: decode only the four escapes this
/// server writes, in one pass so `%2540` becomes `%40`, never `@`.
pub(super) fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            let pair = [bytes[at + 1], bytes[at + 2]];
            let decoded = match pair {
                [a, b] if a.eq_ignore_ascii_case(&b'2') && b.eq_ignore_ascii_case(&b'5') => Some(b'%'),
                [a, b] if a.eq_ignore_ascii_case(&b'4') && b == b'0' => Some(b'@'),
                [a, b] if a.eq_ignore_ascii_case(&b'2') && b.eq_ignore_ascii_case(&b'3') => Some(b'#'),
                [a, b] if a.eq_ignore_ascii_case(&b'2') && b.eq_ignore_ascii_case(&b'A') => Some(b'*'),
                _ => None,
            };
            if let Some(byte) = decoded {
                out.push(byte);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_characters_round_trip_and_do_not_collide() {
        assert_eq!(encode("a@b#c%d*e"), "a%40b%23c%25d%2Ae");
        assert_eq!(decode("a%40b%23c%25d%2Ae"), "a@b#c%d*e");
        assert_eq!(encode("a%40b"), "a%2540b");
        assert_eq!(decode("a%2540b"), "a%40b");
        assert_eq!(decode("a%40b%2540c"), "a@b%40c");
        assert_eq!(decode("plain/%2a/%2525"), "plain/*/%25");
    }
}
