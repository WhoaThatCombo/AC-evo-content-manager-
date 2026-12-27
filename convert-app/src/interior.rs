//! Por qué un coche se queda sin interior. El conversor solo lleva al habitáculo lo que cuelga de un
//! nodo llamado exactamente COCKPIT_HR o STEER_HR; lo demás acaba fuera o se descarta sin decirlo.

use std::path::Path;

use aceconv::ac1::car::Car;
use aceconv::ac1::kn5::{Node, NodeKind};
use anyhow::Result;

#[derive(Default)]
struct Found {
    /// Triángulos que sí irán al interior.
    interior: usize,
    /// Nodos de habitáculo apagados en el modelo, con sus triángulos.
    off: Vec<(String, usize)>,
    /// Triángulos del habitáculo de baja calidad, que el conversor no usa.
    low: usize,
    /// Nodos con nombre de habitáculo fuera de COCKPIT_HR.
    suspects: Vec<(String, usize)>,
}

const HINTS: [&str; 8] = ["COCKPIT", "INTERIOR", "STEER", "SEAT", "DASH", "CABIN", "INT_", "DOOR_PANEL"];

/// Triángulos de un nodo. Con `hidden`, también los de las ramas apagadas, que el conversor se salta.
fn triangles(node: &Node, hidden: bool) -> usize {
    if !node.active && !hidden {
        return 0;
    }
    let own = match &node.kind {
        NodeKind::Mesh(m) if m.renderable && m.visible => m.index_count() / 3,
        _ => 0,
    };
    own + node.children.iter().map(|n| triangles(n, hidden)).sum::<usize>()
}

fn walk(node: &Node, active: bool, found: &mut Found) {
    let name = node.name.to_ascii_uppercase();
    let active = active && node.active;
    let folder = matches!(node.kind, NodeKind::Transform(_));
    if name == "COCKPIT_LR" {
        found.low += triangles(node, true);
        return;
    }
    if folder && (name == "COCKPIT_HR" || name == "STEER_HR") {
        let shown = if active { triangles(node, false) } else { 0 };
        found.interior += shown;
        let all = triangles(node, true);
        if shown == 0 && all > 0 {
            found.off.push((node.name.clone(), all));
        }
        return;
    }
    let cabin = folder && HINTS.iter().any(|h| name.contains(h));
    // Dentro de una pieza con otro nombre puede estar el COCKPIT_HR de verdad.
    if cabin && !has_cockpit(node) {
        let count = triangles(node, true);
        if count > 0 {
            found.suspects.push((node.name.clone(), count));
        }
        return;
    }
    node.children.iter().for_each(|n| walk(n, active, found));
}

fn has_cockpit(node: &Node) -> bool {
    let own = |n: &str| ["COCKPIT_HR", "STEER_HR", "COCKPIT_LR"].iter().any(|c| n.eq_ignore_ascii_case(c));
    node.children.iter().any(|n| own(&n.name) || has_cockpit(n))
}

fn verdict(found: &Found) -> String {
    match found {
        f if f.interior > 0 => format!("Interior: el modelo trae uno que el conversor reconoce ({} triángulos)", f.interior),
        f if !f.off.is_empty() => "Interior: existe, pero está apagado en el modelo y el conversor se lo salta".into(),
        f if !f.suspects.is_empty() => "Interior: hay piezas de habitáculo, pero no cuelgan de COCKPIT_HR".into(),
        f if f.low > 0 => "Interior: solo trae la versión de baja calidad, que el conversor no usa".into(),
        _ => "Interior: el modelo no trae ninguno reconocible".into(),
    }
}

pub fn report(dir: &Path) -> Result<String> {
    let car = Car::open(dir)?;
    let kn5 = car.kn5()?;
    let mut found = Found::default();
    kn5.root.children.iter().for_each(|n| walk(n, true, &mut found));
    let mut lines = vec![format!("Modelo: {}", car.kn5_path.file_name().unwrap_or_default().to_string_lossy())];
    lines.push(verdict(&found));
    let list = |title: &str, items: &[(String, usize)]| {
        items.iter().take(20).map(|(n, t)| format!("{title}: {n} ({t} triángulos)")).collect::<Vec<_>>()
    };
    lines.extend(list("Apagado", &found.off));
    lines.extend(list("Fuera de COCKPIT_HR", &found.suspects));
    if found.low > 0 {
        lines.push(format!("COCKPIT_LR: {} triángulos", found.low));
    }
    let top: Vec<String> = kn5.root.children.iter().take(60).map(|n| if n.active { n.name.clone() } else { format!("{} (apagado)", n.name) }).collect();
    lines.push(format!("Nodos principales: {}", top.join(", ")));
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use aceconv::ac1::kn5::Mesh;

    use super::*;

    fn folder(name: &str, active: bool, children: Vec<Node<'static>>) -> Node<'static> {
        Node { kind: NodeKind::Transform([0.0; 16]), name: name.into(), active, children }
    }

    fn mesh() -> Node<'static> {
        let mesh = Mesh {
            cast_shadows: true,
            visible: true,
            transparent: false,
            skin_bones: Vec::new(),
            vertex_count: 3,
            stride: 11,
            vertex_bytes: &[0; 132],
            index_bytes: vec![0; 6].into(),
            material_id: 0,
            layer: 0,
            lod_in: 0.0,
            lod_out: 0.0,
            renderable: true,
        };
        Node { kind: NodeKind::Mesh(mesh), name: "g".into(), active: true, children: Vec::new() }
    }

    fn says(car: Node) -> String {
        let mut found = Found::default();
        walk(&car, true, &mut found);
        verdict(&found)
    }

    #[test]
    fn every_way_to_lose_the_interior_is_told_apart() {
        let car = |inside| folder("BODY", true, vec![mesh(), inside]);
        assert!(says(car(folder("cockpit_hr", true, vec![mesh()]))).contains("reconoce (1 "));
        assert!(says(car(folder("COCKPIT_HR", false, vec![mesh()]))).contains("apagado"));
        assert!(says(car(folder("X", false, vec![folder("COCKPIT_HR", true, vec![mesh()])]))).contains("apagado"));
        assert!(says(car(folder("INTERIOR_MAIN", true, vec![mesh()]))).contains("no cuelgan"));
        assert!(says(car(folder("INTERIOR", true, vec![folder("COCKPIT_HR", true, vec![mesh()])]))).contains("reconoce"));
        assert!(says(car(folder("COCKPIT_LR", true, vec![mesh()]))).contains("baja calidad"));
        assert!(says(car(folder("CHASSIS", true, vec![mesh()]))).contains("ninguno"));
    }
}
