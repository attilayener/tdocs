//! A branching flowchart drawn from the top down: nodes in layers, links as lines with right-angle
//! turns. Gives up (and the caller lists the links) on cycles, on drawings that would be too wide and
//! on any picture in which two unrelated links could be taken for one.

use super::Edge;
use crate::format::display_width;

const UP: u8 = 1;
const DOWN: u8 = 2;
const LEFT: u8 = 4;
const RIGHT: u8 = 8;

/// A node, or the place where a link passes through a layer on its way further down.
struct Place {
    node: Option<usize>,
    layer: usize,
    x: usize,
    width: usize,
}

impl Place {
    fn middle(&self) -> usize {
        self.x + self.width / 2
    }
}

/// One link between neighbouring layers; `edge` is the link of the source text it is part of.
struct Hop {
    from: usize,
    to: usize,
    edge: usize,
}

#[derive(Clone, Copy, Default)]
struct Cell {
    lines: u8,
    /// the places this cell's lines come from and go to, for telling shared lines from crossed ones
    owner: Option<(usize, usize)>,
    text: Option<char>,
}

/// The layer of each node, ignoring links that close a cycle. Edges whose index is true in the
/// returned mask point back to an earlier layer and are drawn in a lane beside the drawing.
fn layers(count: usize, edges: &[Edge]) -> (Vec<usize>, Vec<bool>) {
    let mut back = vec![false; edges.len()];
    let mut state = vec![0u8; count]; // 0 new, 1 open, 2 done
    fn dfs(n: usize, edges: &[Edge], state: &mut [u8], back: &mut [bool]) {
        state[n] = 1;
        for (i, e) in edges.iter().enumerate() {
            if e.from != n {
                continue;
            }
            match state[e.to] {
                0 => dfs(e.to, edges, state, back),
                1 => back[i] = true,
                _ => {}
            }
        }
        state[n] = 2;
    }
    for n in 0..count {
        if state[n] == 0 {
            dfs(n, edges, &mut state, &mut back);
        }
    }
    let mut layer = vec![0usize; count];
    for _ in 0..=count {
        let mut moved = false;
        for (i, e) in edges.iter().enumerate() {
            if back[i] {
                continue;
            }
            if layer[e.to] <= layer[e.from] {
                layer[e.to] = layer[e.from] + 1;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    // A link that still points upward after layering is also drawn beside the drawing.
    for (i, e) in edges.iter().enumerate() {
        if layer[e.to] <= layer[e.from] {
            back[i] = true;
        }
    }
    (layer, back)
}

pub(super) fn draw(labels: &[String], edges: &[Edge], max_width: usize) -> Option<Vec<String>> {
    // each label cell must take one column
    if labels.len() > 40 || edges.len() > 60 || labels.iter().chain(edges.iter().map(|e| &e.label)).any(|l| display_width(l) != l.chars().count()) {
        return None;
    }
    let (depth, back) = layers(labels.len(), edges);
    let mut places: Vec<Place> = labels
        .iter()
        .enumerate()
        .map(|(n, l)| Place { node: Some(n), layer: depth[n], x: 0, width: l.chars().count() + 4 })
        .collect();
    let mut hops = Vec::new();
    for (edge, e) in edges.iter().enumerate() {
        if back[edge] {
            continue;
        }
        let mut from = e.from;
        for layer in depth[e.from] + 1..depth[e.to] {
            places.push(Place { node: None, layer, x: 0, width: 1 });
            hops.push(Hop { from, to: places.len() - 1, edge });
            from = places.len() - 1;
        }
        hops.push(Hop { from, to: e.to, edge });
    }
    let gap = edges.iter().map(|e| e.label.chars().count()).max().unwrap_or(0).max(1) + 3;
    arrange(&mut places, &hops, gap);
    let total = places.iter().map(|p| p.x + p.width).max()?;
    if total > max_width {
        return None;
    }

    let last = places.iter().map(|p| p.layer).max()?;
    let mut canvas: Vec<Vec<Cell>> = Vec::new();
    let mut node_row = vec![0usize; labels.len()];
    for layer in 0..=last {
        for place in places.iter().filter(|p| p.layer == layer) {
            if let Some(node) = place.node {
                node_row[node] = canvas.len() + 1;
            }
        }
        boxes(&mut canvas, &places, &hops, labels, layer, total);
        if layer < last {
            channel(&mut canvas, &places, &hops, edges, layer, total)?;
        }
    }

    let mut back_edges: Vec<usize> = (0..edges.len()).filter(|&i| back[i]).collect();
    back_edges.sort_by_key(|&i| (depth[edges[i].from], depth[edges[i].to], i));
    for (lane, edge) in back_edges.into_iter().enumerate() {
        let e = &edges[edge];
        let from_row = node_row[e.from];
        let to_row = node_row[e.to];
        let (high, low) = if from_row <= to_row { (from_row, to_row) } else { (to_row, from_row) };
        let from_right = places[e.from].x + places[e.from].width - 1;
        let to_right = places[e.to].x + places[e.to].width - 1;
        let lane_x = total + 2 + lane * 2;
        let width = lane_x + 1;
        if width > max_width {
            return None;
        }
        for row in &mut canvas {
            row.resize(width, Cell::default());
        }
        for x in from_right + 1..lane_x {
            join_h(&mut canvas, from_row, x);
        }
        for x in to_right + 1..lane_x {
            join_h(&mut canvas, to_row, x);
        }
        for row in (high + 1)..low {
            join_v(&mut canvas, row, lane_x);
        }
        // corners and box junctions
        put(&mut canvas[from_row], from_right, '┤');
        put(&mut canvas[to_row], to_right, '┤');
        if from_row == to_row {
            set_lines(&mut canvas, from_row, lane_x, LEFT);
        } else if from_row < to_row {
            // source above target: goes down at lane
            set_lines(&mut canvas, from_row, lane_x, LEFT | DOWN);
            set_lines(&mut canvas, to_row, lane_x, LEFT | UP);
            let arrow_row = (from_row + 2).min(to_row.saturating_sub(1));
            if arrow_row < canvas.len() {
                put(&mut canvas[arrow_row], lane_x, '▼');
            }
        } else {
            // source below target: goes up at lane
            set_lines(&mut canvas, from_row, lane_x, LEFT | UP);
            set_lines(&mut canvas, to_row, lane_x, LEFT | DOWN);
            let arrow_row = (to_row + 2).min(from_row.saturating_sub(1));
            if arrow_row < canvas.len() {
                put(&mut canvas[arrow_row], lane_x, '▲');
            }
        }
        if !e.label.is_empty() {
            let row = if high >= 2 { high - 2 } else { low + 2 };
            let start = to_right + 2;
            if row < canvas.len() && start + e.label.chars().count() < lane_x {
                for (i, c) in e.label.chars().enumerate() {
                    if canvas[row][start + i].lines == 0 && canvas[row][start + i].text.is_none() {
                        put(&mut canvas[row], start + i, c);
                    }
                }
            }
        }
    }

    Some(canvas.iter().map(|row| row.iter().filter_map(shown).collect::<String>().trim_end().to_string()).collect())
}

fn join_h(canvas: &mut [Vec<Cell>], row: usize, x: usize) {
    if let Some(cell) = canvas.get_mut(row).and_then(|r| r.get_mut(x)) {
        cell.lines |= LEFT | RIGHT;
    }
}

fn join_v(canvas: &mut [Vec<Cell>], row: usize, x: usize) {
    if let Some(cell) = canvas.get_mut(row).and_then(|r| r.get_mut(x)) {
        cell.lines |= UP | DOWN;
    }
}

fn set_lines(canvas: &mut [Vec<Cell>], row: usize, x: usize, lines: u8) {
    if let Some(cell) = canvas.get_mut(row).and_then(|r| r.get_mut(x)) {
        cell.lines |= lines;
        cell.text = None;
    }
}

/// Where the first layer starts before the drawing is moved to the left edge: room for layers below
/// to spread to both sides.
const ROOM: usize = 400;

/// Puts the nodes of each layer under the places that lead to them, children of one parent centred
/// under it; then gives every link that passes layers a straight lane to the right of them.
fn arrange(places: &mut [Place], hops: &[Hop], gap: usize) {
    let last = places.iter().map(|p| p.layer).max().unwrap_or(0);
    for layer in 0..=last {
        let mut row: Vec<(usize, usize)> = (0..places.len())
            .filter(|&p| places[p].layer == layer && places[p].node.is_some())
            .map(|p| {
                let above: Vec<usize> = hops.iter().filter(|h| h.to == p && places[h.from].node.is_some()).map(|h| places[h.from].middle()).collect();
                (p, if above.is_empty() { ROOM } else { above.iter().sum::<usize>() / above.len() })
            })
            .collect();
        row.sort_by_key(|&(p, wish)| (wish, p));
        let mut free = 0;
        for group in row.chunk_by(|a, b| a.1 == b.1) {
            let width = group.iter().map(|&(p, _)| places[p].width).sum::<usize>() + gap * (group.len() - 1);
            let mut at = group[0].1.saturating_sub(width / 2).max(free);
            for &(p, _) in group {
                places[p].x = at;
                at += places[p].width + gap;
            }
            free = at;
        }
    }
    // dummy places were made link by link, each link's from the top down
    let mut p = 0;
    while p < places.len() {
        if places[p].node.is_some() {
            p += 1;
            continue;
        }
        let mut end = p + 1;
        while end < places.len() && places[end].node.is_none() && places[end].layer == places[end - 1].layer + 1 && hops.iter().any(|h| h.from == end - 1 && h.to == end) {
            end += 1;
        }
        let (top, bottom) = (places[p].layer, places[end - 1].layer);
        let lane = places[..places.len()]
            .iter()
            .enumerate()
            .filter(|(i, o)| (top..=bottom).contains(&o.layer) && (o.node.is_some() || *i < p))
            .map(|(_, o)| o.x + o.width + gap)
            .max()
            .unwrap_or(ROOM);
        for place in &mut places[p..end] {
            place.x = lane;
        }
        p = end;
    }
    // a lone place at the top sits over the middle of what it leads to
    let tops: Vec<usize> = (0..places.len()).filter(|&p| places[p].layer == 0).collect();
    if let [top] = tops[..] {
        let below: Vec<usize> = hops.iter().filter(|h| h.from == top).map(|h| places[h.to].middle()).collect();
        if let (Some(&low), Some(&high)) = (below.iter().min(), below.iter().max()) {
            places[top].x = ((low + high) / 2).saturating_sub(places[top].width / 2);
        }
    }
    let left = places.iter().map(|p| p.x).min().unwrap_or(0);
    for place in places {
        place.x -= left;
    }
}

fn put(row: &mut [Cell], at: usize, c: char) {
    if let Some(cell) = row.get_mut(at) {
        cell.text = Some(c);
    }
}

/// The three rows of one layer.
fn boxes(canvas: &mut Vec<Vec<Cell>>, places: &[Place], hops: &[Hop], labels: &[String], layer: usize, total: usize) {
    let mut rows = vec![vec![Cell::default(); total]; 3];
    for (p, place) in places.iter().enumerate().filter(|(_, p)| p.layer == layer) {
        let Some(node) = place.node else {
            for row in &mut rows {
                put(row, place.x, '│');
            }
            continue;
        };
        let (left, right) = (place.x, place.x + place.width - 1);
        for x in left..=right {
            put(&mut rows[0], x, '─');
            put(&mut rows[2], x, '─');
        }
        for (row, ends) in [(0, ['┌', '┐']), (1, ['│', '│']), (2, ['└', '┘'])] {
            put(&mut rows[row], left, ends[0]);
            put(&mut rows[row], right, ends[1]);
        }
        for (i, c) in labels[node].chars().enumerate() {
            put(&mut rows[1], left + 2 + i, c);
        }
        if hops.iter().any(|h| h.from == p) {
            put(&mut rows[2], place.middle(), '┬');
        }
    }
    canvas.extend(rows);
}

/// The rows between a layer and the next: a stem under each source, one track for each source that
/// has to turn, a row for the labels if there are any and a row for the arrow heads.
fn channel(canvas: &mut Vec<Vec<Cell>>, places: &[Place], hops: &[Hop], edges: &[Edge], layer: usize, total: usize) -> Option<()> {
    let here: Vec<&Hop> = hops.iter().filter(|h| places[h.from].layer == layer).collect();
    // tracks: sources whose horizontal stretches would touch get different ones
    let mut tracks: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut track_of: Vec<(usize, usize)> = Vec::new();
    let mut sources: Vec<usize> = here.iter().map(|h| h.from).collect();
    sources.sort_by_key(|&s| places[s].x);
    sources.dedup();
    for &source in &sources {
        let from = places[source].middle();
        let ends = here.iter().filter(|h| h.from == source).map(|h| places[h.to].middle()).chain([from]);
        let (low, high) = (ends.clone().min()?, ends.max()?);
        if low == high {
            continue;
        }
        let free = tracks.iter().position(|t| t.iter().all(|&(a, b)| high + 1 < a || low > b + 1));
        let track = free.unwrap_or_else(|| {
            tracks.push(Vec::new());
            tracks.len() - 1
        });
        tracks[track].push((low, high));
        track_of.push((source, track));
    }
    let labelled = here.iter().any(|h| places[h.from].node == Some(edges[h.edge].from) && !edges[h.edge].label.is_empty());
    let height = tracks.len() + 2 + usize::from(labelled);
    let label_row = height - 2;
    let mut rows = vec![vec![Cell::default(); total]; height];
    for hop in &here {
        let (from, to) = (places[hop.from].middle(), places[hop.to].middle());
        let turn = track_of.iter().find(|(s, _)| *s == hop.from).map_or(0, |&(_, t)| t + 1);
        let owner = (hop.from, hop.to);
        let mut join = |row: usize, x: usize, lines: u8| -> Option<()> {
            let cell = rows[row].get_mut(x)?;
            if let Some((a, b)) = cell.owner {
                // two lines running the same way through one cell must share an end
                let along = |l: u8| (l & (UP | DOWN) != 0, l & (LEFT | RIGHT) != 0);
                let (old, new) = (along(cell.lines), along(lines));
                if a != owner.0 && b != owner.1 && ((old.0 && new.0) || (old.1 && new.1)) {
                    return None;
                }
            }
            cell.owner = Some(owner);
            cell.lines |= lines;
            Some(())
        };
        for row in 0..turn {
            join(row, from, UP | DOWN)?;
        }
        if from == to {
            for row in turn..height {
                join(row, from, UP | DOWN)?;
            }
        } else {
            let (towards, back) = if to > from { (RIGHT, LEFT) } else { (LEFT, RIGHT) };
            join(turn, from, UP | towards)?;
            for x in from.min(to) + 1..from.max(to) {
                join(turn, x, LEFT | RIGHT)?;
            }
            join(turn, to, back | DOWN)?;
            for row in turn + 1..height {
                join(row, to, UP | DOWN)?;
            }
        }
    }
    for hop in &here {
        if places[hop.to].node.is_some() {
            put(&mut rows[height - 1], places[hop.to].middle(), '▼');
        }
    }
    // a label sits beside the part of its link that no other link shares
    for hop in &here {
        let edge = &edges[hop.edge];
        let first = places[hop.from].node == Some(edge.from);
        if edge.label.is_empty() || !first {
            continue;
        }
        let shared = here.iter().filter(|h| h.to == hop.to).count() > 1;
        if shared && here.iter().filter(|h| h.from == hop.from).count() > 1 {
            return None;
        }
        let (row, at) = if shared { (0, places[hop.from].middle()) } else { (label_row, places[hop.to].middle()) };
        let width = edge.label.chars().count();
        let clear = |start: usize| start + width <= total && rows[row][start.saturating_sub(1)..(start + width + 1).min(total)].iter().enumerate().all(|(i, c)| (c.lines == 0 && c.text.is_none()) || start.saturating_sub(1) + i == at);
        let start = if clear(at + 2) { at + 2 } else { at.checked_sub(width + 1).filter(|&s| clear(s))? };
        for (i, c) in edge.label.chars().enumerate() {
            put(&mut rows[row], start + i, c);
        }
    }
    canvas.extend(rows);
    Some(())
}

fn shown(cell: &Cell) -> Option<char> {
    Some(cell.text.unwrap_or(match cell.lines {
        0 => ' ',
        l if l == UP | DOWN || l == UP || l == DOWN => '│',
        l if l == LEFT | RIGHT || l == LEFT || l == RIGHT => '─',
        l if l == UP | RIGHT => '└',
        l if l == UP | LEFT => '┘',
        l if l == DOWN | RIGHT => '┌',
        l if l == DOWN | LEFT => '┐',
        l if l == UP | DOWN | RIGHT => '├',
        l if l == UP | DOWN | LEFT => '┤',
        l if l == LEFT | RIGHT | UP => '┴',
        l if l == LEFT | RIGHT | DOWN => '┬',
        _ => '┼',
    }))
}
