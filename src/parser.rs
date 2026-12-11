use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use laminate_core::{
    error::EdaError,
    netlist::{Netlist, NetlistComponent},
};
use serde_json::Value;

pub fn parse_eprj3_netlist(path: &str) -> Result<Netlist, EdaError> {
    let root = fs::canonicalize(path).map_err(|err| EdaError::Backend(err.to_string()))?;
    let mut netlist = Netlist::new(root.to_string_lossy().to_string());

    let mut files = Vec::new();
    if root.is_file() {
        files.push(root.clone());
    } else {
        collect_esch2(&root, &mut files)?;
    }
    files.sort();

    if files.is_empty() {
        netlist.warn("no .esch2 files found");
        return Ok(netlist);
    }

    let mut skipped = 0usize;
    for file in files {
        parse_file(&file, &mut netlist, &mut skipped)?;
    }
    if skipped > 0 {
        netlist.warn(format!("skipped {skipped} malformed lines"));
    }

    netlist
        .components
        .sort_by(|a, b| a.reference.cmp(&b.reference).then_with(|| a.id.cmp(&b.id)));
    netlist.nets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(netlist)
}

fn collect_esch2(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), EdaError> {
    let entries =
        fs::read_dir(dir).map_err(|err| EdaError::Backend(err.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|err| EdaError::Backend(err.to_string()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_esch2(&path, out)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("esch2") {
            out.push(path);
        }
    }
    Ok(())
}

fn parse_file(
    file: &Path,
    netlist: &mut Netlist,
    skipped: &mut usize,
) -> Result<(), EdaError> {
    let text = fs::read_to_string(file).map_err(|err| EdaError::Backend(err.to_string()))?;
    let mut components: HashMap<String, NetlistComponent> = HashMap::new();

    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let Some((meta_text, payload_text)) = line.split_once("||") else {
            *skipped += 1;
            continue;
        };
        let meta: Value = match serde_json::from_str(meta_text) {
            Ok(value) => value,
            Err(_) => {
                *skipped += 1;
                continue;
            }
        };
        let payload_text = payload_text.trim_end_matches('|');
        let payload: Value = if payload_text.trim().is_empty() {
            Value::Null
        } else {
            match serde_json::from_str(payload_text) {
                Ok(value) => value,
                Err(_) => {
                    *skipped += 1;
                    continue;
                }
            }
        };

        let kind = meta.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "COMPONENT" => {
                let Some(id) = meta.get("id").and_then(Value::as_str) else {
                    continue;
                };
                components.insert(
                    id.to_string(),
                    NetlistComponent {
                        id: id.to_string(),
                        reference: None,
                        x: payload.get("x").and_then(Value::as_f64),
                        y: payload.get("y").and_then(Value::as_f64),
                    },
                );
            }
            "ATTR" => {
                let key = payload.get("key").and_then(Value::as_str).unwrap_or("");
                let value = payload.get("value").and_then(Value::as_str).unwrap_or("");
                let parent = payload.get("parentId").and_then(Value::as_str).unwrap_or("");

                if key == "Designator" && !value.is_empty() {
                    if let Some(component) = components.get_mut(parent) {
                        component.reference = Some(value.to_string());
                    }
                } else if key == "Global Net Name" && !value.is_empty() {
                    netlist.add_net(value);
                }
            }
            _ => {}
        }
    }

    let mut items: Vec<NetlistComponent> = components.into_values().collect();
    items.sort_by(|a, b| a.id.cmp(&b.id));
    netlist.components.extend(items);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mini_project() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mini/mini.eprj3");
        let netlist = parse_eprj3_netlist(fixture.to_str().unwrap()).unwrap();
        assert_eq!(netlist.components.len(), 2);
        assert_eq!(netlist.components[0].reference.as_deref(), Some("R1"));
        assert_eq!(netlist.nets.len(), 2);
        assert_eq!(netlist.nets[0].name, "GND");
        assert_eq!(netlist.nets[1].name, "VCC");
    }
}
