//! `XML/outfits.xml`: the looks a character can wear.

use crate::Sex;
use std::collections::HashMap;

/// Which looks are a woman's (`type="0"`) and which a man's (`type="1"`). A
/// file that cannot be read says nothing.
pub fn looks(xml: &str) -> HashMap<u16, Sex> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return HashMap::new() };
    let look = |node: roxmltree::Node| {
        let sex = match node.attribute("type")?.trim() {
            "0" => Sex::Female,
            "1" => Sex::Male,
            _ => return None,
        };
        Some((node.attribute("looktype")?.trim().parse().ok()?, sex))
    };
    doc.descendants().filter(|n| n.has_tag_name("outfit")).filter_map(look).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_whose_looks_are_whose_and_leaves_out_what_it_cannot_read() {
        let looks = looks(
            r#"<outfits>
                <outfit type="0" looktype="136" name="Citizen" />
                <outfit type="1" looktype="128" name="Citizen"><skills /></outfit>
                <outfit type="7" looktype="99" name="Odd" />
                <outfit looktype="98" name="Nobody's" />
            </outfits>"#,
        );
        assert_eq!(looks, HashMap::from([(136, Sex::Female), (128, Sex::Male)]));
        assert!(super::looks("no xml at all").is_empty());
    }
}
