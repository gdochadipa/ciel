//! Permission inspection distinguishes saved intent from tested/effective access.
use crate::domain::registry::Registry;
use serde_json::{json, Value};

pub(super) fn menu(
    registry: Option<&Registry>,
    active: Option<&Registry>,
    checks_available: bool,
) -> Value {
    let mut resources = vec![];
    if let Some(registry) = registry {
        for document in &registry.documents {
            let enabled = active.is_some_and(|r| {
                r.documents.iter().any(|d| {
                    d.alias == document.alias
                        && d.id == document.id
                        && d.readable
                        && document.readable
                })
            });
            resources.push(json!({
                "kind":"document","alias":document.alias,"id":document.id,
                "permission":if document.writable {"read_write"} else {"read_only"},
                "readable":document.readable,"read_activation_supported":true,"activation":if enabled {"read_only"} else {"inactive"},
                "read_test":if enabled {"admitted_snapshot"} else {"not_checked"},"write_test":"not_checked"
            }));
        }
        for sheet in &registry.spreadsheets {
            for view in &sheet.views {
                let enabled = active.is_some_and(|r| {
                    r.spreadsheets.iter().any(|s| {
                        s.alias == sheet.alias
                            && s.id == sheet.id
                            && s.readable
                            && sheet.readable
                            && s.views.iter().any(|v| v.same_read_definition(view))
                    })
                });
                resources.push(json!({
                    "kind":"spreadsheet","alias":sheet.alias,"id":sheet.id,"view":view.name,"sheet_id":view.sheet_id,
                    "permission":if view.writable_range.is_some() || view.structured() {"read_write"} else {"read_only"},
                    "readable":sheet.readable,"read_activation_supported":!view.structured(),"tab":view.title,"read_area":view.range,
                    "write_area":view.writable_range,"create_tabs":sheet.create_tabs,
                    "activation":if enabled {"read_only"} else {"inactive"},"read_test":if enabled {"admitted_snapshot"} else {"not_checked"},"write_test":"not_checked"
                }));
            }
        }
    }
    json!({
        "title":"Resource & permissions","resources":resources,
        "actions":[
            {"action":"inspect","tool":"ciel_setup_status","available":true},
            {"action":"add_or_change","tool":"ciel_setup_preview","available":true},
            {"action":"remove","tool":"ciel_setup_preview","available":true},
            {"action":"request_activation","tool":"ciel_setup_preview","argument":"activate","available":true},
            {"action":"check_google_access","tool":"ciel_setup_status","argument":"check","available":active.is_some()&&checks_available,"reason":if active.is_none() {"source_runtime_not_admitted"}else if checks_available {"bounded_read_required"}else{"source_checks_unavailable"}}
        ],
        "guidance":{
            "permissions":"Use saved choices. Google Editor access does not enlarge Ciel permissions.",
            "setup":"Registration records requested access. It does not prove Google connectivity or activate reads or writes.",
            "read_activation":"Activation requests authorize reads only and preserve saved permissions. If any selected view has read_activation_supported=false, the whole request is rejected; select supported views explicitly. Existing active reads remain usable.",
            "write_test":"Offer help choosing a disposable test document or area. Show the exact proposed edit and obtain owner approval before testing.",
            "next_step":"Use protected source qualification and review before activation. Report each resource independently; request owner confirmation after successful tests."
        }
    })
}
