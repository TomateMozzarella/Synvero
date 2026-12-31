#![allow(dead_code)]
use synvero_storage::{endpoint, open_endpoint_with_secret, strip_uri_password};
include!("../src/webdav.rs");

#[test]
fn review_018_truncated_multistatus_must_fail() {
    let xml = r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/</d:href><d:status>HTTP/1.1 200 OK</d:status></d:response>"#;
    assert!(parse_propfind_responses(xml).is_err(), "Missing closing multistatus was accepted");
}
