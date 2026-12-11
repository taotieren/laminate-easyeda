use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use laminate_core::{
    error::EdaError,
    netlist::{
        validate_netlist, Netlist, NetlistComponent, NetlistPinDef, NetlistPinRef,
    },
};
use serde_json::Value;

#[derive(Default)]
struct RawSymbol {
    pins: Vec<(String, f64, f64)>,
}

#[derive(Clone)]
struct RawComponent {
    id: String,
    x: f64,
    y: f64,
    rotation: i64,
    mirror: bool,
    symbol: Option<String>,
    reference: Option<String>,
    global_net: Option<String>,
}

#[derive(Clone)]
struct RawLine {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    group: String,
}

#[derive(Default)]
struct Document {
    symbols: HashMap<String, RawSymbol>,
    components: Vec<RawComponent>,
    lines: Vec<RawLine>,
    wire_nets: HashMap<String, String>,
    extra_nets: Vec<String>,
}

pub fn parse_eprj3_netlist(path: &str) -> Result<Netlist, EdaError> {
    let root = fs::canonicalize(path).map_err(|err| EdaError::Backend(err.to_string()))?;
    let mut files = Vec::new();
    if root.is_file() {
        files.push(root.clone());
    } else {
        collect_esch2(&root, &mut files)?;
    }
    files.sort();

    let mut document = Document::default();
    let mut skipped = 0usize;
    for file in &files {
        parse_file(file, &mut document, &mut skipped)?;
    }

    let mut netlist = build_netlist(&document, root.to_string_lossy().to_string());
    if files.is_empty() {
        netlist.warn("no .esch2 files found");
    }
    if skipped > 0 {
        netlist.warn(format!("skipped {skipped} malformed lines"));
    }
    Ok(netlist)
}

fn collect_esch2(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), EdaError> {
    let entries = fs::read_dir(dir).map_err(|err| EdaError::Backend(err.to_string()))?;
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

fn parse_document_line(line: &str) -> Option<(Value, Value)> {
    let (meta_text, payload_text) = line.split_once("||")?;
    let meta = serde_json::from_str(meta_text).ok()?;
    let payload_text = payload_text.trim_end_matches('|');
    let payload = if payload_text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(payload_text).ok()?
    };
    Some((meta, payload))
}

fn flush_symbol(
    document: &mut Document,
    section: &str,
    uuid: &Option<String>,
    pins: &[(String, f64, f64)],
    pin_numbers: &HashMap<String, String>,
) {
    if section != "SYMBOL" {
        return;
    }
    let Some(uuid) = uuid else {
        return;
    };
    let resolved = pins
        .iter()
        .map(|(id, x, y)| {
            (
                pin_numbers.get(id).cloned().unwrap_or_default(),
                *x,
                *y,
            )
        })
        .collect();
    document.symbols.insert(uuid.clone(), RawSymbol { pins: resolved });
}

fn parse_file(file: &Path, document: &mut Document, skipped: &mut usize) -> Result<(), EdaError> {
    let text = fs::read_to_string(file).map_err(|err| EdaError::Backend(err.to_string()))?;
    let mut section = String::new();
    let mut symbol_uuid: Option<String> = None;
    let mut pin_numbers: HashMap<String, String> = HashMap::new();
    let mut pins: Vec<(String, f64, f64)> = Vec::new();

    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let Some((meta, payload)) = parse_document_line(line) else {
            *skipped += 1;
            continue;
        };
        let kind = meta.get("type").and_then(Value::as_str).unwrap_or("");

        if kind == "DOCHEAD" {
            flush_symbol(document, &section, &symbol_uuid, &pins, &pin_numbers);
            section = payload
                .get("docType")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            symbol_uuid = payload
                .get("uuid")
                .and_then(Value::as_str)
                .map(str::to_string);
            pin_numbers.clear();
            pins.clear();
            continue;
        }

        match kind {
            "PIN" if section == "SYMBOL" => {
                let Some(id) = meta.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let Some(x) = payload.get("x").and_then(Value::as_f64) else {
                    continue;
                };
                let Some(y) = payload.get("y").and_then(Value::as_f64) else {
                    continue;
                };
                pins.push((id.to_string(), x, y));
            }
            "ATTR" => {
                let key = payload.get("key").and_then(Value::as_str).unwrap_or("");
                let value = payload.get("value").and_then(Value::as_str).unwrap_or("");
                let parent = payload.get("parentId").and_then(Value::as_str).unwrap_or("");
                if section == "SYMBOL" {
                    if key == "Pin Number" && !parent.is_empty() {
                        pin_numbers.insert(parent.to_string(), value.to_string());
                    }
                    continue;
                }
                if section != "SCH_PAGE" {
                    continue;
                }
                match key {
                    "Symbol" => {
                        if let Some(component) = document.components.iter_mut().find(|c| c.id == parent) {
                            component.symbol = Some(value.to_string());
                        }
                    }
                    "Designator" => {
                        if let Some(component) = document.components.iter_mut().find(|c| c.id == parent) {
                            component.reference = Some(value.to_string());
                        }
                    }
                    "Global Net Name" if !value.is_empty() => {
                        if parent.is_empty() {
                            document.extra_nets.push(value.to_string());
                        } else if let Some(component) =
                            document.components.iter_mut().find(|c| c.id == parent)
                        {
                            component.global_net = Some(value.to_string());
                        }
                    }
                    "NET" if !value.is_empty() && !parent.is_empty() => {
                        document.wire_nets.insert(parent.to_string(), value.to_string());
                    }
                    _ => {}
                }
            }
            "COMPONENT" if section == "SCH_PAGE" => {
                let Some(id) = meta.get("id").and_then(Value::as_str) else {
                    continue;
                };
                document.components.push(RawComponent {
                    id: id.to_string(),
                    x: payload.get("x").and_then(Value::as_f64).unwrap_or(0.0),
                    y: payload.get("y").and_then(Value::as_f64).unwrap_or(0.0),
                    rotation: payload
                        .get("rotation")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                    mirror: payload
                        .get("isMirror")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    symbol: None,
                    reference: None,
                    global_net: None,
                });
            }
            "LINE" if section == "SCH_PAGE" => {
                let Some(group) = payload.get("lineGroup").and_then(Value::as_str) else {
                    continue;
                };
                let Some(x1) = payload.get("startX").and_then(Value::as_f64) else {
                    continue;
                };
                let Some(y1) = payload.get("startY").and_then(Value::as_f64) else {
                    continue;
                };
                let Some(x2) = payload.get("endX").and_then(Value::as_f64) else {
                    continue;
                };
                let Some(y2) = payload.get("endY").and_then(Value::as_f64) else {
                    continue;
                };
                document.lines.push(RawLine {
                    x1,
                    y1,
                    x2,
                    y2,
                    group: group.to_string(),
                });
            }
            _ => {}
        }
    }
    flush_symbol(document, &section, &symbol_uuid, &pins, &pin_numbers);
    Ok(())
}

fn transform_pin(x: f64, y: f64, rotation: i64, mirror: bool) -> (f64, f64) {
    let x = if mirror { -x } else { x };
    match rotation.rem_euclid(360) {
        0 => (x, y),
        90 => (-y, x),
        180 => (-x, -y),
        270 => (y, -x),
        _ => (x, y),
    }
}

fn point_key(x: f64, y: f64) -> (i64, i64) {
    ((x * 1000.0).round() as i64, (y * 1000.0).round() as i64)
}

#[derive(Default)]
struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn add(&mut self) -> usize {
        let index = self.parent.len();
        self.parent.push(index);
        index
    }

    fn find(&mut self, mut index: usize) -> usize {
        while self.parent[index] != index {
            self.parent[index] = self.parent[self.parent[index]];
            index = self.parent[index];
        }
        index
    }

    fn union(&mut self, a: usize, b: usize) {
        let a = self.find(a);
        let b = self.find(b);
        if a != b {
            self.parent[b] = a;
        }
    }
}

fn intern_point(
    uf: &mut UnionFind,
    index: &mut HashMap<(i64, i64), usize>,
    x: f64,
    y: f64,
) -> usize {
    let key = point_key(x, y);
    if let Some(&found) = index.get(&key) {
        return found;
    }
    let created = uf.add();
    index.insert(key, created);
    created
}

fn absolute_pins(component: &RawComponent, symbol: &RawSymbol) -> Vec<(String, f64, f64)> {
    symbol
        .pins
        .iter()
        .map(|(number, lx, ly)| {
            let (dx, dy) = transform_pin(*lx, *ly, component.rotation, component.mirror);
            (number.clone(), component.x + dx, component.y + dy)
        })
        .collect()
}

fn build_netlist(document: &Document, source: String) -> Netlist {
    let mut netlist = Netlist::new(source);
    let mut uf = UnionFind::default();
    let mut point_index: HashMap<(i64, i64), usize> = HashMap::new();

    for line in &document.lines {
        let start = intern_point(&mut uf, &mut point_index, line.x1, line.y1);
        let end = intern_point(&mut uf, &mut point_index, line.x2, line.y2);
        uf.union(start, end);
    }

    let mut components = Vec::new();
    let mut pin_roots: HashMap<usize, Vec<NetlistPinRef>> = HashMap::new();
    for component in &document.components {
        let mut pins = Vec::new();
        if let Some(symbol) = component
            .symbol
            .as_ref()
            .and_then(|uuid| document.symbols.get(uuid))
        {
            for (number, x, y) in absolute_pins(component, symbol) {
                pins.push(NetlistPinDef { number: number.clone(), x, y });
                if let Some(&index) = point_index.get(&point_key(x, y)) {
                    let root = uf.find(index);
                    pin_roots.entry(root).or_default().push(NetlistPinRef {
                        component: component.id.clone(),
                        pin: number,
                    });
                }
            }
        }
        components.push(NetlistComponent {
            id: component.id.clone(),
            reference: component.reference.clone(),
            x: Some(component.x),
            y: Some(component.y),
            pins,
        });
    }

    let mut names: HashMap<usize, String> = HashMap::new();
    for component in &document.components {
        let Some(name) = &component.global_net else {
            continue;
        };
        if let Some(symbol) = component
            .symbol
            .as_ref()
            .and_then(|uuid| document.symbols.get(uuid))
        {
            for (_, x, y) in absolute_pins(component, symbol) {
                if let Some(&index) = point_index.get(&point_key(x, y)) {
                    names.insert(uf.find(index), name.clone());
                }
            }
        }
        if !netlist.nets.iter().any(|net| net.name == *name) {
            netlist.add_net(name);
        }
    }
    for name in &document.extra_nets {
        if !netlist.nets.iter().any(|net| net.name == *name) {
            netlist.add_net(name);
        }
    }
    for (wire_id, name) in &document.wire_nets {
        if let Some(line) = document.lines.iter().find(|line| &line.group == wire_id) {
            let index = intern_point(&mut uf, &mut point_index, line.x1, line.y1);
            names.insert(uf.find(index), name.clone());
        }
        if !netlist.nets.iter().any(|net| net.name == *name) {
            netlist.add_net(name);
        }
    }

    let mut roots: Vec<usize> = pin_roots.keys().copied().collect();
    roots.sort_by_key(|root| {
        pin_roots[root]
            .first()
            .map(|pin| (pin.component.clone(), pin.pin.clone()))
            .unwrap_or_default()
    });
    let mut anonymous = 1;
    for root in roots {
        if !names.contains_key(&root) {
            names.insert(root, format!("N${anonymous}"));
            anonymous += 1;
        }
        let name = names[&root].clone();
        let mut unique: Vec<NetlistPinRef> =
            pin_roots[&root].iter().cloned().collect::<HashSet<_>>().into_iter().collect();
        unique.sort_by(|a, b| a.component.cmp(&b.component).then_with(|| a.pin.cmp(&b.pin)));
        if !netlist.nets.iter().any(|net| net.name == name) {
            netlist.add_net(&name);
        }
        for pin in unique {
            let _ = netlist.connect_pin(&name, pin);
        }
    }

    components.sort_by(|a, b| {
        a.reference
            .cmp(&b.reference)
            .then_with(|| a.id.cmp(&b.id))
    });
    for net in &mut netlist.nets {
        net.pins.sort_by(|a, b| a.component.cmp(&b.component).then_with(|| a.pin.cmp(&b.pin)));
    }
    netlist.nets.sort_by(|a, b| a.name.cmp(&b.name));
    netlist.components = components;

    if let Err(err) = validate_netlist(&netlist) {
        netlist.warn(format!("invariant violation: {err}"));
    }
    netlist
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
            .to_string_lossy()
            .to_string()
    }

    #[test]
    fn parses_mini_project() {
        let netlist = parse_eprj3_netlist(&fixture("mini/mini.eprj3")).unwrap();
        assert_eq!(netlist.components.len(), 2);
        assert_eq!(netlist.components[0].reference.as_deref(), Some("R1"));
        assert_eq!(netlist.nets.len(), 2);
        assert_eq!(netlist.nets[0].name, "GND");
        assert_eq!(netlist.nets[1].name, "VCC");
    }

    #[test]
    fn extracts_pin_connectivity() {
        let netlist = parse_eprj3_netlist(&fixture("wired/wired.eprj3")).unwrap();
        let resistor = netlist
            .components
            .iter()
            .find(|component| component.reference.as_deref() == Some("R1"))
            .unwrap();
        assert_eq!(resistor.pins.len(), 2);
        assert_eq!(resistor.pins[0].number, "1");
        assert_eq!(resistor.pins[0].y, 80.0);

        let gnd = netlist.nets.iter().find(|net| net.name == "GND").unwrap();
        let vcc = netlist.nets.iter().find(|net| net.name == "VCC").unwrap();
        assert_eq!(gnd.pins.len(), 2);
        assert_eq!(gnd.pins[1].component, "R1");
        assert_eq!(gnd.pins[1].pin, "2");
        assert_eq!(vcc.pins.len(), 2);
        assert_eq!(vcc.pins[0].component, "R1");
        assert_eq!(vcc.pins[0].pin, "1");
        assert!(netlist.warnings.is_empty(), "{:?}", netlist.warnings);
    }

    #[test]
    fn transforms_rotation_and_mirror() {
        assert_eq!(transform_pin(20.0, 0.0, 90, false), (0.0, 20.0));
        assert_eq!(transform_pin(20.0, 0.0, 180, false), (-20.0, 0.0));
        assert_eq!(transform_pin(20.0, 0.0, 0, true), (-20.0, 0.0));
    }
}
