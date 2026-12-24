//! The server's chat word filter (`data/anti_advertising.lua`): any message containing
//! one of these fragments is replaced by a public "blocked" notice. A bot must not
//! trip it, so it reads the same list.

/// The fragments in the `blockedWords = { ... }` table, lower-cased.
pub fn blocked_words(lua_source: &str) -> Vec<String> {
    let Some(start) = lua_source.find("blockedWords") else { return Vec::new() };
    let rest = &lua_source[start..];
    let Some(open) = rest.find('{') else { return Vec::new() };
    let body = &rest[open + 1..];
    let body = &body[..body.find('}').unwrap_or(body.len())];
    let mut words = Vec::new();
    let mut parts = body.split('"');
    parts.next();
    while let Some(word) = parts.next() {
        if !word.is_empty() {
            words.push(word.to_lowercase());
        }
        parts.next();
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_table_and_nothing_else() {
        let source = "local a = {}\na.blockedWords = {\n  \"ddns\", \"COM\", \"br\",\n  \"arcana nemesis\"\n}\nlocal accents = { [\"á\"] = \"a\" }\n";
        assert_eq!(blocked_words(source), vec!["ddns", "com", "br", "arcana nemesis"]);
        assert!(blocked_words("print('hi')").is_empty());
        assert!(blocked_words("blockedWords = ").is_empty());
    }
}
