use vobject::{
    escape_chars, parse_component, unescape_chars, write_component, Component, Property,
};

#[test]
fn actual_newlines_still_round_trip() {
    let input = "actual\nnewline";
    assert_eq!(Property::new("SUMMARY", input).value_as_string(), input);
}

#[test]
fn ordinary_punctuation_still_round_trips() {
    let input = r"slashes\\and, punctuation;";
    assert_eq!(Property::new("SUMMARY", input).value_as_string(), input);
}

#[test]
fn encoding_preserves_literal_uppercase_n_escape() {
    assert_eq!(escape_chars(r"literal\N"), r"literal\\N");
}

#[test]
fn decoding_preserves_literal_lowercase_n() {
    assert_eq!(unescape_chars(r"literal\\n"), r"literal\n");
}

#[test]
fn decoding_preserves_literal_uppercase_n() {
    assert_eq!(unescape_chars(r"literal\\N"), r"literal\N");
}

#[test]
fn property_round_trip_preserves_a_literal_backslash_n() {
    let input = r"literal\n";
    let property = Property::new("SUMMARY", input);
    assert_eq!(property.value_as_string(), input);
}

#[test]
fn component_round_trip_preserves_a_literal_backslash_uppercase_n() {
    let input = r"literal\N";
    let mut task = Component::new("VTODO");
    task.push(Property::new("SUMMARY", input));
    let serialized = write_component(&task);
    let parsed = parse_component(&serialized).unwrap();
    assert_eq!(parsed.get_only("SUMMARY").unwrap().value_as_string(), input);
}
