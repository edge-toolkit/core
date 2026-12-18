//! Covers the Zig client's request URIs printing each path parameter as text, never as `{any}`.
#![cfg(test)]

use et_int_gen::zig::format_uri_parameters_as_text;
use pretty_assertions::assert_eq;

#[test]
fn a_uri_with_no_any_placeholder_is_left_as_it_is() {
    let source = r#"    try uri_buf.writer.print("{s}/storage/{s}/{s}", .{ client.base_url, agent_id, filename });"#;

    assert_eq!(format_uri_parameters_as_text(source).unwrap(), source);
}

#[test]
fn one_any_placeholder_becomes_text() {
    let source = r#"    try uri_buf.writer.print("{s}/storage/{s}/{any}", .{ client.base_url, agent_id, filename });"#;

    assert_eq!(
        format_uri_parameters_as_text(source).unwrap(),
        r#"    try uri_buf.writer.print("{s}/storage/{s}/{s}", .{ client.base_url, agent_id, filename });"#,
    );
}

#[test]
fn every_any_placeholder_in_one_uri_becomes_text() {
    let source = r#"    try uri_buf.writer.print("{s}/{any}/{s}/{any}", .{ client.base_url, a, b, c });"#;

    assert_eq!(
        format_uri_parameters_as_text(source).unwrap(),
        r#"    try uri_buf.writer.print("{s}/{s}/{s}/{s}", .{ client.base_url, a, b, c });"#,
    );
}

#[test]
fn an_any_placeholder_outside_a_request_uri_is_left_as_it_is() {
    let source = r#"    std.log.debug("{any}", .{value});"#;

    assert_eq!(format_uri_parameters_as_text(source).unwrap(), source);
}
