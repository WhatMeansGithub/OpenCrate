//! The mapping picked per device, as stored in OpenCrate's settings (the
//! vendored type isn't serialisable).

use std::collections::HashMap;
use std::path::PathBuf;

use opendj_controllers::MappingChoice;

/// "auto", "off", "file:<name>" or "own:<path>".
pub fn choice_to_text(choice: &MappingChoice) -> String {
    match choice {
        MappingChoice::Auto => "auto".into(),
        // OpenCrate plays no instruments.
        MappingChoice::Off | MappingChoice::Instrument => "off".into(),
        MappingChoice::File(name) => format!("file:{name}"),
        MappingChoice::Own(path) => format!("own:{}", path.display()),
    }
}

pub fn choice_from_text(text: &str) -> MappingChoice {
    if text == "off" {
        MappingChoice::Off
    } else if let Some(name) = text.strip_prefix("file:") {
        MappingChoice::File(name.into())
    } else if let Some(path) = text.strip_prefix("own:") {
        MappingChoice::Own(PathBuf::from(path))
    } else {
        MappingChoice::Auto
    }
}

pub fn choices_to_json(choices: &HashMap<String, MappingChoice>) -> String {
    // A BTreeMap so the stored text doesn't change by itself.
    let texts: std::collections::BTreeMap<&String, String> = choices
        .iter()
        .map(|(device, choice)| (device, choice_to_text(choice)))
        .collect();
    serde_json::to_string(&texts).unwrap_or_default()
}

pub fn choices_from_json(json: &str) -> HashMap<String, MappingChoice> {
    serde_json::from_str::<HashMap<String, String>>(json)
        .unwrap_or_default()
        .into_iter()
        .map(|(device, text)| (device, choice_from_text(&text)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_stored_and_read_back() {
        let choices = HashMap::from([
            ("a".to_string(), MappingChoice::Off),
            ("b".to_string(), MappingChoice::File("X.midi.xml".into())),
            ("c".to_string(), MappingChoice::Own("/m/x1700.json".into())),
        ]);
        assert_eq!(choices_from_json(&choices_to_json(&choices)), choices);
        assert!(choices_from_json("nonsense").is_empty());
    }
}
