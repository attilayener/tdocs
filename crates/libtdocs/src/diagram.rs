//! Simple Mermaid flowcharts as box drawings. Anything it does not fully understand is left alone, so
//! a diagram is never shown with parts missing.

mod layered;
mod sequence;

/// Widest drawing made; what would be wider is listed instead.
const MAX_WIDTH: usize = 90;

#[derive(Debug, PartialEq)]
struct Edge {
    from: usize,
    to: usize,
    label: String,
}

#[derive(Clone, Copy)]
enum Direction {
    LeftRight,
    RightLeft,
    TopDown,
    BottomTop,
}

impl Direction {
    fn down(self) -> bool {
        matches!(self, Self::TopDown | Self::BottomTop)
    }

    fn reversed(self) -> bool {
        matches!(self, Self::RightLeft | Self::BottomTop)
    }

    fn arrow(self) -> &'static str {
        match self {
            Self::LeftRight => "───►",
            Self::RightLeft => "◄───",
            Self::TopDown => "▼",
            Self::BottomTop => "▲",
        }
    }
}

/// Draws the source of a `graph` or `flowchart` block as text lines, or `None` when the block holds
/// anything other than plain nodes and links (subgraphs, styles, other diagram types).
pub fn flowchart(source: &str) -> Option<Vec<String>> {
    let mut lines = source.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("%%"));
    let mut head = lines.next()?.split_whitespace();
    if !matches!(head.next()?, "graph" | "flowchart") {
        return None;
    }
    let direction = match head.next().unwrap_or("TD").trim_end_matches(';') {
        "LR" => Direction::LeftRight,
        "RL" => Direction::RightLeft,
        "TD" | "TB" => Direction::TopDown,
        "BT" => Direction::BottomTop,
        _ => return None,
    };
    let mut ids: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut edges: Vec<Edge> = Vec::new();
    for line in lines {
        let mut rest = line.trim_end_matches(';').trim();
        let mut previous: Option<(usize, String)> = None;
        loop {
            let (id, label, after) = node(rest)?;
            let at = match ids.iter().position(|known| *known == id) {
                Some(at) => at,
                None => {
                    ids.push(id.clone());
                    labels.push(id);
                    ids.len() - 1
                }
            };
            if let Some(label) = label {
                labels[at] = label;
            }
            if let Some((from, text)) = previous.take() {
                edges.push(Edge { from, to: at, label: text });
            }
            rest = after.trim_start();
            if rest.is_empty() {
                break;
            }
            let (text, after) = link(rest)?;
            previous = Some((at, text));
            rest = after.trim_start();
        }
    }
    if labels.is_empty() {
        return None;
    }
    if let Some(mut order) = chain(labels.len(), &edges) {
        if direction.reversed() {
            order.reverse();
        }
        let plain = edges.iter().all(|e| e.label.is_empty());
        if plain && direction.down() {
            return Some(stacked(&order, &labels, direction.arrow()));
        }
        if plain && order.iter().map(|&n| width(&labels[n]) + 4).sum::<usize>() + (order.len() - 1) * 4 <= MAX_WIDTH {
            return Some(side_by_side(&order, &labels, direction.arrow()));
        }
    }
    if edges.is_empty() {
        return Some(labels.iter().map(|l| format!("[ {l} ]")).collect());
    }
    if let Some(drawn) = layered::draw(&labels, &edges, MAX_WIDTH) {
        return Some(drawn);
    }
    let widest = edges.iter().map(|e| width(&labels[e.from])).max().unwrap_or(0);
    Some(
        edges
            .iter()
            .map(|e| {
                let link = if e.label.is_empty() { "───►".to_string() } else { format!("── {} ──►", e.label) };
                format!("{}{} {link} {}", labels[e.from], " ".repeat(widest - width(&labels[e.from])), labels[e.to])
            })
            .collect(),
    )
}

/// Draws the source of a plain `sequenceDiagram` block, or `None` when it holds
/// anything other than participants and `->>` / `-->>` messages.
pub fn sequence(source: &str) -> Option<Vec<String>> {
    sequence::draw(source)
}

fn width(text: &str) -> usize {
    text.chars().count()
}

/// A node at the start of `text`: its id, its label if one is given, and what follows.
fn node(text: &str) -> Option<(String, Option<String>, &str)> {
    let end = text.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    let (id, rest) = text.split_at(end);
    for (open, close) in [("((", "))"), ("{{", "}}"), ("([", "])"), ("[[", "]]"), ("[", "]"), ("(", ")"), ("{", "}")] {
        if let Some(inner) = rest.strip_prefix(open) {
            let at = inner.find(close)?;
            let label = inner[..at].trim().trim_matches('"').trim().to_string();
            return Some((id.to_string(), Some(label), &inner[at + close.len()..]));
        }
    }
    Some((id.to_string(), None, rest))
}

/// A link at the start of `text`: its label (maybe empty) and what follows.
fn link(text: &str) -> Option<(String, &str)> {
    let arrow = ["-.->", "==>", "-->", "---"].iter().find(|a| text.starts_with(**a))?;
    let rest = &text[arrow.len()..];
    if let Some(inner) = rest.trim_start().strip_prefix('|') {
        let at = inner.find('|')?;
        return Some((inner[..at].trim().trim_matches('"').to_string(), &inner[at + 1..]));
    }
    Some((String::new(), rest))
}

/// The nodes in order, when the links make one unbranched path through all of them.
fn chain(count: usize, edges: &[Edge]) -> Option<Vec<usize>> {
    if edges.len() + 1 != count {
        return None;
    }
    let mut at = (0..count).find(|&n| edges.iter().all(|e| e.to != n))?;
    let mut order = vec![at];
    while let Some(edge) = edges.iter().find(|e| e.from == at) {
        if edges.iter().filter(|e| e.from == at).count() > 1 || order.contains(&edge.to) {
            return None;
        }
        at = edge.to;
        order.push(at);
    }
    (order.len() == count).then_some(order)
}

fn side_by_side(order: &[usize], labels: &[String], arrow: &str) -> Vec<String> {
    let mut rows = vec![String::new(), String::new(), String::new()];
    for (i, &n) in order.iter().enumerate() {
        let bar = "─".repeat(width(&labels[n]) + 2);
        if i > 0 {
            rows[0].push_str("    ");
            rows[1].push_str(arrow);
            rows[2].push_str("    ");
        }
        rows[0].push_str(&format!("┌{bar}┐"));
        rows[1].push_str(&format!("│ {} │", labels[n]));
        rows[2].push_str(&format!("└{bar}┘"));
    }
    rows
}

fn stacked(order: &[usize], labels: &[String], arrow: &str) -> Vec<String> {
    let inner = order.iter().map(|&n| width(&labels[n])).max().unwrap_or(0) + 2;
    let mut rows = Vec::new();
    for (i, &n) in order.iter().enumerate() {
        if i > 0 {
            rows.push(format!("{}{}", " ".repeat(inner / 2 + 1), arrow));
        }
        let pad = inner - 1 - width(&labels[n]);
        rows.push(format!("┌{}┐", "─".repeat(inner)));
        rows.push(format!("│ {}{}│", labels[n], " ".repeat(pad)));
        rows.push(format!("└{}┘", "─".repeat(inner)));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_chain_is_drawn_as_boxes() {
        let drawn = flowchart("graph LR\n  A[Add file] --> B[Pack] --> C[Read]").unwrap();
        assert_eq!(drawn, [
            "┌──────────┐    ┌──────┐    ┌──────┐",
            "│ Add file │───►│ Pack │───►│ Read │",
            "└──────────┘    └──────┘    └──────┘",
        ]);
    }

    #[test]
    fn branches_are_drawn_with_their_labels() {
        let drawn = flowchart("flowchart TD\n  K{Key} -->|yes| W[Places]\n  K -->|no| E[Data]").unwrap().join("\n");
        for part in ["│ Key │", "│ Places │", "│ Data │", "yes", "no", "▼"] {
            assert!(drawn.contains(part), "{part} missing in\n{drawn}");
        }
        assert_eq!(drawn.matches('▼').count(), 2, "{drawn}");
    }

    #[test]
    fn a_link_may_pass_layers_and_links_may_meet() {
        let source = "flowchart TD\n F{Full?} -->|yes| P[Pick]\n F -->|no| I[Idle]\n P --> O{Overlap?}\n O -->|yes| X[Merge]\n O -->|no| V[Move]\n X --> I";
        let drawn = flowchart(source).unwrap().join("\n");
        for part in ["│ Full? │", "│ Pick │", "│ Overlap? │", "│ Merge │", "│ Move │", "│ Idle │"] {
            assert_eq!(drawn.matches(part).count(), 1, "{part} in\n{drawn}");
        }
        assert_eq!(drawn.matches("yes").count() + drawn.matches("no").count(), 4, "{drawn}");
    }

    #[test]
    fn cycles_are_drawn_with_a_back_lane() {
        let drawn = flowchart("graph TD\n A[Start] --> B[Work]\n B --> A").unwrap().join("\n");
        for part in ["Start", "Work", "▼", "▲"] {
            assert!(drawn.contains(part), "{part} missing in\n{drawn}");
        }
        // the loop-back goes up a lane beside the drawing, not as a listed link
        assert!(!drawn.contains("──▶"), "{drawn}");
    }

    #[test]
    fn right_to_left_chains_keep_the_arrows_pointing_left() {
        let drawn = flowchart("graph RL\n A[Add] --> B[Pack] --> C[Read]").unwrap();
        assert_eq!(drawn, [
            "┌──────┐    ┌──────┐    ┌─────┐",
            "│ Read │◄───│ Pack │◄───│ Add │",
            "└──────┘    └──────┘    └─────┘",
        ]);
    }

    #[test]
    fn bottom_to_top_chains_keep_the_arrows_pointing_up() {
        let drawn = flowchart("flowchart BT\n A[Add file] --> B[Pack]").unwrap();
        assert_eq!(drawn, [
            "┌──────────┐",
            "│ Pack     │",
            "└──────────┘",
            "      ▲",
            "┌──────────┐",
            "│ Add file │",
            "└──────────┘",
        ]);
    }

    #[test]
    fn what_it_cannot_draw_is_refused() {
        for source in ["sequenceDiagram\n A->>B: hi", "graph LR\n subgraph x\n A-->B\n end", "graph XZ\n A-->B", "graph LR\n style A fill:red", "graph LR", ""] {
            assert_eq!(flowchart(source), None, "{source:?}");
        }
    }
}
