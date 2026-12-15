use std::{ops::Range, path::Path};

pub const COLOR: u32 = 0xcf8e6d;
pub const MAX_PER_LINE: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Rust,
    JavaScript,
    TypeScript,
    Python,
    Java,
    CSharp,
    C,
    Cpp,
    Go,
    Php,
    Sql,
    Shell,
    PowerShell,
    Kotlin,
    Ruby,
    Swift,
    Lua,
}

impl Language {
    pub fn for_path(path: &Path) -> Option<Self> {
        use Language::*;
        let extension = path.extension().and_then(|ext| ext.to_str());
        if extension == Some("C") {
            return Some(Cpp);
        }
        let languages: &[(&[&str], Language)] = &[
            (&["rs"], Rust),
            (&["js", "jsx", "mjs", "cjs"], JavaScript),
            (&["ts", "tsx", "mts", "cts"], TypeScript),
            (&["py", "pyi", "pyw"], Python),
            (&["java"], Java),
            (&["cs", "csx"], CSharp),
            (&["c"], C),
            (
                &["cc", "cpp", "cxx", "c++", "h", "hh", "hpp", "hxx", "inl"],
                Cpp,
            ),
            (&["go"], Go),
            (&["php", "phtml"], Php),
            (&["sql"], Sql),
            (&["sh", "bash", "zsh", "ksh"], Shell),
            (&["ps1", "psm1", "psd1"], PowerShell),
            (&["kt", "kts"], Kotlin),
            (&["rb", "rake", "gemspec"], Ruby),
            (&["swift"], Swift),
            (&["lua"], Lua),
        ];
        if let Some(language) = extension.and_then(|extension| {
            languages.iter().find_map(|(extensions, language)| {
                extensions
                    .iter()
                    .any(|ext| ext.eq_ignore_ascii_case(extension))
                    .then_some(*language)
            })
        }) {
            return Some(language);
        }
        match path.file_name()?.to_str()? {
            ".bashrc" | ".bash_profile" | ".zshrc" | ".zprofile" | ".profile" => Some(Shell),
            "Gemfile" | "Rakefile" => Some(Ruby),
            _ => None,
        }
    }

    /// Scan one rendered line. The iterator borrows its text and retains no tokens.
    pub fn ranges(self, line: &str) -> impl Iterator<Item = Range<usize>> + '_ {
        let bytes = line.as_bytes();
        let mut index = 0;
        std::iter::from_fn(move || {
            while index < bytes.len() {
                let start = index;
                let remaining = &bytes[index..];
                let byte = remaining[0];
                if self.line_comment(remaining) {
                    index = bytes.len();
                } else if let Some((width, close)) = self.block_comment(remaining) {
                    index += width;
                    index = bytes[index..]
                        .windows(close.len())
                        .position(|window| window == close)
                        .map_or(bytes.len(), |end| index + end + close.len());
                } else if self == Self::Rust
                    && let Some(end) = rust_literal_end(remaining)
                {
                    index += end;
                } else if self.quote(byte) {
                    index = end_quote(bytes, index, byte);
                } else if self.identifier_byte(byte) {
                    index += 1;
                    while index < bytes.len() && self.identifier_byte(bytes[index]) {
                        index += 1;
                    }
                    if byte.is_ascii_alphabetic() || byte == b'_' {
                        let word = &line[start..index];
                        if self.is_keyword(word) {
                            return Some(start..index);
                        }
                    }
                } else {
                    index += 1;
                }
            }
            None
        })
        .take(MAX_PER_LINE)
    }

    fn identifier_byte(self, byte: u8) -> bool {
        byte.is_ascii_alphanumeric()
            || byte == b'_'
            || !byte.is_ascii()
            || (byte == b'$'
                && matches!(
                    self,
                    Self::JavaScript
                        | Self::TypeScript
                        | Self::Java
                        | Self::Php
                        | Self::Shell
                        | Self::PowerShell
                ))
            || (byte == b'@' && self == Self::CSharp)
    }

    fn line_comment(self, bytes: &[u8]) -> bool {
        match self {
            Self::Python | Self::Shell | Self::PowerShell | Self::Ruby => bytes[0] == b'#',
            Self::Sql => bytes.starts_with(b"--"),
            Self::Lua => bytes.starts_with(b"--") && !bytes.starts_with(b"--[["),
            Self::Php => bytes[0] == b'#' || bytes.starts_with(b"//"),
            _ => bytes.starts_with(b"//"),
        }
    }

    fn block_comment(self, bytes: &[u8]) -> Option<(usize, &'static [u8])> {
        let (open, close): (&[u8], &'static [u8]) = match self {
            Self::PowerShell => (b"<#", b"#>"),
            Self::Lua => (b"--[[", b"]]"),
            Self::Python | Self::Shell | Self::Ruby => return None,
            _ => (b"/*", b"*/"),
        };
        bytes.starts_with(open).then_some((open.len(), close))
    }

    fn quote(self, byte: u8) -> bool {
        (self != Self::Rust && matches!(byte, b'\'' | b'"'))
            || (byte == b'`'
                && matches!(
                    self,
                    Self::JavaScript
                        | Self::TypeScript
                        | Self::Go
                        | Self::Shell
                        | Self::Php
                        | Self::Sql
                ))
    }

    fn is_keyword(self, word: &str) -> bool {
        let contains = |words: &[&str]| {
            if matches!(self, Self::Php | Self::Sql | Self::PowerShell) {
                words
                    .binary_search_by(|keyword| {
                        keyword
                            .bytes()
                            .cmp(word.bytes().map(|byte| byte.to_ascii_lowercase()))
                    })
                    .is_ok()
            } else {
                words.binary_search(&word).is_ok()
            }
        };
        contains(self.words()) || (self == Self::TypeScript && contains(JS))
    }

    fn words(self) -> &'static [&'static str] {
        match self {
            Self::Rust => RUST,
            Self::JavaScript => JS,
            Self::TypeScript => TS,
            Self::Python => PYTHON,
            Self::Java => JAVA,
            Self::CSharp => CSHARP,
            Self::C => C,
            Self::Cpp => CPP,
            Self::Go => GO,
            Self::Php => PHP,
            Self::Sql => SQL,
            Self::Shell => SHELL,
            Self::PowerShell => POWERSHELL,
            Self::Kotlin => KOTLIN,
            Self::Ruby => RUBY,
            Self::Swift => SWIFT,
            Self::Lua => LUA,
        }
    }
}

// A Rust lifetime, raw identifier, or literal must not be split into keywords.
pub(crate) fn rust_literal_end(bytes: &[u8]) -> Option<usize> {
    if bytes.first() == Some(&b'\'') {
        let tail = &bytes[1..];
        if tail.first() == Some(&b'\\') {
            return Some(end_quote(bytes, 0, b'\''));
        }
        let scalar_len = 1 + tail
            .get(1..)
            .unwrap_or_default()
            .iter()
            .take_while(|byte| **byte & 0xc0 == 0x80)
            .count();
        return if tail.get(scalar_len) == Some(&b'\'') {
            Some(scalar_len + 2)
        } else {
            Some(
                1 + tail
                    .iter()
                    .take_while(|byte| Language::Rust.identifier_byte(**byte))
                    .count(),
            )
        };
    }
    let prefix = usize::from(matches!(bytes.first(), Some(b'b' | b'c')));
    let rest = bytes.get(prefix..)?;
    if rest.first() == Some(&b'"') {
        return Some(end_quote(bytes, prefix, b'"'));
    }
    let raw = rest.strip_prefix(b"r")?;
    let hashes = raw.iter().take_while(|&&byte| byte == b'#').count();
    if raw.get(hashes) == Some(&b'"') {
        let start = prefix + hashes + 2;
        let delimiter = &raw[..hashes];
        return Some(
            bytes[start..]
                .iter()
                .enumerate()
                .find(|&(offset, byte)| {
                    *byte == b'"' && bytes[start + offset + 1..].starts_with(delimiter)
                })
                .map_or(bytes.len(), |(offset, _)| start + offset + 1 + hashes),
        );
    }
    if prefix == 0 && hashes == 1 {
        return Some(
            2 + raw[1..]
                .iter()
                .take_while(|byte| Language::Rust.identifier_byte(**byte))
                .count(),
        );
    }
    None
}

fn end_quote(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            byte if byte == quote => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
}

#[rustfmt::skip]
const RUST: &[&str] = &[
    "Self", "abstract", "as", "async", "await", "become", "box", "break", "const", "continue",
    "crate", "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if",
    "impl", "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv",
    "pub", "ref", "return", "self", "static", "struct", "super", "trait", "true", "try", "type",
    "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

#[rustfmt::skip]
const JS: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger",
    "default", "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for",
    "function", "if", "import", "in", "instanceof", "let", "new", "null", "return", "super",
    "switch", "this", "throw", "true", "try", "typeof", "var", "void", "while", "with", "yield",
];

#[rustfmt::skip]
const TS: &[&str] = &[
    "abstract", "any", "asserts", "boolean", "declare", "implements", "infer", "interface",
    "is", "keyof", "never", "number", "object", "override", "private", "protected", "public",
    "readonly", "satisfies", "string", "symbol", "type", "unknown",
];

#[rustfmt::skip]
const PYTHON: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
    "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global",
    "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
    "try", "while", "with", "yield",
];

#[rustfmt::skip]
const JAVA: &[&str] = &[
    "abstract", "assert", "boolean", "break", "byte", "case", "catch", "char", "class", "const",
    "continue", "default", "do", "double", "else", "enum", "extends", "false", "final",
    "finally", "float", "for", "goto", "if", "implements", "import", "instanceof", "int",
    "interface", "long", "native", "new", "null", "package", "private", "protected", "public",
    "record", "return", "sealed", "short", "static", "strictfp", "super", "switch",
    "synchronized", "this", "throw", "throws", "transient", "true", "try", "var", "void",
    "volatile", "while", "yield",
];

#[rustfmt::skip]
const CSHARP: &[&str] = &[
    "abstract", "as", "async", "await", "base", "bool", "break", "byte", "case", "catch",
    "char", "checked", "class", "const", "continue", "decimal", "default", "delegate", "do",
    "double", "else", "enum", "event", "explicit", "extern", "false", "finally", "fixed",
    "float", "for", "foreach", "goto", "if", "implicit", "in", "int", "interface", "internal",
    "is", "lock", "long", "namespace", "new", "null", "object", "operator", "out", "override",
    "params", "private", "protected", "public", "readonly", "record", "ref", "return", "sbyte",
    "sealed", "short", "sizeof", "stackalloc", "static", "string", "struct", "switch", "this",
    "throw", "true", "try", "typeof", "uint", "ulong", "unchecked", "unsafe", "ushort", "using",
    "var", "virtual", "void", "volatile", "while", "yield",
];

#[rustfmt::skip]
const C: &[&str] = &[
    "_Alignas", "_Alignof", "_Atomic", "_Bool", "_Complex", "_Generic", "_Imaginary",
    "_Noreturn", "_Static_assert", "_Thread_local", "alignas", "alignof", "auto", "bool",
    "break", "case", "char", "const", "constexpr", "continue", "default", "do", "double",
    "else", "enum", "extern", "false", "float", "for", "goto", "if", "inline", "int", "long",
    "nullptr", "register", "restrict", "return", "short", "signed", "sizeof", "static",
    "static_assert", "struct", "switch", "thread_local", "true", "typedef", "typeof",
    "typeof_unqual", "union", "unsigned", "void", "volatile", "while",
];

#[rustfmt::skip]
const CPP: &[&str] = &[
    "alignas", "alignof", "and", "and_eq", "asm", "auto", "bitand", "bitor", "bool", "break",
    "case", "catch", "char", "char16_t", "char32_t", "char8_t", "class", "co_await",
    "co_return", "co_yield", "compl", "concept", "const", "const_cast", "consteval",
    "constexpr", "constinit", "continue", "decltype", "default", "delete", "do", "double",
    "dynamic_cast", "else", "enum", "explicit", "export", "extern", "false", "float", "for",
    "friend", "goto", "if", "inline", "int", "long", "mutable", "namespace", "new", "noexcept",
    "not", "not_eq", "nullptr", "operator", "or", "or_eq", "private", "protected", "public",
    "register", "reinterpret_cast", "requires", "return", "short", "signed", "sizeof", "static",
    "static_assert", "static_cast", "struct", "switch", "template", "this", "thread_local",
    "throw", "true", "try", "typedef", "typeid", "typename", "union", "unsigned", "using",
    "virtual", "void", "volatile", "wchar_t", "while", "xor", "xor_eq",
];

#[rustfmt::skip]
const GO: &[&str] = &[
    "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough",
    "for", "func", "go", "goto", "if", "import", "interface", "map", "package", "range",
    "return", "select", "struct", "switch", "type", "var",
];

#[rustfmt::skip]
const PHP: &[&str] = &[
    "abstract", "and", "array", "as", "break", "callable", "case", "catch", "class", "clone",
    "const", "continue", "declare", "default", "die", "do", "echo", "else", "elseif", "empty",
    "enddeclare", "endfor", "endforeach", "endif", "endswitch", "endwhile", "enum", "eval",
    "exit", "extends", "false", "final", "finally", "fn", "for", "foreach", "function",
    "global", "goto", "if", "implements", "include", "include_once", "instanceof", "insteadof",
    "interface", "isset", "list", "match", "namespace", "new", "null", "or", "print", "private",
    "protected", "public", "readonly", "require", "require_once", "return", "static", "switch",
    "throw", "trait", "true", "try", "unset", "use", "var", "while", "xor", "yield",
];

#[rustfmt::skip]
const SQL: &[&str] = &[
    "add", "all", "alter", "and", "any", "as", "asc", "begin", "between", "by", "case", "check",
    "column", "commit", "constraint", "create", "cross", "database", "default", "delete",
    "desc", "distinct", "drop", "else", "end", "except", "exists", "false", "fetch", "for",
    "foreign", "from", "full", "grant", "group", "having", "in", "index", "inner", "insert",
    "intersect", "into", "is", "join", "left", "like", "limit", "natural", "not", "null",
    "offset", "on", "or", "order", "outer", "primary", "references", "revoke", "right",
    "rollback", "select", "set", "table", "then", "transaction", "true", "truncate", "union",
    "unique", "update", "using", "values", "view", "when", "where", "with",
];

#[rustfmt::skip]
const SHELL: &[&str] = &[
    "case", "coproc", "do", "done", "elif", "else", "esac", "fi", "for", "function", "if", "in",
    "select", "then", "time", "until", "while",
];

#[rustfmt::skip]
const POWERSHELL: &[&str] = &[
    "begin", "break", "catch", "class", "continue", "data", "define", "do", "dynamicparam",
    "else", "elseif", "end", "enum", "exit", "filter", "finally", "for", "foreach", "from",
    "function", "if", "in", "param", "process", "return", "switch", "throw", "trap", "try",
    "until", "using", "var", "while", "workflow",
];

#[rustfmt::skip]
const KOTLIN: &[&str] = &[
    "as", "break", "by", "catch", "class", "companion", "const", "constructor", "continue",
    "data", "do", "else", "enum", "false", "finally", "for", "fun", "if", "import", "in",
    "init", "interface", "internal", "is", "lateinit", "null", "object", "open", "out",
    "override", "package", "private", "protected", "public", "return", "sealed", "super",
    "suspend", "this", "throw", "true", "try", "typealias", "val", "var", "when", "while",
];

#[rustfmt::skip]
const RUBY: &[&str] = &[
    "BEGIN", "END", "alias", "and", "begin", "break", "case", "class", "def", "defined", "do",
    "else", "elsif", "end", "ensure", "false", "for", "if", "in", "module", "next", "nil",
    "not", "or", "redo", "rescue", "retry", "return", "self", "super", "then", "true", "undef",
    "unless", "until", "when", "while", "yield",
];

#[rustfmt::skip]
const SWIFT: &[&str] = &[
    "actor", "any", "as", "associatedtype", "async", "await", "break", "case", "catch", "class",
    "continue", "default", "defer", "deinit", "do", "else", "enum", "extension", "fallthrough",
    "false", "fileprivate", "for", "func", "guard", "if", "import", "in", "init", "inout",
    "internal", "is", "let", "mutating", "nil", "nonmutating", "open", "operator", "private",
    "protocol", "public", "repeat", "rethrows", "return", "self", "some", "static", "struct",
    "subscript", "super", "switch", "throw", "throws", "true", "try", "typealias", "var",
    "where", "while",
];

#[rustfmt::skip]
const LUA: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if",
    "in", "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn highlighted(language: Language, line: &str) -> Vec<&str> {
        language.ranges(line).map(|range| &line[range]).collect()
    }

    #[test]
    fn recognizes_keywords_from_each_supported_file_type() {
        use Language::*;
        for (path, language, keyword) in [
            ("lib.rs", Rust, "unsafe"),
            ("main.JSX", JavaScript, "function"),
            ("main.cts", TypeScript, "readonly"),
            ("main.pyi", Python, "def"),
            ("Main.java", Java, "synchronized"),
            ("main.cs", CSharp, "namespace"),
            ("main.c", C, "_Static_assert"),
            ("header.hpp", Cpp, "constexpr"),
            ("main.go", Go, "defer"),
            ("main.php", Php, "FUNCTION"),
            ("query.SQL", Sql, "SELECT"),
            (".bashrc", Shell, "esac"),
            ("module.psm1", PowerShell, "Param"),
            ("build.kts", Kotlin, "fun"),
            ("Gemfile", Ruby, "yield"),
            ("main.swift", Swift, "guard"),
            ("main.lua", Lua, "local"),
        ] {
            assert_eq!(Language::for_path(Path::new(path)), Some(language));
            assert_eq!(highlighted(language, keyword), [keyword]);
            assert!(language.words().windows(2).all(|pair| pair[0] < pair[1]));
        }
        assert_eq!(Language::for_path(Path::new("notes.txt")), None);
    }

    #[test]
    fn skips_strings_comments_and_partial_identifiers() {
        assert_eq!(
            highlighted(
                Language::TypeScript,
                "const $return = `if`; /* let */ return value; // throw"
            ),
            ["const", "return"]
        );
        assert_eq!(
            highlighted(
                Language::Python,
                "def якщо_if(if_json, ifé, quoted='return'): # pass"
            ),
            ["def"]
        );
        assert_eq!(
            highlighted(Language::CSharp, "@class = \"return\"; return;"),
            ["return"]
        );
        assert_eq!(
            highlighted(Language::Sql, "SeLeCT 'FROM' FrOM table_name -- WHERE"),
            ["SeLeCT", "FrOM"]
        );
        assert_eq!(
            highlighted(Language::Lua, "local a --[[ return ]] return a"),
            ["local", "return"]
        );
        assert_eq!(highlighted(Language::Python, "DEF False false"), ["False"]);
        assert_eq!(
            highlighted(
                Language::Rust,
                "fn f<'static>() { let r#type = r##\"if \" else\"##; return; }"
            ),
            ["fn", "let", "return"]
        );
    }

    #[test]
    fn dense_lines_have_a_fixed_span_budget() {
        let text = "if ".repeat(MAX_PER_LINE + 20);
        assert_eq!(Language::C.ranges(&text).count(), MAX_PER_LINE);
        assert_eq!(std::mem::size_of::<Option<Language>>(), 1);
    }
}
