use vobject::{component::fold_line, write_component, Component, Property};

fn assert_content_lines_fit(value: &str) {
    let lengths: Vec<_> = value
        .split("\r\n")
        .filter(|line| !line.is_empty())
        .map(str::len)
        .collect();
    assert!(
        lengths.iter().all(|&length| length <= 75),
        "line lengths: {lengths:?}"
    );
}

#[test]
fn short_property_content_lines_fit() {
    let mut task = Component::new("VTODO");
    task.push(Property::new("SUMMARY", "short"));
    assert_content_lines_fit(&write_component(&task));
}

#[test]
fn continuation_whitespace_is_included_in_the_75_octet_budget() {
    assert_content_lines_fit(&fold_line(&"a".repeat(151)));
}

#[test]
fn serialized_property_name_is_included_in_the_75_octet_budget() {
    let mut task = Component::new("VTODO");
    task.push(Property::new("SUMMARY", "a".repeat(75)));
    assert_content_lines_fit(&write_component(&task));
}

#[test]
fn serialized_property_parameters_are_also_folded() {
    let mut task = Component::new("VTODO");
    let mut property = Property::new("SUMMARY", "x");
    property
        .params
        .insert("X-LONG".into(), std::iter::once("a".repeat(100)).collect());
    task.push(property);
    assert_content_lines_fit(&write_component(&task));
}

#[test]
fn utf8_value_folding_also_accounts_for_the_property_prefix() {
    let mut task = Component::new("VTODO");
    task.push(Property::new("SUMMARY", "é".repeat(80)));
    assert_content_lines_fit(&write_component(&task));
}
