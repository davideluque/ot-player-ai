//! Reads the table literals in a server's Lua data files as data. Nothing is run:
//! this understands numbers, text, names, tables and simple sums, and gives up on
//! anything else (a function, a call), which the caller then skips.

/// A value as written in the file.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Number(f64),
    Text(String),
    /// A bare name such as `CONDITION_POISON` or `monster.health`.
    Name(String),
    Table(Table),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    /// `key = value` entries, in the order written.
    pub named: Vec<(String, Value)>,
    /// Entries without a key.
    pub list: Vec<Value>,
}

impl Table {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.named.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(Value::as_number)
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Value::as_text)
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    pub fn table(&self, key: &str) -> Option<&Table> {
        self.get(key).and_then(Value::as_table)
    }

    /// The keyless entries that are tables themselves: the rows of a list.
    pub fn rows(&self) -> impl Iterator<Item = &Table> {
        self.list.iter().filter_map(Value::as_table)
    }
}

impl Value {
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn as_table(&self) -> Option<&Table> {
        match self {
            Value::Table(t) => Some(t),
            _ => None,
        }
    }
}

/// Every `<object>.<key> = <value>` that starts a line of `source`, for one object
/// name. Assignments whose value is not plain data are left out.
pub fn assignments(source: &str, object: &str) -> Vec<(String, Value)> {
    let mut found = Vec::new();
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let Some(rest) = line.strip_prefix(object).and_then(|r| r.strip_prefix('.')) else { continue };
        let key_len = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
        let after = rest[key_len..].trim_start();
        if key_len == 0 || !after.starts_with('=') || after.starts_with("==") {
            continue;
        }
        let value_at = start + (line.len() - after.len()) + 1;
        let mut parser = Parser { text: source.as_bytes(), at: value_at, depth: 0 };
        if let Some(value) = parser.expression() {
            found.push((rest[..key_len].to_string(), value));
        }
    }
    found
}

/// Every `local <name> = { ... }` that starts a line of `source`. Tables that hold
/// more than plain data are left out.
pub fn local_tables(source: &str) -> Vec<(String, Table)> {
    let mut found = Vec::new();
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let Some((name, value)) = line.strip_prefix("local ").and_then(|rest| rest.split_once('=')) else { continue };
        if !value.trim_start().starts_with('{') {
            continue;
        }
        let mut parser = Parser { text: source.as_bytes(), at: start + line.len() - value.len(), depth: 0 };
        if let Some(Value::Table(table)) = parser.expression() {
            found.push((name.trim().to_string(), table));
        }
    }
    found
}

/// Parses one value, for tests and small inputs.
pub fn parse_value(text: &str) -> Option<Value> {
    let mut parser = Parser { text: text.as_bytes(), at: 0, depth: 0 };
    let value = parser.expression()?;
    parser.skip_space();
    (parser.at == text.len()).then_some(value)
}

/// Method calls outside comments and quoted text, with the text after the opening parenthesis.
pub(crate) fn calls(source: &str, mut visit: impl FnMut(&str, &str)) {
    let mut p = Parser { text: source.as_bytes(), at: 0, depth: 0 };
    loop {
        p.skip_space();
        match p.peek() {
            None => break,
            Some(b'"' | b'\'') => {
                let _ = p.string();
            }
            Some(b':') => {
                p.at += 1;
                let name = p.name();
                p.skip_space();
                if p.peek() == Some(b'(') {
                    p.at += 1;
                    visit(&name, &source[p.at..]);
                }
            }
            _ => p.at += 1,
        }
    }
}

const MAX_DEPTH: u32 = 40;

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
    depth: u32,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn starts_with(&self, what: &str) -> bool {
        self.text[self.at..].starts_with(what.as_bytes())
    }

    /// Skips blanks and comments.
    fn skip_space(&mut self) {
        loop {
            while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                self.at += 1;
            }
            if self.starts_with("--[[") {
                let rest = &self.text[self.at..];
                let end = rest.windows(2).position(|w| w == b"]]").map_or(rest.len(), |i| i + 2);
                self.at += end;
            } else if self.starts_with("--") {
                while self.peek().is_some_and(|c| c != b'\n') {
                    self.at += 1;
                }
            } else {
                return;
            }
        }
    }

    /// Sums and products of numbers, or a single value of any kind.
    fn expression(&mut self) -> Option<Value> {
        let mut left = self.term()?;
        loop {
            self.skip_space();
            let op = match self.peek() {
                Some(c @ (b'+' | b'-')) if !self.starts_with("--") => c,
                _ => return Some(left),
            };
            self.at += 1;
            let right = self.term()?;
            let (a, b) = (left.as_number()?, right.as_number()?);
            left = Value::Number(if op == b'+' { a + b } else { a - b });
        }
    }

    fn term(&mut self) -> Option<Value> {
        let mut left = self.operand()?;
        loop {
            self.skip_space();
            let op = match self.peek() {
                Some(c @ (b'*' | b'/')) => c,
                _ => return Some(left),
            };
            self.at += 1;
            let right = self.operand()?;
            let (a, b) = (left.as_number()?, right.as_number()?);
            left = Value::Number(if op == b'*' { a * b } else { a / b });
        }
    }

    fn operand(&mut self) -> Option<Value> {
        self.skip_space();
        match self.peek()? {
            b'{' => self.table(),
            b'"' | b'\'' => self.string().map(Value::Text),
            b'-' => {
                self.at += 1;
                Some(Value::Number(-self.operand()?.as_number()?))
            }
            b'(' => {
                self.at += 1;
                let inner = self.expression()?;
                self.skip_space();
                (self.peek()? == b')').then(|| self.at += 1)?;
                Some(inner)
            }
            c if c.is_ascii_digit() || c == b'.' => self.number(),
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let name = self.name();
                self.skip_space();
                // A call or an index is logic, not data.
                if matches!(self.peek(), Some(b'(' | b'[' | b':' | b'{')) {
                    return None;
                }
                Some(match name.as_str() {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    "nil" => Value::Nil,
                    "function" => return None,
                    _ => Value::Name(name),
                })
            }
            _ => None,
        }
    }

    fn name(&mut self) -> String {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.') {
            self.at += 1;
        }
        String::from_utf8_lossy(&self.text[start..self.at]).into_owned()
    }

    fn number(&mut self) -> Option<Value> {
        let start = self.at;
        if self.starts_with("0x") || self.starts_with("0X") {
            self.at += 2;
            let digits = self.at;
            while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                self.at += 1;
            }
            let text = std::str::from_utf8(&self.text[digits..self.at]).ok()?;
            return u64::from_str_radix(text, 16).ok().map(|n| Value::Number(n as f64));
        }
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == b'.' || c == b'e' || c == b'E') {
            self.at += 1;
        }
        std::str::from_utf8(&self.text[start..self.at]).ok()?.parse().ok().map(Value::Number)
    }

    fn string(&mut self) -> Option<String> {
        let quote = self.peek()?;
        self.at += 1;
        let mut bytes = Vec::new();
        loop {
            let c = self.peek()?;
            self.at += 1;
            match c {
                c if c == quote => break,
                b'\n' => return None,
                b'\\' => {
                    let escaped = self.peek()?;
                    self.at += 1;
                    bytes.push(match escaped {
                        b'n' => b'\n',
                        b't' => b'\t',
                        other => other,
                    });
                }
                other => bytes.push(other),
            }
        }
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn table(&mut self) -> Option<Value> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        self.at += 1;
        let mut table = Table::default();
        loop {
            self.skip_space();
            match self.peek()? {
                b'}' => {
                    self.at += 1;
                    break;
                }
                b',' | b';' => {
                    self.at += 1;
                    continue;
                }
                b'[' => {
                    self.at += 1;
                    let key = match self.expression()? {
                        Value::Text(t) | Value::Name(t) => t,
                        Value::Number(n) => n.to_string(),
                        _ => return None,
                    };
                    self.skip_space();
                    (self.peek()? == b']').then(|| self.at += 1)?;
                    self.skip_space();
                    (self.peek()? == b'=').then(|| self.at += 1)?;
                    table.named.push((key, self.expression()?));
                }
                _ => {
                    // `name = value`, or a value on its own.
                    let before = self.at;
                    let key = self.name();
                    self.skip_space();
                    if !key.is_empty() && !key.contains('.') && self.peek() == Some(b'=') && !self.starts_with("==") {
                        self.at += 1;
                        table.named.push((key, self.expression()?));
                    } else {
                        self.at = before;
                        table.list.push(self.expression()?);
                    }
                }
            }
        }
        self.depth -= 1;
        Some(Value::Table(table))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_shapes_data_files_use() {
        let value = parse_value(
            r#"{
                -- a comment
                { name = "gold coin", chance = 100000, maxCount = 4 },
                { id = 3607, chance = 39410 }, -- cheese
                [VOCATION.ID.KNIGHT] = { 7773, 1 },
                ["quoted key"] = 'single',
                hostile = true, speed = 2 * 60 - 0x10; nothing = nil,
                kind = CONDITION_POISON,
                --[[ a longer
                     comment ]]
            }"#,
        )
        .unwrap();
        let table = value.as_table().unwrap();
        let rows: Vec<&Table> = table.rows().collect();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].text("name"), rows[0].number("maxCount")), (Some("gold coin"), Some(4.0)));
        assert_eq!(rows[1].number("id"), Some(3607.0));
        assert_eq!(table.table("VOCATION.ID.KNIGHT").map(|t| t.list.len()), Some(2));
        assert_eq!(table.text("quoted key"), Some("single"));
        assert_eq!((table.bool("hostile"), table.number("speed")), (Some(true), Some(104.0)));
        assert_eq!(table.get("nothing"), Some(&Value::Nil));
        assert_eq!(table.get("kind"), Some(&Value::Name("CONDITION_POISON".into())));
    }

    #[test]
    fn logic_is_not_data() {
        for text in ["function(self) return 1 end", "Game.getPlayers()", "{ a = f(1) }", "{ 1, 2", "x[1]", "\"open"] {
            assert_eq!(parse_value(text), None, "{text}");
        }
        assert_eq!(parse_value(&"{".repeat(100)), None);
    }

    #[test]
    fn finds_the_assignments_of_one_object_and_skips_what_it_cannot_read() {
        let source =
            "local monster = {}\nmonster.name = \"Rat\"\nmonster.health = 20\nmonster.maxHealth = monster.health\n\
                      monster.flags = {\n\thostile = true,\n}\nmonster.onThink = function(self)\n\treturn true\nend\n\
                      other.health = 99\n\tmonster.indented = 1\nif monster.health == 3 then end\n";
        let found = assignments(source, "monster");
        let keys: Vec<&str> = found.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["name", "health", "maxHealth", "flags"]);
        assert_eq!(found[2].1, Value::Name("monster.health".into()));
        assert_eq!(found[3].1.as_table().and_then(|t| t.bool("hostile")), Some(true));
    }
}
