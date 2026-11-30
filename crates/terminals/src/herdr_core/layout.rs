//! Places a spawned terminal into herdr-app's layout.
//!
//! herdr-app draws only the terminals its `herdr-app` doc places in a space and
//! tab. A terminal created directly through herdr-core has no slot, so it is
//! invisible in the GUI. This module adds one: it matches a space by folder or
//! project name, appends a tab with the terminal, and tags the terminal with
//! the layout labels.
//!
//! The doc is shared with herdr-app, so the write is a compare-and-set: a
//! conflict re-reads and retries. Placement is best effort; the caller logs a
//! failure and keeps the agent running.

use std::{fmt::Write as _, path::Path};

use serde_json::{Map, Value, json};

use super::HerdrCoreBackend;
use crate::error::TerminalError;
use crate::model::TerminalInfo;

/// The shared document herdr-app keeps its layout in.
const DOC: &str = "herdr-app";
/// Attempts when the doc moves under us between read and write.
const WRITE_ATTEMPTS: usize = 4;

/// What a placement added, for the labels and the retry loop.
struct Placed {
    space_id: String,
    tab_id: String,
    place: String,
}

impl HerdrCoreBackend {
    /// Adds a terminal to `herdr-app`'s layout, creating a space if needed.
    pub(super) async fn place_in_layout_impl(
        &self,
        terminal: &TerminalInfo,
        tab_name: &str,
    ) -> Result<(), TerminalError> {
        let Some(cwd) = terminal.cwd.as_deref() else {
            return Ok(());
        };
        for _ in 0..WRITE_ATTEMPTS {
            let found: Value = self.call("doc.get", json!({"name": DOC})).await?;
            let version = found.get("version").and_then(Value::as_u64).unwrap_or(0);
            let mut doc = match found.get("value") {
                Some(Value::Object(map)) => map.clone(),
                Some(Value::Null) | None => Map::new(),
                Some(_) => return Err(protocol("the herdr-app doc is not an object")),
            };
            let placed = place(&mut doc, cwd, terminal, tab_name)?;
            let write = self
                .call::<Value>(
                    "doc.set",
                    json!({"name": DOC, "value": Value::Object(doc), "version": version}),
                )
                .await;
            match write {
                Ok(_) => {
                    self.tag(terminal, &placed).await?;
                    return Ok(());
                }
                Err(error) if is_conflict(&error) => {}
                Err(error) => return Err(error),
            }
        }
        Err(protocol("the herdr-app doc kept changing"))
    }

    /// Tags the terminal with the place herdr-app draws it in.
    async fn tag(&self, terminal: &TerminalInfo, placed: &Placed) -> Result<(), TerminalError> {
        let labels = json!({
            "herdr.space": placed.space_id,
            "herdr.tab": placed.tab_id,
            "where": placed.place,
        });
        let _: Value = self
            .call(
                "terminal.label",
                json!({"terminal": terminal.id.as_str(), "labels": labels}),
            )
            .await?;
        Ok(())
    }
}

/// Adds a tab for the terminal to the matching space, or a new space.
fn place(
    doc: &mut Map<String, Value>,
    cwd: &str,
    terminal: &TerminalInfo,
    tab_name: &str,
) -> Result<Placed, TerminalError> {
    let spaces = doc
        .entry("spaces".to_owned())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| protocol("the herdr-app spaces field is not a list"))?;
    let wanted = normalized(basename(cwd));
    // A folder match is the stronger signal, so it wins over a name match
    // even when the name match comes first in the doc.
    let index = if let Some(index) = spaces.iter().position(|space| folder_matches(space, cwd)) {
        index
    } else if let Some(index) = spaces.iter().position(|space| name_matches(space, &wanted)) {
        index
    } else {
        spaces.push(new_space(cwd));
        spaces.len() - 1
    };
    let space = &mut spaces[index];
    let space_id = text(space, "id");
    let space_name = text(space, "name");
    let tabs = space
        .as_object_mut()
        .ok_or_else(|| protocol("the herdr-app space is not an object"))?
        .entry("tabs".to_owned())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| protocol("the herdr-app tabs field is not a list"))?;
    let tab_id = fresh_id("tb");
    let number = tabs.len() + 1;
    tabs.push(tab(&tab_id, tab_name, terminal.id.as_str()));
    Ok(Placed {
        space_id,
        tab_id,
        place: format!("{space_name} / {number}"),
    })
}

/// A space whose folder is exactly the project directory.
fn folder_matches(space: &Value, cwd: &str) -> bool {
    space.get("folder").and_then(Value::as_str) == Some(cwd)
}

/// A space named after the project, such as "Companion Agents".
///
/// Names are what the owner names spaces after, so a space titled "Companion
/// Agents" takes `/home/dev/companion-agents` even when its folder is empty.
fn name_matches(space: &Value, wanted: &str) -> bool {
    !wanted.is_empty()
        && normalized(
            space
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        ) == wanted
}

/// A new space named after the project, rooted at the folder.
fn new_space(cwd: &str) -> Value {
    json!({
        "id": fresh_id("sp"),
        "name": title_case(basename(cwd)),
        "folder": cwd,
        "tabs": [],
    })
}

/// One tab holding a single block for the terminal.
fn tab(tab_id: &str, name: &str, terminal: &str) -> Value {
    json!({
        "id": tab_id,
        "name": name,
        "root": {
            "type": "row",
            "id": tab_id,
            "children": [{
                "type": "block",
                "id": fresh_id("p"),
                "size": {"weight": 1.0},
                "content": {"terminal": terminal},
            }],
        },
    })
}

/// The path's last segment, or a stable label for a root path.
fn basename(cwd: &str) -> &str {
    Path::new(cwd)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("agent")
}

/// A name reduced to lowercase words, so titles and folders compare.
fn normalized(value: &str) -> String {
    value
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A project folder as a space title: `my-project` becomes `My Project`.
fn title_case(value: &str) -> String {
    value
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map_or_else(String::new, |first| {
                let rest = chars.as_str().to_ascii_lowercase();
                first.to_uppercase().collect::<String>() + rest.as_str()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A fresh layout id with the prefix herdr-app uses.
fn fresh_id(prefix: &str) -> String {
    let mut bytes = [0_u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        bytes.copy_from_slice(&nanos.to_le_bytes());
    }
    let mut id = String::with_capacity(prefix.len() + 32);
    id.push_str(prefix);
    for byte in bytes {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn is_conflict(error: &TerminalError) -> bool {
    matches!(error, TerminalError::Backend { kind: Some(kind), .. } if kind == "conflict")
}

fn protocol(message: &str) -> TerminalError {
    TerminalError::Protocol(message.to_owned())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::{Value, json};

    use super::{normalized, place, title_case};
    use crate::model::{TerminalId, TerminalInfo, TerminalLifecycle};

    fn terminal(cwd: &str) -> TerminalInfo {
        TerminalInfo {
            id: TerminalId::new("t7"),
            title: "t7".to_owned(),
            cwd: Some(cwd.to_owned()),
            labels: BTreeMap::new(),
            agent_kind: None,
            agent_state: None,
            lifecycle: TerminalLifecycle::Live,
            created_ms: None,
            exit_code: None,
            finished_reason: None,
        }
    }

    fn doc(value: Value) -> serde_json::Map<String, Value> {
        match value {
            Value::Object(map) => map,
            other => panic!("a doc is an object, got {other}"),
        }
    }

    #[test]
    fn a_project_name_match_uses_that_space() {
        let mut doc = doc(json!({"spaces": [
            {"id": "sp1", "name": "Companion Agents", "folder": "", "tabs": [
                {"id": "tb1", "name": "", "root": {"type": "row", "id": "tb1", "children": []}}
            ]}
        ]}));
        let cwd = "/home/dev/companion-agents";
        let placed = place(&mut doc, cwd, &terminal(cwd), "claude-ds").expect("placed");

        assert_eq!(placed.space_id, "sp1");
        assert_eq!(placed.place, "Companion Agents / 2");
        let spaces = doc["spaces"].as_array().expect("spaces");
        assert_eq!(spaces.len(), 1);
        let tabs = spaces[0]["tabs"].as_array().expect("tabs");
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[1]["name"], "claude-ds");
        assert_eq!(tabs[1]["root"]["children"][0]["content"]["terminal"], "t7");
        assert!(
            tabs[1]["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("tb"))
        );
    }

    #[test]
    fn a_folder_match_wins_over_a_name_match_earlier_in_the_doc() {
        let mut doc = doc(json!({"spaces": [
            {"id": "spB", "name": "X", "folder": "", "tabs": []},
            {"id": "spA", "name": "Other", "folder": "/work/x", "tabs": []}
        ]}));

        let placed = place(&mut doc, "/work/x", &terminal("/work/x"), "agent").expect("placed");

        assert_eq!(placed.space_id, "spA");
    }

    #[test]
    fn an_unknown_project_gets_a_space() {
        let mut doc = doc(json!({"spaces": []}));

        let placed = place(
            &mut doc,
            "/work/my-project",
            &terminal("/work/my-project"),
            "claude",
        )
        .expect("placed");

        assert_eq!(placed.place, "My Project / 1");
        let spaces = doc["spaces"].as_array().expect("spaces");
        assert_eq!(spaces.len(), 1);
        assert_eq!(spaces[0]["name"], "My Project");
        assert_eq!(spaces[0]["folder"], "/work/my-project");
        assert_eq!(spaces[0]["tabs"].as_array().expect("tabs").len(), 1);
    }

    #[test]
    fn names_match_across_case_and_separators() {
        assert_eq!(normalized("Companion Agents"), "companion agents");
        assert_eq!(normalized("companion-agents"), "companion agents");
        assert_eq!(title_case("my-project_2"), "My Project 2");
    }
}
