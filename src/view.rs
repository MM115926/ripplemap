//! Where each file goes in the drawing: the whole project, or one file with what is around it.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::map::{Join, Map};

/// More than this is a stain, not a map
const SHOWN: usize = 350;
const COLUMN: usize = 18;

#[derive(Clone)]
pub struct Node {
    pub file: usize,
    pub path: String,
    pub label: String,
    /// What it uses of the file in the middle, or the other way round
    pub detail: String,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    /// Files of the same folder share it
    pub group: usize,
    /// Around a file: -1 what it uses, 0 itself, 1 what uses it, 2 what is reached through those, 3 notes
    pub side: i8,
}

pub struct Line {
    pub from: usize,
    pub to: usize,
    pub join: Join,
}

pub struct View {
    pub focus: Option<usize>,
    pub nodes: Vec<Node>,
    pub lines: Vec<Line>,
    pub groups: Vec<String>,
    pub hidden: usize,
}

fn group(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}

impl Map {
    fn node(&self, file: usize, groups: &mut Vec<String>) -> Node {
        let path = &self.files[file].path;
        let folder = group(path);
        let group = groups.iter().position(|g| g == folder).unwrap_or_else(|| {
            groups.push(folder.to_owned());
            groups.len() - 1
        });
        let users = self.used[file].len() as f32;
        Node { file, path: path.clone(), label: path.rsplit('/').next().unwrap_or("").to_owned(), detail: String::new(),
               x: 0.0, y: 0.0, size: 6.0 + 3.0 * users.sqrt(), group, side: 0 }
    }

    /// `before` keeps each file where it was in an earlier drawing.
    pub fn whole(&self, before: Option<&View>) -> View {
        let weight = |f: usize| self.uses[f].len() + self.used[f].len();
        let mut order: Vec<usize> = (0..self.files.len()).filter(|&f| weight(f) > 0 || self.files[f].code).collect();
        order.sort_by_key(|&f| (std::cmp::Reverse(weight(f)), f));
        order.truncate(SHOWN);
        let mut groups = Vec::new();
        let mut nodes: Vec<Node> = order.iter().map(|&f| self.node(f, &mut groups)).collect();
        let at: HashMap<usize, usize> = order.iter().enumerate().map(|(n, &f)| (f, n)).collect();
        let mut lines: Vec<Line> = Vec::new();
        for edge in &self.edges {
            if let (Some(&from), Some(&to)) = (at.get(&edge.from), at.get(&edge.to)) {
                lines.push(Line { from, to, join: edge.join });
            }
        }
        let kept = before.map(|v| v.nodes.iter().map(|n| (n.path.as_str(), (n.x, n.y))).collect()).unwrap_or_default();
        spread(&mut nodes, &lines, groups.len(), &kept);
        View { focus: None, nodes, lines, groups, hidden: self.files.len() - order.len() }
    }

    pub fn around(&self, file: usize) -> View {
        let mut groups = Vec::new();
        let mut nodes = vec![self.node(file, &mut groups)];
        let mut at = HashMap::from([(file, 0)]);
        let mut sides: [Vec<usize>; 4] = Default::default(); // uses, used by, further, notes
        let mut details: HashMap<usize, Vec<String>> = HashMap::new();
        for (list, incoming) in [(&self.used[file], true), (&self.uses[file], false)] {
            for &e in list {
                let edge = &self.edges[e];
                let other = if incoming { edge.from } else { edge.to };
                details.entry(other).or_default().extend(edge.names.iter().filter(|n| !n.0.is_empty()).map(|n| n.0.clone()));
                if !sides.iter().any(|s| s.contains(&other)) {
                    sides[if edge.join == Join::Note { 3 } else if incoming { 1 } else { 0 }].push(other);
                }
            }
        }
        let mut way = HashMap::new();
        for (other, steps, through) in self.reached(file) {
            way.insert(other, through);
            if steps > 1 && !sides.iter().any(|s| s.contains(&other)) {
                sides[2].push(other);
            }
        }
        let hidden = sides[2].len().saturating_sub(3 * COLUMN);
        sides[2].truncate(3 * COLUMN);
        let (mut left, mut right) = (-300.0, 300.0);
        for (files, side) in [(&sides[0], -1i8), (&sides[1], 1), (&sides[2], 2)] {
            for column in files.chunks(COLUMN) {
                for (n, &other) in column.iter().enumerate() {
                    let mut node = self.node(other, &mut groups);
                    node.x = if side < 0 { left } else { right };
                    node.y = (n as f32 - (column.len() - 1) as f32 / 2.0) * 52.0;
                    node.side = side;
                    node.detail = details.get(&other).map_or(String::new(), |d| {
                        d[..d.len().min(4)].join(", ") + if d.len() > 4 { "…" } else { "" }
                    });
                    at.insert(other, nodes.len());
                    nodes.push(node);
                }
                if side < 0 { left -= 270.0 } else { right += 270.0 }
            }
        }
        for (n, &other) in sides[3].iter().enumerate() {
            let mut node = self.node(other, &mut groups);
            node.y = 110.0 + n as f32 * 52.0;
            node.side = 3;
            at.insert(other, nodes.len());
            nodes.push(node);
        }
        let mut lines = Vec::new();
        for edge in &self.edges {
            if let (Some(&from), Some(&to)) = (at.get(&edge.from), at.get(&edge.to)) {
                // Only what explains the drawing: this file's own lines and one way to each far one
                if from == 0 || to == 0 || (nodes[from].side == 2 && way.get(&edge.from) == Some(&edge.to)) {
                    lines.push(Line { from, to, join: edge.join });
                }
            }
        }
        View { focus: Some(file), nodes, lines, groups, hidden }
    }

    pub fn view_json(&self, focus: Option<usize>) -> Value {
        let view = match focus {
            Some(file) => self.around(file),
            None => self.whole(None),
        };
        json!({
            "focus": view.focus.map(|f| self.files[f].path.clone()),
            "about": view.focus.map(|f| self.files[f].about.clone()),
            "text": view.focus.and_then(|f| self.impact(f, None).ok()),
            "compiler": {"on": self.compiler.on, "running": self.compiler.running, "offer": self.compiler.offer, "note": self.compiler.note},
            "files": self.files.len(), "hidden": view.hidden, "groups": view.groups,
            "nodes": view.nodes.iter().map(|n| json!({"path": n.path, "label": n.label, "detail": n.detail, "x": n.x.round(),
                "y": n.y.round(), "size": n.size, "group": n.group, "side": n.side})).collect::<Vec<_>>(),
            "lines": view.lines.iter().map(|l| json!([l.from, l.to, l.join.name()])).collect::<Vec<_>>(),
        })
    }
}

/// Files push each other away; a line, or the same folder, pulls them together.
fn spread(nodes: &mut [Node], lines: &[Line], groups: usize, kept: &HashMap<&str, (f32, f32)>) {
    let count = nodes.len();
    if count == 0 {
        return;
    }
    let ring = 60.0 * (count as f32).sqrt();
    for (n, node) in nodes.iter_mut().enumerate() {
        let angle = node.group as f32 / groups.max(1) as f32 * std::f32::consts::TAU;
        let own = n as f32 * 2.399_963; // the golden angle: no two start on the same spot
        node.x = angle.cos() * ring + own.cos() * (20.0 + 6.0 * (n as f32).sqrt());
        node.y = angle.sin() * ring + own.sin() * (20.0 + 6.0 * (n as f32).sqrt());
    }
    let mut turns = 260;
    if !kept.is_empty() {
        turns = 60;
        for n in 0..count {
            // A new file starts beside one it is joined to
            let near = || lines.iter().filter_map(|l| if l.from == n { Some(l.to) } else if l.to == n { Some(l.from) } else { None })
                .find_map(|o| kept.get(nodes[o].path.as_str())).map(|p| (p.0 + 30.0, p.1 + 30.0));
            if let Some((x, y)) = kept.get(nodes[n].path.as_str()).copied().or_else(near) {
                (nodes[n].x, nodes[n].y) = (x, y);
            }
        }
    }
    let mut push = vec![(0f32, 0f32); count];
    for turn in 0..turns {
        push.fill((0.0, 0.0));
        let mut middle = vec![(0f32, 0f32, 0f32); groups];
        for (i, a) in nodes.iter().enumerate() {
            let m = &mut middle[a.group];
            *m = (m.0 + a.x, m.1 + a.y, m.2 + 1.0);
            for (j, b) in nodes.iter().enumerate().skip(i + 1) {
                let (dx, dy) = (a.x - b.x, a.y - b.y);
                let far = (dx * dx + dy * dy).max(16.0);
                let force = 5200.0 / far;
                let (fx, fy) = (dx / far.sqrt() * force, dy / far.sqrt() * force);
                push[i] = (push[i].0 + fx, push[i].1 + fy);
                push[j] = (push[j].0 - fx, push[j].1 - fy);
            }
        }
        for line in lines {
            let (a, b) = (&nodes[line.from], &nodes[line.to]);
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let far = (dx * dx + dy * dy).sqrt().max(1.0);
            let pull = (far - 110.0) * 0.012;
            let (fx, fy) = (dx / far * pull, dy / far * pull);
            push[line.from] = (push[line.from].0 + fx, push[line.from].1 + fy);
            push[line.to] = (push[line.to].0 - fx, push[line.to].1 - fy);
        }
        let most = if kept.is_empty() { 40.0 * (1.0 - turn as f32 / turns as f32) + 1.0 } else { 2.0 };
        for (node, (fx, fy)) in nodes.iter_mut().zip(&push) {
            let (sx, sy, n) = middle[node.group];
            let fx = fx + (sx / n - node.x) * 0.05 - node.x * 0.008;
            let fy = fy + (sy / n - node.y) * 0.05 - node.y * 0.008;
            let force = (fx * fx + fy * fy).sqrt().max(0.001);
            node.x += fx / force * force.min(most);
            node.y += fy / force * force.min(most);
        }
    }
}
