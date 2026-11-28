use super::*;
use serde_json::{json, Value};

fn base() -> Registry {
    serde_json::from_value(json!({
        "version":"v1",
        "documents":[{"alias":"notes","id":"original-doc","readable":true,"writable":true}],
        "spreadsheets":[{"alias":"operations","id":"original-sheet","readable":true,"create_tabs":true,
            "views":[{"name":"overview","sheet_id":0,"title":"Operations","kind":"grid","range":"A1:D20",
                "headers":{},"merges":[],"formulas":{},"writable_range":"B2:C3"},
                {"name":"other","sheet_id":1,"title":"Other","kind":"grid","range":"A1:B2",
                "headers":{},"merges":[],"formulas":{}}]}]
    })).unwrap()
}

fn selection(value: Value) -> RegistrySelection {
    serde_json::from_value(value).unwrap()
}

fn grid(id: &str, range: &str) -> Value {
    json!({"kind":"spreadsheet","alias":"operations","id":id,"view":"overview",
        "sheet_id":0,"title":"Operations","range":range})
}

#[test]
fn fresh_targets_are_readable_and_preserve_unrelated_grants() {
    let original = base();
    let before = serde_json::to_value(&original).unwrap();
    let candidate =
        selection(json!({"resources":[{"kind":"document","alias":"new","id":"new-doc"}]}))
            .candidate(&original, "v2")
            .unwrap();
    assert_eq!(candidate.version, "v2");
    assert!(candidate.documents[0].writable);
    assert!(candidate.documents[1].readable);
    assert!(!candidate.documents[1].writable);
    assert!(candidate.spreadsheets[0].create_tabs);
    assert_eq!(serde_json::to_value(original).unwrap(), before);
}

#[test]
fn changing_a_physical_identity_does_not_transplant_write_permissions() {
    let candidate = selection(json!({"resources":[
        {"kind":"document","alias":"notes","id":"replacement-doc"},
        grid("replacement-sheet", "A1:D20")
    ]}))
    .candidate(&base(), "v2")
    .unwrap();
    candidate.validate_read_only().unwrap();
    assert_eq!(candidate.documents[0].id, "replacement-doc");
    assert_eq!(candidate.spreadsheets[0].id, "replacement-sheet");
    assert_eq!(candidate.spreadsheets[0].views.len(), 1);
    assert_eq!(candidate.spreadsheets[0].views[0].sheet_id, 0);
}

#[test]
fn identical_definitions_preserve_grants_but_changed_ranges_start_read_only() {
    let candidate = selection(json!({"resources":[grid("original-sheet", "A1:D20")]}))
        .candidate(&base(), "v2")
        .unwrap();
    assert_eq!(
        candidate.spreadsheets[0].views[0].writable_range.as_deref(),
        Some("B2:C3")
    );
    let changed = selection(json!({"resources":[grid("original-sheet", "A1:D10")]}))
        .candidate(&base(), "v2")
        .unwrap();
    assert!(changed.spreadsheets[0].views[0].writable_range.is_none());
    assert_eq!(changed.spreadsheets[0].views.len(), 2);
    assert!(changed.documents[0].writable);
}

#[test]
fn explicit_removal_changes_only_registered_configuration() {
    let candidate =
        selection(json!({"remove":[{"kind":"view","spreadsheet":"operations","view":"overview"}]}))
            .candidate(&base(), "v2")
            .unwrap();
    assert_eq!(candidate.spreadsheets[0].views[0].name, "other");
    let removed = selection(json!({"remove":[
        {"kind":"view","spreadsheet":"operations","view":"overview"},
        {"kind":"view","spreadsheet":"operations","view":"other"}
    ]}))
    .candidate(&base(), "v2")
    .unwrap();
    assert!(removed.spreadsheets.is_empty());
    assert_eq!(removed.documents.len(), 1);
}

#[test]
fn conflicting_selections_and_unknown_removals_fail_without_changing_base() {
    let original = base();
    let before = serde_json::to_value(&original).unwrap();
    for value in [
        json!({"resources":[grid("original-sheet","A1:D20"),grid("original-sheet","A1:D20")]}),
        json!({"resources":[grid("original-sheet","A1:D20")],"remove":[{"kind":"view","spreadsheet":"operations","view":"overview"}]}),
    ] {
        assert_eq!(
            selection(value).candidate(&original, "v2").unwrap_err().1,
            "setup_target_conflict"
        );
    }
    assert_eq!(
        selection(json!({"remove":[{"kind":"document","alias":"missing"}]}))
            .candidate(&original, "v2")
            .unwrap_err()
            .1,
        "setup_target_not_found"
    );
    assert_eq!(serde_json::to_value(original).unwrap(), before);
}

#[test]
fn bounds_version_and_complete_registry_validation_are_required() {
    for value in [
        json!({}),
        json!({"resources":vec![grid("original-sheet","A1:D20");9]}),
    ] {
        assert_eq!(
            selection(value).candidate(&base(), "v2").unwrap_err().1,
            "setup_invalid_selection"
        );
    }
    let update = selection(json!({"resources":[grid("original-sheet","A1:D20")]}));
    assert_eq!(
        update.candidate(&base(), "v1").unwrap_err().1,
        "setup_invalid_selection"
    );
    assert_eq!(
        selection(json!({"resources":[grid("original-sheet","A:A")]}))
            .candidate(&base(), "v2")
            .unwrap_err()
            .1,
        "setup_invalid_registry"
    );
    assert_eq!(
        selection(json!({"resources":[{"kind":"document","alias":"operations","id":"collision"}]}))
            .candidate(&base(), "v2")
            .unwrap_err()
            .1,
        "setup_invalid_registry"
    );
}

#[test]
fn typed_input_rejects_privilege_fields_and_unknown_variants() {
    for value in [
        json!({"resources":[],"owner":"forged"}),
        json!({"resources":[{"kind":"document","alias":"notes","id":"doc","writable":true}]}),
        json!({"remove":[{"kind":"path","path":"/etc/secretary/service.env"}]}),
    ] {
        assert!(serde_json::from_value::<RegistrySelection>(value).is_err());
    }
}
