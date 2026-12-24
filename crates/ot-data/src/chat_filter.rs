//! The server's chat word filter: any message containing one of its fragments is
//! replaced by a public "blocked" notice. A bot must not trip it, so it looks at
//! its own words the way the filter does.

/// The text as the filter sees it: lower case, with accents folded away.
pub fn normalize(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ã' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'õ' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_like_the_server() {
        assert_eq!(normalize("Olá, CÓMO estás?"), "ola, como estas?");
    }
}
