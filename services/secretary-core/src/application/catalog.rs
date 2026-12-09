use super::bus::CommandBus;
use crate::domain::{error::CoreError, registry::Spreadsheet};
use serde_json::{json, Value};

pub(super) fn list_documents(bus: &CommandBus) -> Value {
    let writes_enabled = writes_enabled(bus);
    let documents = bus
        .registry
        .documents
        .iter()
        .filter(|document| document.readable)
        .map(|document| {
            json!({
                "document": document.alias,
                "id": document.id,
                "readable": true,
                "writable": document.writable && writes_enabled,
            })
        })
        .collect::<Vec<_>>();
    json!({"documents": documents, "mapping_version": bus.registry.version})
}

pub(super) fn list_spreadsheets(bus: &CommandBus) -> Value {
    let writes_enabled = writes_enabled(bus);
    let spreadsheets = bus
        .registry
        .spreadsheets
        .iter()
        .filter(|spreadsheet| spreadsheet.readable)
        .map(|spreadsheet| {
            json!({
                "spreadsheet": spreadsheet.alias,
                "id": spreadsheet.id,
                "readable": true,
                "create_tabs": spreadsheet.create_tabs && writes_enabled,
                "writable": writes_enabled && has_writable_view(spreadsheet),
            })
        })
        .collect::<Vec<_>>();
    json!({"spreadsheets": spreadsheets, "mapping_version": bus.registry.version})
}

pub(super) fn describe_spreadsheet(bus: &CommandBus, alias: &str) -> Result<Value, CoreError> {
    let spreadsheet = bus.registry.lookup(alias)?;
    let writes_enabled = writes_enabled(bus);
    Ok(json!({
        "spreadsheet": spreadsheet.alias,
        "id": spreadsheet.id,
        "mapping_version": bus.registry.version,
        "views": spreadsheet.views,
        "create_tabs": spreadsheet.create_tabs && writes_enabled,
        "writable": writes_enabled && has_writable_view(spreadsheet),
    }))
}

fn writes_enabled(bus: &CommandBus) -> bool {
    bus.writes.as_ref().is_some_and(|writes| writes.enabled)
}

fn has_writable_view(spreadsheet: &Spreadsheet) -> bool {
    spreadsheet
        .views
        .iter()
        .any(|view| view.structured() || view.writable_range.is_some())
}
