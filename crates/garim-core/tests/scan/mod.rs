// SPDX-License-Identifier: GPL-3.0-or-later
//! A lexing scan of Rust source read as text, for the rules that tell
//! product code from test code: comments removed, literals marked, and the
//! items marked exactly `#[cfg(test)]` removed where the scan can measure
//! their end; anything else so marked is kept as product code with only the
//! attribute dropped.
//!
//! It is read by `repo_conventions.rs` (as `mod scan;`) and is written so
//! that another crate's test module can include the same file through
//! `#[path]`: it uses nothing of its parent and only `std`. It removes only
//! what it measured, because reading test-only text as product can add a
//! finding, while removing product text hides one:
//! - a marker counts only where an item can stand: looking back over
//!   whitespace and whole attributes, after `;`, `{`, `}` or at the start
//!   (after `<`, `,`, `(` or `|` it marks a parameter or an argument);
//! - `struct` and `enum` are measured; `union` never is, since it is also a
//!   field's or a binding's name; `const` is a qualifier only before `fn`,
//!   `unsafe`, `async` or `extern`, and `const { … }` is a block;
//! - where an end is not found by the item's own shape (the depth goes
//!   negative, the text or a group ends, a macro's `$` is met, a `;`-ended
//!   item meets a block with no `;` after it), the marked thing is kept with
//!   only the attribute dropped.
//!
//! Its limits: inside a macro's braces the tokens after a marked non-item up
//! to a `;` can be removed (`m! { #[cfg(test)] const A, b; c }` loses `b`);
//! they are the macro's input, not items. A thing under `#[cfg(any(test, …))]`
//! or another `cfg` naming `test` is read as product code;
//! [`without_test_items_noting`] names the line each such thing starts on.

/// One character of a source with its comments removed, and whether
/// it lies inside a string, raw-string or character literal.
pub(super) type Code = Vec<(char, bool)>;

/// Whether `c` can be part of a Rust identifier (alphanumeric or `_`).
pub(super) fn is_identifier(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `text`, read by lines from its normalised form (so CRLF and LF give
/// the same), with `//` and `/* */` comments each replaced by one space
/// outside literals and every literal's characters marked.
pub(super) fn lex(text: &str) -> Code {
    let normal = text.replace("\r\n", "\n");
    let chars: Vec<char> = normal
        .lines()
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .collect();
    let mut code = Code::new();
    let mut i = 0;
    while i < chars.len() {
        let at = |k: usize| chars.get(k).copied();
        // `r` opens a raw string after no identifier, or after a lone
        // `b` or `c` prefix (`br"…"`, `cr#"…"#`).
        let previous = i.checked_sub(1).and_then(at);
        let before_previous = i.checked_sub(2).and_then(at);
        let raw_prefix =
            matches!(previous, Some('b' | 'c')) && !before_previous.is_some_and(is_identifier);
        let after_identifier = previous.is_some_and(is_identifier);
        let raw = (chars[i] == 'r' && (!after_identifier || raw_prefix))
            .then(|| raw_string_end(&chars, i))
            .flatten();
        let comment_end = match (chars[i], at(i + 1)) {
            ('/', Some('/')) => Some(skip_line_comment(&chars, i)),
            ('/', Some('*')) => Some(skip_block_comment(&chars, i)),
            _ => None,
        };
        let literal_to = match (chars[i], at(i + 1)) {
            ('"', _) => Some(literal_end(&chars, i)),
            ('r', _) => raw,
            ('\'', Some('\\')) => Some(literal_end(&chars, i)),
            ('\'', Some(_)) if at(i + 2) == Some('\'') => Some(i + 3),
            _ => None,
        };
        if let Some(end) = comment_end {
            code.push((' ', false));
            i = end;
        } else if let Some(end) = literal_to {
            code.extend(chars[i..end].iter().map(|&c| (c, true)));
            i = end;
        } else {
            code.push((chars[i], false));
            i += 1;
        }
    }
    code
}

fn skip_line_comment(chars: &[char], start: usize) -> usize {
    chars[start..]
        .iter()
        .position(|&c| c == '\n')
        .map_or(chars.len(), |n| start + n)
}

/// Past the end of the block comment at `start`; block comments nest.
fn skip_block_comment(chars: &[char], start: usize) -> usize {
    let (mut depth, mut i) = (0, start);
    while i + 1 < chars.len() {
        match (chars[i], chars[i + 1]) {
            ('/', '*') => (depth, i) = (depth + 1, i + 2),
            ('*', '/') if depth == 1 => return i + 2,
            ('*', '/') => (depth, i) = (depth - 1, i + 2),
            _ => i += 1,
        }
    }
    chars.len()
}

/// Past the closing quote of the string or character literal whose
/// opening quote is at `start`, honouring backslash escapes.
fn literal_end(chars: &[char], start: usize) -> usize {
    let quote = chars[start];
    let mut i = start + 1;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            c if c == quote => return i + 1,
            _ => i += 1,
        }
    }
    chars.len()
}

/// Past the end of the raw string `r#…"…"#…` at `start`, or `None` if
/// no quote follows the hashes (then `r` was an identifier).
fn raw_string_end(chars: &[char], start: usize) -> Option<usize> {
    let hashes = chars[start + 1..].iter().take_while(|&&c| c == '#').count();
    let open = start + 1 + hashes;
    (chars.get(open) == Some(&'"')).then_some(())?;
    let closing: Vec<char> = std::iter::once('"')
        .chain(std::iter::repeat_n('#', hashes))
        .collect();
    let found = chars[open + 1..]
        .windows(closing.len())
        .position(|w| w == closing.as_slice());
    Some(found.map_or(chars.len(), |n| open + 1 + n + closing.len()))
}

/// Past the bracket group (`(`, `[` or `{`) that opens at `open`,
/// counting brackets outside literals only; `None` when it never closes.
pub(super) fn past_group(code: &[(char, bool)], open: usize) -> Option<usize> {
    let mut depth = 0isize;
    for (i, &(c, literal)) in code.iter().enumerate().skip(open) {
        match c {
            _ if literal => {}
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Past the item that starts at `at`: its `;` at depth 0, or, when
/// `block_ends`, the block of a `{` that opens at depth 0. `None` when
/// its own shape gives no end: the depth goes negative (the text closed
/// a bracket it did not open), the text or the block ends, a `$` is met
/// (the text is a macro's pattern, not an item's body), or, for an item
/// that ends at `;`, a block closes at depth 0 with no `;` after it (a
/// `const` generic parameter reaching its function's body).
fn past_item(code: &[(char, bool)], at: usize, block_ends: bool) -> Option<usize> {
    let mut depth = 0isize;
    for (i, &(c, literal)) in code.iter().enumerate().skip(at) {
        match c {
            _ if literal => {}
            '$' => return None,
            '{' if block_ends && depth == 0 => return past_group(code, i),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                let followed = code.get(skip_whitespace(code, i + 1)) == Some(&(';', false));
                if depth < 0 || (c == '}' && depth == 0 && !block_ends && !followed) {
                    return None;
                }
            }
            ';' if depth == 0 => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// The first index at or after `at` that is not whitespace.
pub(super) fn skip_whitespace(code: &[(char, bool)], at: usize) -> usize {
    at + code
        .get(at..)
        .unwrap_or_default()
        .iter()
        .take_while(|(c, _)| c.is_whitespace())
        .count()
}

/// The next word at or after `at` (whitespace skipped), and the index
/// past it.
pub(super) fn word_at(code: &[(char, bool)], at: usize) -> (String, usize) {
    let start = skip_whitespace(code, at);
    let word: String = code[start..]
        .iter()
        .take_while(|&&(c, literal)| !literal && is_identifier(c))
        .map(|&(c, _)| c)
        .collect();
    let end = start + word.chars().count();
    (word, end)
}

/// Past the item marked by the `#[cfg(test)]` that ends at
/// `marked_from`: its further attributes, its visibility and
/// qualifiers, then a `mod`, `fn`, `impl`, `trait`, `struct` or `enum`
/// to its `;` or block, or a `use`, `const`, `static` or `type` to its
/// `;`. Anything else (a field, an arm, a statement, a `union`), and an
/// item whose end is not found, gives `marked_from` back: kept.
fn past_marked_item(code: &[(char, bool)], marked_from: usize) -> usize {
    let mut at = marked_from;
    loop {
        let start = skip_whitespace(code, at);
        if code.get(start) == Some(&('#', false)) {
            let Some(end) = past_group(code, start + 1) else {
                return marked_from;
            };
            at = end;
            continue;
        }
        let (word, end) = word_at(code, at);
        let next = word_at(code, end).0;
        match word.as_str() {
            "pub" if code.get(end) == Some(&('(', false)) => match past_group(code, end) {
                Some(group_end) => at = group_end,
                None => return marked_from,
            },
            // A qualifier is stepped over. An ABI string after `extern`
            // is not (a literal is no word, so no keyword follows): an
            // `extern "C" fn`, with or without `unsafe` or `const` before
            // it, is not measured and the marked thing is kept as product
            // code.
            "pub" | "unsafe" | "async" | "extern" => at = end,
            // `const` as a qualifier of a function: `const fn`, `const
            // unsafe fn`, `const async fn`, `const extern fn`.
            "const" if matches!(next.as_str(), "fn" | "unsafe" | "async" | "extern") => at = end,
            // An inline `const { … }` block is a statement, not an item.
            "const" if code.get(skip_whitespace(code, end)) == Some(&('{', false)) => {
                return marked_from;
            }
            "mod" | "fn" | "impl" | "trait" | "struct" | "enum" => {
                return past_item(code, end, true).unwrap_or(marked_from);
            }
            "use" | "const" | "static" | "type" => {
                return past_item(code, end, false).unwrap_or(marked_from);
            }
            _ => return marked_from,
        }
    }
}

/// Whether the marker that starts at `marker` stands where an item can:
/// looking back over whitespace and whole attributes, the first other
/// character is `;`, `{` or `}`, or the text starts there.
fn at_item_position(code: &[(char, bool)], marker: usize) -> bool {
    let mut i = marker;
    loop {
        while i > 0 && code[i - 1].0.is_whitespace() {
            i -= 1;
        }
        let Some(previous) = i.checked_sub(1) else {
            return true;
        };
        match code[previous] {
            (';' | '{' | '}', false) => return true,
            (']', false) => match attribute_start(code, previous) {
                Some(hash) => i = hash,
                None => return false,
            },
            _ => return false,
        }
    }
}

/// The index of the `#` of the attribute (`#[…]` or `#![…]`) whose
/// closing `]` is at `close`; `None` when that group is not one (an
/// index or an array).
fn attribute_start(code: &[(char, bool)], close: usize) -> Option<usize> {
    let mut depth = 0isize;
    for i in (0..=close).rev() {
        match code[i] {
            (')' | ']' | '}', false) => depth += 1,
            ('(' | '[' | '{', false) => {
                depth -= 1;
                if depth == 0 {
                    let bang = i.checked_sub(1).filter(|&k| code[k] == ('!', false));
                    let hash = bang.unwrap_or(i).checked_sub(1)?;
                    return (code[hash] == ('#', false)).then_some(hash);
                }
            }
            _ => {}
        }
    }
    None
}

/// The trimmed text of the line of `code` that holds index `at`.
fn line_at(code: &[(char, bool)], at: usize) -> String {
    let at = at.min(code.len());
    let start = code[..at]
        .iter()
        .rposition(|&(c, _)| c == '\n')
        .map_or(0, |n| n + 1);
    let end = code[start..]
        .iter()
        .position(|&(c, _)| c == '\n')
        .map_or(code.len(), |n| start + n);
    let line: String = code[start..end].iter().map(|&(c, _)| c).collect();
    line.trim().to_owned()
}

/// In the kept code `code`, each `#[cfg(…)]` whose text holds the word
/// `test` (`all(test, …)`, `any(test, …)`, `not(test)`) outside string
/// literals and that stands on something the scan would keep if it were
/// the exact marker (by the same position and first-word rules): the
/// text of the line that thing starts on. Such a thing is read as product
/// code with no marker left to show it was test-only. A word inside a
/// literal does not count, so a feature named like a test (`feature =
/// "test-hooks"`) is a feature like any other; only the bare predicate
/// `test` marks test-only code.
fn kept_test_cfgs(code: &[(char, bool)]) -> Vec<String> {
    let opening: Code = "#[cfg(".chars().map(|c| (c, false)).collect();
    let mut noted = Vec::new();
    for i in 0..code.len() {
        if !code[i..].starts_with(&opening) {
            continue;
        }
        let Some(end) = past_group(code, i + 1) else {
            noted.push(line_at(code, i));
            continue;
        };
        let text: String = code[i..end]
            .iter()
            .map(|&(c, literal)| if literal { ' ' } else { c })
            .collect();
        let names_test = text.split(|c: char| !is_identifier(c)).any(|w| w == "test");
        if names_test && (!at_item_position(code, i) || past_marked_item(code, end) == end) {
            noted.push(line_at(code, skip_whitespace(code, end)));
        }
    }
    noted
}

/// `code` without the items marked exactly `#[cfg(test)]` that the scan
/// measured (the marker is always dropped), and the text of the line
/// each kept test-only thing starts on: for each exact marker whose
/// thing it kept, and for each other `cfg` naming `test` on a thing it
/// would keep ([`kept_test_cfgs`]). Texts, not line numbers, since a
/// block comment joins lines and a number counted in the kept code
/// could be wrong.
pub(super) fn without_test_items_noting(code: &[(char, bool)]) -> (Code, Vec<String>) {
    let marker: Code = "#[cfg(test)]".chars().map(|c| (c, false)).collect();
    let (mut kept, mut noted) = (Code::new(), Vec::new());
    let mut i = 0;
    while i < code.len() {
        if !code[i..].starts_with(&marker) {
            kept.push(code[i]);
            i += 1;
            continue;
        }
        let marked_from = i + marker.len();
        i = if at_item_position(code, i) {
            past_marked_item(code, marked_from)
        } else {
            marked_from
        };
        if i == marked_from {
            noted.push(line_at(code, skip_whitespace(code, marked_from)));
        }
    }
    noted.extend(kept_test_cfgs(&kept));
    (kept, noted)
}

/// `code` without the items marked exactly `#[cfg(test)]` that the scan
/// measured; see [`without_test_items_noting`].
pub(super) fn without_test_items(code: &[(char, bool)]) -> Code {
    without_test_items_noting(code).0
}
