//! Plain Mermaid sequence diagrams: participants as columns, messages as arrows with their text.

use super::MAX_WIDTH;

struct Message {
    from: usize,
    to: usize,
    text: String,
    dashed: bool,
}

/// Draws a `sequenceDiagram` block, or returns `None` if it contains anything this
/// renderer does not understand.
pub(super) fn draw(source: &str) -> Option<Vec<String>> {
    let mut lines = source.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("%%"));
    if lines.next()? != "sequenceDiagram" {
        return None;
    }

    let mut ids: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut messages: Vec<Message> = Vec::new();
    for line in lines {
        let line = line.trim_end_matches(';');
        if let Some(rest) = line.strip_prefix("participant ").or_else(|| line.strip_prefix("actor ")) {
            let (id, label) = match rest.split_once(" as ") {
                Some((id, label)) => (id.trim(), label.trim()),
                None => (rest.trim(), rest.trim()),
            };
            if !is_name(id) || label.is_empty() {
                return None;
            }
            let at = add(&mut ids, &mut labels, id);
            labels[at] = label.to_string();
            continue;
        }
        let (from, rest, dashed) = if let Some(rest) = line.split_once("-->>") {
            (rest.0, rest.1, true)
        } else if let Some(rest) = line.split_once("->>") {
            (rest.0, rest.1, false)
        } else {
            return None;
        };
        let (to, text) = rest.split_once(':').unwrap_or((rest, ""));
        let (from, to, text) = (from.trim(), to.trim(), text.trim());
        // activation marks and other arrows would end up inside a name
        if !is_name(from) || !is_name(to) || text.is_empty() {
            return None;
        }
        let a = add(&mut ids, &mut labels, from);
        let b = add(&mut ids, &mut labels, to);
        messages.push(Message { from: a, to: b, text: text.to_string(), dashed });
    }
    if messages.is_empty() {
        return None;
    }

    let width = labels.iter().map(|l| l.chars().count() + 4).max()?;
    let gap = 8;
    let total = width * ids.len() + gap * (ids.len() - 1);
    if total > MAX_WIDTH {
        return None;
    }
    let centre = |i: usize| i * (width + gap) + width / 2;

    let mut rows = Vec::new();
    // participant boxes
    let mut top = vec![String::new(); 3];
    for (i, label) in labels.iter().enumerate() {
        let pad = width - 3 - label.chars().count();
        top[0].push_str(&format!("┌{}┐", "─".repeat(width - 2)));
        top[1].push_str(&format!("│ {}{}│", label, " ".repeat(pad)));
        top[2].push_str(&format!("└{}┘", "─".repeat(width - 2)));
        if i + 1 < labels.len() {
            for row in &mut top {
                row.push_str(&" ".repeat(gap));
            }
        }
    }
    rows.extend(top);

    for message in &messages {
        let (a, b) = (centre(message.from), centre(message.to));
        let (low, high) = (a.min(b), a.max(b));
        if high - low < 3 {
            return None;
        }
        if message.text.chars().count() + 2 > high - low {
            return None;
        }
        let mut label_row = vec![' '; total];
        let mut text_at = low + 1 + ((high - low - 1) - message.text.chars().count()) / 2;
        for c in message.text.chars() {
            label_row[text_at] = c;
            text_at += 1;
        }
        rows.push(label_row.into_iter().collect::<String>().trim_end().to_string());

        let mut arrow_row = vec![' '; total];
        for i in low..=high {
            arrow_row[i] = '│';
        }
        for i in (low + 1)..high {
            arrow_row[i] = if message.dashed { '┄' } else { '─' };
        }
        arrow_row[b] = if a < b { '►' } else { '◄' };
        rows.push(arrow_row.into_iter().collect::<String>().trim_end().to_string());
    }
    Some(rows)
}

fn is_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == ' ')
}

/// The column of `id`, added with its name as label if it is new.
fn add(ids: &mut Vec<String>, labels: &mut Vec<String>, id: &str) -> usize {
    ids.iter().position(|known| known == id).unwrap_or_else(|| {
        ids.push(id.to_string());
        labels.push(id.to_string());
        ids.len() - 1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_participants_and_messages() {
        let drawn = draw("sequenceDiagram\n Alice->>Bob: Hello\n Bob-->>Alice: Done").unwrap();
        assert_eq!(drawn[1], "│ Alice │        │ Bob   │");
        // each message is a row of text with its arrow below
        assert!(drawn[3].contains("Hello") && drawn[4].contains('►'), "{drawn:?}");
        assert!(drawn[5].contains("Done"), "{drawn:?}");
        assert!(drawn.iter().any(|l| l.contains("◄") && l.contains("┄")), "{drawn:?}");
    }

    #[test]
    fn aliases_are_kept_when_messages_use_the_ids() {
        let drawn = draw("sequenceDiagram\n participant A as Alice\n participant B as Bob\n A->>B: hi").unwrap();
        assert!(drawn[1].contains("Alice") && drawn[1].contains("Bob"), "{drawn:?}");
    }

    #[test]
    fn refuses_what_it_cannot_draw() {
        for source in [
            "sequenceDiagram\n Alice->>Bob: hi\n activate Bob",
            "graph LR\n A-->B",
            "sequenceDiagram",
            "sequenceDiagram\n Alice->Bob: hi",
            "sequenceDiagram\n Alice->>+Bob: hello there",
            "sequenceDiagram\n Bob-->>-Alice: done",
        ] {
            assert_eq!(draw(source), None, "{source:?}");
        }
    }
}
