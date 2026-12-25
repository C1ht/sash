// SPDX-License-Identifier: Apache-2.0

//! The `Exec` key: quoting rules and field codes, turned into an argument vector.
//! Nothing here goes through a shell and nothing looks at PATH.

use std::fmt;

use super::ParseError;

/// Characters that must be quoted in an argument (Desktop Entry Specification, "The Exec
/// key"). Space and tab separate arguments outside quotes; the rest make the entry invalid
/// when they appear unquoted.
const RESERVED: &str = "\"'\\><~|&;$*?#()`";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Code {
    /// `%f`: one file.
    File,
    /// `%F`: a list of files.
    Files,
    /// `%u`: one URL.
    Url,
    /// `%U`: a list of URLs.
    Urls,
    /// `%i`: `--icon <Icon>`.
    Icon,
    /// `%c`: the translated name.
    Name,
    /// `%k`: the location of the desktop file.
    Path,
    /// A deprecated code (`%d %D %n %N %v %m`): removed.
    Removed,
}

#[derive(Clone, PartialEq, Eq)]
enum Part {
    Lit(String),
    Code(Code),
}

/// What a command does with files given to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    Nothing,
    One,
    Many,
}

/// A parsed `Exec` value: arguments made of literal text and field codes. There is no
/// `Debug` output of the content (it comes from a file).
#[derive(Clone, PartialEq, Eq)]
pub struct Exec {
    args: Vec<Vec<Part>>,
}

impl fmt::Debug for Exec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Exec")
            .field("args", &self.args.len())
            .finish_non_exhaustive()
    }
}

impl Exec {
    /// Parse an `Exec` string that is already unescaped (the `\\` -> `\` level of the
    /// string value is done by the caller). Invalid quoting, a reserved character outside
    /// quotes, an unknown field code, a control character or an empty program is an error.
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        let mut args: Vec<Vec<Part>> = Vec::new();
        let mut parts: Vec<Part> = Vec::new();
        let mut lit = String::new();
        let mut in_arg = false;
        let mut quoted = false;
        let mut chars = text.chars();

        fn end_arg(args: &mut Vec<Vec<Part>>, parts: &mut Vec<Part>, lit: &mut String) {
            if !lit.is_empty() {
                parts.push(Part::Lit(std::mem::take(lit)));
            }
            let mut done = std::mem::take(parts);
            if done.is_empty() {
                // A quoted empty string is an empty argument.
                done.push(Part::Lit(String::new()));
            }
            args.push(done);
        }

        while let Some(c) = chars.next() {
            if c.is_control() && c != '\t' {
                return Err(ParseError::InvalidExec);
            }
            if c == '%' {
                let code = match chars.next() {
                    Some('%') => {
                        lit.push('%');
                        in_arg = true;
                        continue;
                    }
                    Some('f') => Code::File,
                    Some('F') => Code::Files,
                    Some('u') => Code::Url,
                    Some('U') => Code::Urls,
                    Some('i') => Code::Icon,
                    Some('c') => Code::Name,
                    Some('k') => Code::Path,
                    Some('d' | 'D' | 'n' | 'N' | 'v' | 'm') => Code::Removed,
                    _ => return Err(ParseError::InvalidExec),
                };
                if !lit.is_empty() {
                    parts.push(Part::Lit(std::mem::take(&mut lit)));
                }
                parts.push(Part::Code(code));
                in_arg = true;
            } else if quoted {
                match c {
                    '"' => quoted = false,
                    '\\' => match chars.next() {
                        Some(n @ ('"' | '`' | '$' | '\\')) => lit.push(n),
                        _ => return Err(ParseError::InvalidExec),
                    },
                    c => lit.push(c),
                }
            } else {
                match c {
                    ' ' | '\t' => {
                        if in_arg {
                            end_arg(&mut args, &mut parts, &mut lit);
                            in_arg = false;
                        }
                    }
                    '"' => {
                        quoted = true;
                        in_arg = true;
                    }
                    c if RESERVED.contains(c) => return Err(ParseError::InvalidExec),
                    c => {
                        lit.push(c);
                        in_arg = true;
                    }
                }
            }
        }
        if quoted {
            return Err(ParseError::InvalidExec);
        }
        if in_arg {
            end_arg(&mut args, &mut parts, &mut lit);
        }
        // The program: plain literal text, not empty.
        match args.first().map(Vec::as_slice) {
            Some([Part::Lit(p)]) if !p.is_empty() => {}
            _ => return Err(ParseError::InvalidExec),
        }
        Ok(Self { args })
    }

    /// The program: the first argument, plain literal text (parse guarantees it).
    pub fn program(&self) -> &str {
        match self.args.first().map(Vec::as_slice) {
            Some([Part::Lit(p)]) => p,
            _ => "",
        }
    }

    /// How many files or addresses the command takes.
    pub fn takes(&self) -> Takes {
        let codes = || {
            self.args.iter().flatten().filter_map(|p| match p {
                Part::Code(code) => Some(code),
                Part::Lit(_) => None,
            })
        };
        if codes().any(|c| matches!(c, Code::Files | Code::Urls)) {
            Takes::Many
        } else if codes().any(|c| matches!(c, Code::File | Code::Url)) {
            Takes::One
        } else {
            Takes::Nothing
        }
    }

    /// Build the argument vector. `files` are paths or URLs, as the caller decides; with
    /// none, the file codes vanish (an argument made of nothing else disappears). `%f` and
    /// `%u` take the first one. `%F` and `%U` standing alone as an argument take them all;
    /// inside a longer argument they act like `%f` and `%u`. `%i` alone gives
    /// `--icon <icon>` when an icon is set; inside a longer argument it is the icon name.
    /// `name` is for `%c`, `path` (the desktop file's location) for `%k`.
    pub fn argv(
        &self,
        files: &[&str],
        icon: Option<&str>,
        name: &str,
        path: Option<&str>,
    ) -> Vec<String> {
        let icon = icon.filter(|i| !i.is_empty());
        let mut out = Vec::new();
        for arg in &self.args {
            if let [Part::Code(code)] = arg.as_slice() {
                match code {
                    Code::Files | Code::Urls => out.extend(files.iter().map(|f| (*f).to_owned())),
                    Code::File | Code::Url => out.extend(files.first().map(|f| (*f).to_owned())),
                    Code::Icon => {
                        if let Some(i) = icon {
                            out.push("--icon".to_owned());
                            out.push(i.to_owned());
                        }
                    }
                    Code::Name => {
                        if !name.is_empty() {
                            out.push(name.to_owned());
                        }
                    }
                    Code::Path => out.extend(path.filter(|p| !p.is_empty()).map(str::to_owned)),
                    Code::Removed => {}
                }
                continue;
            }
            let mut text = String::new();
            for part in arg {
                match part {
                    Part::Lit(s) => text.push_str(s),
                    Part::Code(Code::File | Code::Files | Code::Url | Code::Urls) => {
                        text.push_str(files.first().copied().unwrap_or(""));
                    }
                    Part::Code(Code::Icon) => text.push_str(icon.unwrap_or("")),
                    Part::Code(Code::Name) => text.push_str(name),
                    Part::Code(Code::Path) => text.push_str(path.unwrap_or("")),
                    Part::Code(Code::Removed) => {}
                }
            }
            out.push(text);
        }
        out
    }

    /// Quote one argument so that parsing gives it back: double quotes, with `"`, `` ` ``,
    /// `$` and `\` escaped and `%` doubled.
    pub fn quote_arg(arg: &str) -> String {
        let mut out = String::with_capacity(arg.len() + 2);
        out.push('"');
        for c in arg.chars() {
            match c {
                '"' | '`' | '$' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                '%' => out.push_str("%%"),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn run(text: &str, files: &[&str], icon: Option<&str>) -> Option<Vec<String>> {
        Exec::parse(text)
            .ok()
            .map(|e| e.argv(files, icon, "My App", Some("/x/app.desktop")))
    }

    fn v(items: &[&str]) -> Option<Vec<String>> {
        Some(items.iter().map(|s| (*s).to_owned()).collect())
    }

    #[test]
    fn how_many_files_a_command_takes() {
        for (exec, takes) in [
            ("foo", Takes::Nothing),
            ("foo %i %c", Takes::Nothing),
            ("foo %f", Takes::One),
            ("foo --open=%u", Takes::One),
            ("foo %F", Takes::Many),
            ("foo %u %U", Takes::Many),
        ] {
            assert_eq!(Exec::parse(exec).unwrap().takes(), takes, "{exec}");
        }
    }

    #[test]
    fn exec_table() {
        let none: &[&str] = &[];
        let one: &[&str] = &["/a b"];
        let two: &[&str] = &["/a", "/b"];
        #[allow(clippy::type_complexity)]
        let cases: Vec<(&str, &[&str], Option<&str>, Option<Vec<String>>)> = vec![
            ("foo", none, None, v(&["foo"])),
            ("foo a  b", none, None, v(&["foo", "a", "b"])),
            ("  foo\ta ", none, None, v(&["foo", "a"])),
            (r#"foo "a b""#, none, None, v(&["foo", "a b"])),
            (r#""my prog" x"#, none, None, v(&["my prog", "x"])),
            (r#"foo "a\"b""#, none, None, v(&["foo", "a\"b"])),
            (r#"foo "a\\b""#, none, None, v(&["foo", "a\\b"])),
            (r#"foo "\$HOME""#, none, None, v(&["foo", "$HOME"])),
            (r#"foo "\`x\`""#, none, None, v(&["foo", "`x`"])),
            (r#"foo a"b c"d"#, none, None, v(&["foo", "ab cd"])),
            (r#"foo """#, none, None, v(&["foo", ""])),
            ("foo %f", none, None, v(&["foo"])),
            ("foo %f", one, None, v(&["foo", "/a b"])),
            ("foo %f", two, None, v(&["foo", "/a"])),
            ("foo %u", one, None, v(&["foo", "/a b"])),
            ("foo %F", none, None, v(&["foo"])),
            ("foo %F", one, None, v(&["foo", "/a b"])),
            ("foo %F", two, None, v(&["foo", "/a", "/b"])),
            ("foo %U", two, None, v(&["foo", "/a", "/b"])),
            ("foo --file=%f", none, None, v(&["foo", "--file="])),
            ("foo --file=%f", two, None, v(&["foo", "--file=/a"])),
            ("foo %i", none, None, v(&["foo"])),
            ("foo %i", none, Some(""), v(&["foo"])),
            ("foo %i", none, Some("ico"), v(&["foo", "--icon", "ico"])),
            ("foo %c", none, None, v(&["foo", "My App"])),
            ("foo %k", none, None, v(&["foo", "/x/app.desktop"])),
            ("foo 100%%", none, None, v(&["foo", "100%"])),
            ("foo %d %D %n %N %v %m x", none, None, v(&["foo", "x"])),
            ("foo %z", none, None, None),
            ("foo %", none, None, None),
            ("foo %1", none, None, None),
            ("foo | bar", none, None, None),
            ("foo a>b", none, None, None),
            ("foo $HOME", none, None, None),
            ("foo 'x'", none, None, None),
            ("foo ~", none, None, None),
            (r"foo a\b", none, None, None),
            (r#"foo "a\qb""#, none, None, None),
            (r#"foo "unterminated"#, none, None, None),
            ("", none, None, None),
            ("   ", none, None, None),
            (r#""" x"#, none, None, None),
            ("%f", one, None, None),
            ("%c x", none, None, None),
            ("fo\no", none, None, None),
        ];
        assert!(cases.len() >= 20);
        for (text, files, icon, want) in cases {
            assert_eq!(run(text, files, icon), want, "{text:?} {files:?} {icon:?}");
        }
    }

    #[test]
    fn every_reserved_char_unquoted_is_invalid_and_quoted_is_fine() {
        for c in RESERVED.chars() {
            assert!(Exec::parse(&format!("foo a{c}b")).is_err(), "{c}");
            if !matches!(c, '"' | '\\') {
                let quoted = format!("foo \"a{c}b\"");
                if matches!(c, '`' | '$') {
                    continue; // needs its own escape in quotes
                }
                assert!(Exec::parse(&quoted).is_ok(), "{c}");
            }
        }
    }

    proptest! {
        #[test]
        fn never_panics(s in any::<String>(), files in proptest::collection::vec(any::<String>(), 0..3)) {
            if let Ok(e) = Exec::parse(&s) {
                let refs: Vec<&str> = files.iter().map(String::as_str).collect();
                let argv = e.argv(&refs, Some("i"), "n", None);
                prop_assert!(!argv.is_empty());
                prop_assert!(!argv[0].is_empty());
            }
        }

        #[test]
        fn quoted_round_trip(prog in "[ -~]{1,8}", rest in proptest::collection::vec("[ -~]{0,8}", 0..5)) {
            let mut args = vec![prog];
            args.extend(rest);
            let text = args.iter().map(|a| Exec::quote_arg(a)).collect::<Vec<_>>().join(" ");
            let got = Exec::parse(&text).unwrap().argv(&["f"], Some("i"), "n", Some("p"));
            prop_assert_eq!(got, args);
        }
    }
}
