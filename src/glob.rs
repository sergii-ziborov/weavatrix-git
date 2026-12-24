//! git's wildmatch: the one matcher behind ignore, attribute and include patterns.

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Match,
    NoMatch,
    AbortAll,
    AbortToStarStar,
}

#[derive(Clone, Copy)]
struct Flags {
    pathname: bool,
    fold: bool,
}

impl Flags {
    const fn case(self, byte: u8) -> u8 {
        if self.fold {
            byte.to_ascii_lowercase()
        } else {
            byte
        }
    }
}

/// With `pathname`, `*`, `?` and classes never match `/`.
pub(crate) fn matches(pattern: &[u8], text: &[u8], pathname: bool, fold: bool) -> bool {
    run(pattern, 0, text, Flags { pathname, fold }) == Outcome::Match
}

fn run(pattern: &[u8], mut p: usize, mut text: &[u8], flags: Flags) -> Outcome {
    while p < pattern.len() {
        let mut wanted = pattern[p];
        if wanted == b'*' {
            return star(pattern, p, text, flags);
        }
        let Some((&found, rest)) = text.split_first() else {
            return Outcome::AbortAll;
        };
        match wanted {
            b'?' => {
                if flags.pathname && found == b'/' {
                    return Outcome::NoMatch;
                }
            }
            b'[' => {
                let Some((hit, end)) = class(pattern, p, flags.case(found), flags) else {
                    return Outcome::AbortAll;
                };
                if !hit || (flags.pathname && found == b'/') {
                    return Outcome::NoMatch;
                }
                p = end;
            }
            _ => {
                if wanted == b'\\' {
                    p += 1;
                    wanted = pattern.get(p).copied().unwrap_or(0);
                }
                if flags.case(found) != flags.case(wanted) {
                    return Outcome::NoMatch;
                }
            }
        }
        p += 1;
        text = rest;
    }
    if text.is_empty() {
        Outcome::Match
    } else {
        Outcome::NoMatch
    }
}

fn star(pattern: &[u8], start: usize, mut text: &[u8], flags: Flags) -> Outcome {
    let mut p = start + 1;
    let mut slashes = !flags.pathname;
    if pattern.get(p) == Some(&b'*') {
        while pattern.get(p) == Some(&b'*') {
            p += 1;
        }
        let at_left = start == 0 || pattern[start - 1] == b'/';
        let at_right = matches!(&pattern[p..], [] | [b'/', ..] | [b'\\', b'/', ..]);
        if flags.pathname && at_left && at_right {
            // `**/` may also stand for no folder at all.
            if pattern.get(p) == Some(&b'/') && run(pattern, p + 1, text, flags) == Outcome::Match {
                return Outcome::Match;
            }
            slashes = true;
        }
    }
    if p == pattern.len() {
        return if slashes || !text.contains(&b'/') {
            Outcome::Match
        } else {
            Outcome::NoMatch
        };
    }
    if !slashes && pattern[p] == b'/' {
        return match text.iter().position(|byte| *byte == b'/') {
            Some(slash) => run(pattern, p + 1, &text[slash + 1..], flags),
            None => Outcome::AbortAll,
        };
    }
    while let Some((&found, rest)) = text.split_first() {
        let outcome = run(pattern, p, text, flags);
        if outcome != Outcome::NoMatch {
            if !slashes || outcome != Outcome::AbortToStarStar {
                return outcome;
            }
        } else if !slashes && found == b'/' {
            return Outcome::AbortToStarStar;
        }
        text = rest;
    }
    Outcome::AbortAll
}

/// Match one `[...]` class; returns the hit and the position of the `]`.
fn class(pattern: &[u8], start: usize, found: u8, flags: Flags) -> Option<(bool, usize)> {
    let mut p = start + 1;
    let negated = matches!(pattern.get(p), Some(b'!' | b'^'));
    if negated {
        p += 1;
    }
    let mut hit = false;
    let mut previous = None;
    let mut first = true;
    loop {
        let mut byte = *pattern.get(p)?;
        if byte == b']' && !first {
            return Some((hit != negated, p));
        }
        first = false;
        if byte == b'\\' {
            p += 1;
            byte = *pattern.get(p)?;
        } else if byte == b'-'
            && let Some(low) = previous
            && pattern.get(p + 1).is_some_and(|next| *next != b']')
        {
            p += 1;
            let mut high = pattern[p];
            if high == b'\\' {
                p += 1;
                high = *pattern.get(p)?;
            }
            let upper = found.to_ascii_uppercase();
            hit |= (low..=high).contains(&found) || (flags.fold && (low..=high).contains(&upper));
            previous = None;
            p += 1;
            continue;
        } else if byte == b'[' && pattern.get(p + 1) == Some(&b':') {
            let end = p + 2 + pattern[p + 2..].iter().position(|b| *b == b']')?;
            if pattern[end - 1] == b':' && end > p + 2 {
                hit |= named(&pattern[p + 2..end - 1], found, flags)?;
                previous = None;
                p = end + 1;
                continue;
            }
        }
        hit |= found == flags.case(byte);
        previous = Some(byte);
        p += 1;
    }
}

fn named(name: &[u8], byte: u8, flags: Flags) -> Option<bool> {
    Some(match name {
        b"alnum" => byte.is_ascii_alphanumeric(),
        b"alpha" => byte.is_ascii_alphabetic(),
        b"blank" => byte == b' ' || byte == b'\t',
        b"cntrl" => byte.is_ascii_control(),
        b"digit" => byte.is_ascii_digit(),
        b"graph" => byte.is_ascii_graphic(),
        b"lower" => byte.is_ascii_lowercase(),
        b"print" => byte.is_ascii_graphic() || byte == b' ',
        b"punct" => byte.is_ascii_punctuation(),
        b"space" => byte.is_ascii_whitespace() || byte == 11,
        b"upper" => byte.is_ascii_uppercase() || (flags.fold && byte.is_ascii_lowercase()),
        b"xdigit" => byte.is_ascii_hexdigit(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn follows_wildmatch() {
        for (pattern, text, expected) in [
            ("*.log", "a.log", true),
            ("*.log", "d/a.log", false),
            ("a/**/b", "a/b", true),
            ("a/**/b", "a/x/y/b", true),
            ("**/b", "x/y/b", true),
            ("a/**", "a/x/y", true),
            ("a*c", "abc", true),
            ("a?c", "a/c", false),
            ("x[a-c]", "xb", true),
            ("x[!a-c]", "xb", false),
            ("x[[:digit:]]", "x7", true),
            ("x\\*", "x*", true),
            ("x\\*", "xy", false),
        ] {
            assert_eq!(
                matches(pattern.as_bytes(), text.as_bytes(), true, false),
                expected,
                "{pattern} {text}"
            );
        }
        assert!(matches(b"ABC", b"abc", true, true));
        assert!(matches(b"a*c", b"a/b/c", false, false));
    }
}
