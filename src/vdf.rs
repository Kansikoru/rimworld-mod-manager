//! Steam's text format (`.vdf`, `.acf`): `"key" "value"` pairs and `"key" { ... }` blocks.

/// Deeper than any file of Steam's: what goes deeper is not one.
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Block(Block),
}

/// The entries in file order (Steam allows a key twice).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Block(pub Vec<(String, Value)>);

impl Block {
    /// Keys are compared without case, like Steam does.
    fn get(&self, key: &str) -> Option<&Value> {
        let found = self.0.iter().find(|(k, _)| k.eq_ignore_ascii_case(key));
        found.map(|(_, value)| value)
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Value::Text(text) => Some(text),
            Value::Block(_) => None,
        }
    }

    pub fn block(&self, key: &str) -> Option<&Block> {
        match self.get(key)? {
            Value::Block(block) => Some(block),
            Value::Text(_) => None,
        }
    }
}

enum Token {
    Text(String),
    Open,
    Close,
}

struct Tokens<'a>(std::iter::Peekable<std::str::Chars<'a>>);

impl Tokens<'_> {
    /// Up to the closing quote; `None` when there is none. Only `\"` and `\\` are escapes: an
    /// old file may have `D:\new` in it, which is no line break.
    fn quoted(&mut self) -> Option<String> {
        let mut text = String::new();
        loop {
            match self.0.next()? {
                '"' => return Some(text),
                '\\' => match self.0.next_if(|c| matches!(c, '"' | '\\')) {
                    Some(escaped) => text.push(escaped),
                    None => text.push('\\'),
                },
                c => text.push(c),
            }
        }
    }

    fn bare(&mut self) -> String {
        let mut text = String::new();
        while let Some(c) = self.0.next_if(|c| !c.is_whitespace() && !matches!(c, '"' | '{' | '}')) {
            text.push(c);
        }
        text
    }
}

impl Iterator for Tokens<'_> {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        loop {
            let c = *self.0.peek()?;
            match c {
                '"' => {
                    self.0.next();
                    return self.quoted().map(Token::Text);
                }
                '{' => {
                    self.0.next();
                    return Some(Token::Open);
                }
                '}' => {
                    self.0.next();
                    return Some(Token::Close);
                }
                c if c.is_whitespace() || c == '\u{feff}' => {
                    self.0.next();
                }
                _ => {
                    let word = self.bare();
                    if word.starts_with("//") {
                        // A comment, to the end of the line.
                        while self.0.next_if(|c| *c != '\n').is_some() {}
                    } else if !word.starts_with('[') {
                        // `[$WIN32]` is a condition on the entry before it.
                        return Some(Token::Text(word));
                    }
                }
            }
        }
    }
}

/// The file's top level. A file that is cut off or broken (Steam may be writing it) gives what
/// comes before that place.
pub fn parse(text: &str) -> Block {
    // The blocks that are open, each with its key in the one before it.
    let mut open: Vec<(String, Block)> = Vec::new();
    let mut current = Block::default();
    let mut key: Option<String> = None;
    for token in Tokens(text.chars().peekable()) {
        match (token, key.take()) {
            (Token::Text(text), None) => key = Some(text),
            (Token::Text(text), Some(key)) => current.0.push((key, Value::Text(text))),
            (Token::Open, Some(key)) if open.len() < MAX_DEPTH => {
                open.push((key, std::mem::take(&mut current)));
            }
            (Token::Close, None) => match open.pop() {
                Some((key, mut parent)) => {
                    parent.0.push((key, Value::Block(std::mem::take(&mut current))));
                    current = parent;
                }
                None => break,
            },
            // A block without a key, a key without a value.
            (Token::Open | Token::Close, _) => break,
        }
    }
    while let Some((key, mut parent)) = open.pop() {
        parent.0.push((key, Value::Block(current)));
        current = parent;
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_quotes_and_backslashes() {
        let file = parse(r#""a \"key\"" "a \"value\" {" "path" "D:\\Games\\" "old" "D:\new" "empty" """#);
        assert_eq!(file.text("a \"key\""), Some("a \"value\" {"));
        assert_eq!(file.text("PATH"), Some(r"D:\Games\"));
        assert_eq!(file.text("old"), Some(r"D:\new"));
        assert_eq!(file.text("empty"), Some(""));
        assert_eq!(file.0.len(), 4);
    }

    #[test]
    fn keys_values_and_blocks_take_turns() {
        // A value that is another entry's key, a block inside a block, a block after it.
        let file = parse("\u{feff}root { a b b { c { d \"a\" } } // \"x\" {\n a [$WIN32] e \"last\" 1 }");
        let root = file.block("root").unwrap();
        assert_eq!(root.text("a"), Some("b"));
        let d = root.block("b").and_then(|b| b.block("c")).and_then(|c| c.text("d"));
        assert_eq!(d, Some("a"));
        assert_eq!(root.0.last(), Some(&("last".into(), Value::Text("1".into()))));
        assert_eq!((root.text("b"), root.block("a")), (None, None));
    }

    #[test]
    fn a_broken_file_gives_what_comes_before() {
        for text in [
            "\"r\" { \"a\" \"1\" \"b\" \"2",
            "\"r\" { \"a\" \"1\" \"b\"",
            "\"r\" { \"a\" \"1\" \"b\" }",
            "\"r\" { \"a\" \"1\" { \"b\" \"2\" } }",
            "\"r\" { \"a\" \"1\" } } \"b\" \"2\"",
        ] {
            let file = parse(text);
            assert_eq!(file.0.len(), 1, "{text}");
            let root = file.block("r").unwrap();
            assert_eq!((root.text("a"), root.text("b")), (Some("1"), None), "{text}");
        }
        assert_eq!(parse(""), Block::default());
        // No end of blocks inside blocks.
        parse(&"\"a\" { ".repeat(200_000));
    }
}
