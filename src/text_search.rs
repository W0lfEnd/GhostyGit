use regex::{Regex, RegexBuilder};
use std::borrow::Cow;
use std::ops::Range;

#[derive(Clone)]
pub struct Matcher {
    expression: Regex,
    regex: bool,
    preserve_case: bool,
    single_line_literal: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Options {
    pub match_case: bool,
    pub whole_words: bool,
    pub regex: bool,
}

impl Options {
    pub fn compile(self, query: &str) -> Result<Option<Matcher>, &'static str> {
        if query.is_empty() {
            return Ok(None);
        }
        if query.len() > 4096 {
            return Err("Search text is too long");
        }
        let single_line_literal = !self.regex && !query.contains(['\r', '\n']);
        let query = if self.regex {
            Cow::Borrowed(query)
        } else {
            Cow::Owned(regex::escape(query))
        };
        let pattern = if self.whole_words && !self.regex {
            Cow::Owned(format!(r"\b(?:{query})\b"))
        } else {
            query
        };
        let expression = RegexBuilder::new(&pattern)
            .case_insensitive(!self.match_case)
            .multi_line(self.regex)
            .build()
            .map_err(|_| "Invalid regular expression")?;
        Ok(Some(Matcher {
            expression,
            regex: self.regex,
            preserve_case: false,
            single_line_literal,
        }))
    }
}

impl Matcher {
    pub(crate) fn is_raw_miss(&self, text: &str) -> bool {
        self.single_line_literal && !self.expression.is_match(text)
    }

    pub fn with_preserve_case(mut self, preserve_case: bool) -> Self {
        self.preserve_case = preserve_case && !self.regex;
        self
    }

    pub fn ranges<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        self.expression.find_iter(text).map(|hit| hit.range())
    }

    pub fn next(&self, text: &str, from: usize) -> Option<Range<usize>> {
        self.expression
            .find_at(text, from)
            .or_else(|| self.expression.find(text))
            .map(|hit| hit.range())
    }

    pub fn previous(&self, text: &str, from: usize) -> Option<Range<usize>> {
        let mut first = None;
        let mut last = None;
        for range in self.ranges(text) {
            if range.end <= from {
                first = Some(range.clone());
            } else if first.is_some() {
                break;
            }
            last = Some(range);
        }
        first.or(last)
    }

    pub fn matches_at(&self, text: &str, range: &Range<usize>) -> bool {
        text.get(range.clone()).is_some()
            && self
                .expression
                .find_at(text, range.start)
                .is_some_and(|found| found.range() == *range)
    }

    pub fn replacement<'a>(
        &self,
        text: &str,
        range: &Range<usize>,
        replacement: &'a str,
        limit: usize,
    ) -> Option<Cow<'a, str>> {
        if self.preserve_case {
            let original = text.get(range.clone())?;
            let letters = || original.chars().filter(|letter| letter.is_alphabetic());
            let mapped = if letters().next().is_none() {
                Cow::Borrowed(replacement)
            } else if letters().all(char::is_uppercase) {
                Cow::Owned(replacement.to_uppercase())
            } else if letters().all(char::is_lowercase) {
                Cow::Owned(replacement.to_lowercase())
            } else if letters().skip(1).all(char::is_lowercase)
                && let Some(first) = replacement.chars().next()
            {
                Cow::Owned(
                    first
                        .to_uppercase()
                        .chain(
                            replacement[first.len_utf8()..]
                                .chars()
                                .flat_map(char::to_lowercase),
                        )
                        .collect(),
                )
            } else {
                Cow::Borrowed(replacement)
            };
            return (mapped.len() <= limit).then_some(mapped);
        }
        if !self.regex || !replacement.contains('$') {
            return (replacement.len() <= limit).then_some(Cow::Borrowed(replacement));
        }
        let captures = self.expression.captures_at(text, range.start)?;
        if captures.get(0)?.range() != *range {
            return None;
        }
        let mut expanded = String::new();
        let mut rest = replacement;
        while let Some((before, after)) = rest.split_once('$') {
            if !push_bounded(&mut expanded, before, limit) {
                return None;
            }
            let Some((value, next)) = capture_reference(after, &captures, &self.expression).ok()?
            else {
                if !push_bounded(&mut expanded, "$", limit) {
                    return None;
                }
                rest = after;
                continue;
            };
            if !push_bounded(&mut expanded, value, limit) {
                return None;
            }
            rest = next;
        }
        push_bounded(&mut expanded, rest, limit).then_some(Cow::Owned(expanded))
    }

    pub fn replace_ranges(
        &self,
        text: &str,
        ranges: impl IntoIterator<Item = Range<usize>>,
        replacement: &str,
        limit: usize,
    ) -> Option<String> {
        let mut output = String::new();
        let mut offset = 0;
        for range in ranges {
            if !push_bounded(&mut output, text.get(offset..range.start)?, limit)
                || text.get(range.clone()).is_none()
            {
                return None;
            }
            let value = self.replacement(text, &range, replacement, limit - output.len())?;
            output.push_str(&value);
            offset = range.end;
        }
        push_bounded(&mut output, text.get(offset..)?, limit).then_some(output)
    }
}

fn capture_reference<'a, 'b>(
    value: &'a str,
    captures: &regex::Captures<'b>,
    expression: &Regex,
) -> Result<Option<(&'b str, &'a str)>, ()> {
    if let Some(rest) = value.strip_prefix('$') {
        return Ok(Some(("$", rest)));
    }
    let (index, rest) = if let Some(braced) = value.strip_prefix('{') {
        let (name, rest) = braced.split_once('}').ok_or(())?;
        let index = name
            .parse::<usize>()
            .ok()
            .or_else(|| {
                expression
                    .capture_names()
                    .position(|candidate| candidate == Some(name))
            })
            .ok_or(())?;
        (index, rest)
    } else {
        if !value.starts_with(|character: char| character.is_ascii_digit()) {
            return Ok(None);
        }
        let mut end = 0;
        let mut index = 0;
        for digit in value.bytes().take_while(u8::is_ascii_digit) {
            let next = index * 10 + usize::from(digit - b'0');
            if next >= captures.len() {
                break;
            }
            end += 1;
            index = next;
        }
        if end == 0 {
            return Err(());
        }
        (index, &value[end..])
    };
    if index >= captures.len() {
        return Err(());
    }
    Ok(Some((
        captures.get(index).map_or("", |found| found.as_str()),
        rest,
    )))
}

fn push_bounded(output: &mut String, value: &str, limit: usize) -> bool {
    if value.len() > limit.saturating_sub(output.len()) {
        return false;
    }
    output.push_str(value);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_unicode_matches_wrap_and_replacements_stay_literal() {
        let needle = Options::default().compile("ї.").unwrap().unwrap();
        let source = "Ї. sample ї. їx";
        let ranges: Vec<_> = needle.ranges(source).collect();
        assert_eq!(ranges, [0..3, 11..14]);
        assert_eq!(needle.next(source, 14), Some(0..3));
        assert_eq!(needle.previous(source, 0), Some(11..14));
        assert_eq!(needle.previous(source, 11), Some(0..3));
        assert_eq!(
            needle.replace_ranges(source, ranges, "$1", 100).as_deref(),
            Some("$1 sample $1 їx")
        );
        assert!(
            needle
                .replace_ranges(source, needle.ranges(source), "long", 5)
                .is_none()
        );
    }

    #[test]
    fn whole_words_and_regex_capture_replacement_use_the_selected_mode() {
        let words = Options {
            whole_words: true,
            ..Options::default()
        }
        .compile("word")
        .unwrap()
        .unwrap();
        assert!(
            words
                .ranges("WORD word_suffix password")
                .eq(std::iter::once(0..4))
        );
        let options = Options {
            regex: true,
            ..Options::default()
        };
        assert!(options.compile("(").is_err());
        let pattern = options.compile(r"(?<item>\w+)=(\d+)").unwrap().unwrap();
        let text = "first=23 second=45";
        assert_eq!(
            pattern
                .replace_ranges(text, pattern.ranges(text), "[$2:${item}:$$]", 40)
                .as_deref(),
            Some("[23:first:$] [45:second:$]")
        );
        assert!(
            pattern
                .replace_ranges(text, pattern.ranges(text), "${item}${item}${item}", 10)
                .is_none()
        );
        assert_eq!(
            pattern
                .replace_ranges(text, pattern.ranges(text), "$1_$2", 40)
                .as_deref(),
            Some("first_23 second_45")
        );
        assert!(
            pattern
                .replace_ranges(text, pattern.ranges(text), "${unknown}", 40)
                .is_none()
        );
    }
}
