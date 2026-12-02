//! Lays a run out as a flow chart: what ran, what it is stopped on, and what the reference path
//! still expects. Pure geometry; the template draws the SVG.

use jiff::Timestamp;
use serde::Serialize;

use crate::timeline::{Bar, Timeline, is_live};

const NODE_W: u32 = 220;
const NODE_H: u32 = 48;
const GAP_X: u32 = 20;
const GAP_Y: u32 = 32;
/// Side by side at most; a wider fan-out continues on the next row.
const COLUMNS: usize = 4;
/// Entries drawn at most, so a run with thousands of steps still loads.
const MAX_ENTRIES: usize = 60;
/// Characters of a name that fit in a node.
const NAME_FIT: usize = 28;

/// One box.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Node {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
    /// `start`, `end`, `step`, `sleep`, `wait` or `inbox`.
    pub kind: String,
    /// `completed`, `failed`, `pending`, `expected` and so on: picks the color.
    pub state: String,
    /// Short name that fits the box.
    pub label: String,
    /// Full name, for the tooltip.
    pub title: String,
    /// Second line, such as `step · 3 tries · 1.2s`.
    pub meta: String,
    /// The run is stopped here.
    pub active: bool,
}

/// An arrow from the bottom of one box to the top of another.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Edge {
    /// Start.
    pub x1: u32,
    /// Start.
    pub y1: u32,
    /// End.
    pub x2: u32,
    /// End.
    pub y2: u32,
    /// Leads to something that has not happened.
    pub dashed: bool,
}

/// The whole chart.
#[derive(Debug, Serialize)]
pub struct Flow {
    /// SVG width.
    pub width: u32,
    /// SVG height.
    pub height: u32,
    /// Boxes, top to bottom.
    pub nodes: Vec<Node>,
    /// Arrows.
    pub edges: Vec<Edge>,
    /// Entries left out because there are too many to draw.
    pub hidden: usize,
}

/// A node before it has a place.
struct Item {
    kind: String,
    state: String,
    title: String,
    meta: String,
    active: bool,
}

impl Item {
    fn new(kind: &str, state: &str, title: &str, meta: String) -> Self {
        Self {
            kind: kind.to_owned(),
            state: state.to_owned(),
            title: title.to_owned(),
            meta,
            active: false,
        }
    }
}

/// Draw `timeline` for a run with `status`.
#[must_use]
pub fn build(timeline: &Timeline, status: &str) -> Flow {
    let hidden = timeline.bars.len().saturating_sub(MAX_ENTRIES);
    let mut rows = vec![vec![Item::new(
        "start",
        "completed",
        "Start",
        String::new(),
    )]];
    rows.extend(ran(&timeline.bars[..timeline.bars.len() - hidden]));
    if hidden > 0 {
        rows.push(vec![Item::new(
            "step",
            "expected",
            &format!("{hidden} more entries"),
            "see the timeline".into(),
        )]);
    }
    let live = is_live(status);
    let state = if live { "expected" } else { "not run" };
    for upcoming in timeline.path.iter().flat_map(|path| &path.upcoming) {
        if rows.len() > MAX_ENTRIES {
            break;
        }
        rows.push(vec![Item::new(
            &upcoming.kind,
            "expected",
            &upcoming.name,
            format!("{} · {state}", upcoming.kind),
        )]);
    }
    rows.push(vec![if live {
        Item::new("end", "expected", "Not finished", String::new())
    } else {
        Item::new("end", status, status, String::new())
    }]);
    place(rows, hidden)
}

/// One row per entry, except that entries which ran at the same time share a row.
fn ran(bars: &[Bar]) -> Vec<Vec<Item>> {
    let time = |text: &Option<String>| text.as_deref().and_then(|t| t.parse::<Timestamp>().ok());
    let mut rows: Vec<Vec<Item>> = Vec::new();
    // When the earliest-ending entry of the last row ended; unfinished means never.
    let mut row_ends = None::<Timestamp>;
    for bar in bars {
        let step = &bar.step;
        let tries = match step.tries {
            0 | 1 => String::new(),
            n => format!(" · {n} tries"),
        };
        let item = Item {
            active: bar.active,
            ..Item::new(
                &step.kind,
                &step.status,
                &step.name,
                format!("{}{tries} · {}", step.kind, bar.duration),
            )
        };
        let ends = time(&step.finished_at).unwrap_or(Timestamp::MAX);
        let together = match (time(&step.started_at), row_ends, rows.last()) {
            (Some(start), Some(row_ends), Some(row)) => start < row_ends && row.len() < COLUMNS,
            _ => false,
        };
        match rows.last_mut() {
            Some(row) if together => {
                row.push(item);
                row_ends = row_ends.map(|t| t.min(ends));
            }
            _ => {
                rows.push(vec![item]);
                row_ends = Some(ends);
            }
        }
    }
    rows
}

fn place(rows: Vec<Vec<Item>>, hidden: usize) -> Flow {
    let size = |n: usize| u32::try_from(n).unwrap_or(1);
    let widest = rows.iter().map(Vec::len).max().map_or(1, size);
    let width = widest * (NODE_W + GAP_X) + GAP_X;
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    // Centre bottoms of the row above.
    let mut above: Vec<(u32, u32)> = Vec::new();
    let mut y = 8;
    for row in rows {
        let count = size(row.len());
        let left = (width - (count * NODE_W + (count - 1) * GAP_X)) / 2;
        let mut bottoms = Vec::new();
        for (x, item) in (0..count).map(|i| left + i * (NODE_W + GAP_X)).zip(row) {
            let middle = x + NODE_W / 2;
            edges.extend(above.iter().map(|&(x1, y1)| Edge {
                x1,
                y1,
                x2: middle,
                y2: y,
                dashed: item.state == "expected",
            }));
            bottoms.push((middle, y + NODE_H));
            let label = if item.title.chars().count() > NAME_FIT {
                let short: String = item.title.chars().take(NAME_FIT - 1).collect();
                format!("{short}…")
            } else {
                item.title.clone()
            };
            nodes.push(Node {
                x,
                y,
                w: NODE_W,
                h: NODE_H,
                kind: item.kind,
                state: item.state,
                label,
                title: item.title,
                meta: item.meta,
                active: item.active,
            });
        }
        above = bottoms;
        y += NODE_H + GAP_Y;
    }
    Flow {
        width,
        height: y - GAP_Y + 8,
        nodes,
        edges,
        hidden,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{RunRow, StepRow};
    use crate::timeline;

    fn at(second: i64) -> String {
        Timestamp::from_second(1_800_000_000 + second)
            .expect("in range")
            .to_string()
    }

    fn step(name: &str, status: &str, from: i64, to: Option<i64>) -> StepRow {
        StepRow {
            kind: "step".into(),
            name: name.into(),
            status: status.into(),
            tries: 1,
            output: None,
            error: None,
            wake_at: None,
            started_at: Some(at(from)),
            finished_at: to.map(at),
            timed_out: false,
        }
    }

    fn chart(status: &str, steps: Vec<StepRow>, reference: Option<&[StepRow]>) -> Flow {
        let run = RunRow {
            id: "r".into(),
            workflow: "w".into(),
            status: status.into(),
            error: None,
            wake_at: None,
            created_at: at(0),
            finished_at: (!is_live(status)).then(|| at(100)),
            waiting_for: vec![],
        };
        let now = at(200).parse().expect("a time");
        build(&timeline::build(&run, steps, reference, now), status)
    }

    fn rows(flow: &Flow) -> Vec<Vec<&str>> {
        let mut rows: Vec<(u32, Vec<&str>)> = Vec::new();
        for node in &flow.nodes {
            match rows.last_mut() {
                Some((y, row)) if *y == node.y => row.push(&node.title),
                _ => rows.push((node.y, vec![&node.title])),
            }
        }
        rows.into_iter().map(|(_, row)| row).collect()
    }

    #[test]
    fn overlapping_steps_share_a_row_and_sequential_ones_do_not() {
        let flow = chart(
            "completed",
            vec![
                step("a", "completed", 0, Some(10)),
                step("b", "completed", 10, Some(30)),
                step("c", "completed", 11, Some(20)),
                step("d", "completed", 25, Some(40)),
            ],
            None,
        );
        assert_eq!(
            rows(&flow),
            [
                vec!["Start"],
                vec!["a"],
                vec!["b", "c"],
                vec!["d"],
                vec!["completed"]
            ]
        );
        // Fan out from `a`, then back in to `d`.
        assert_eq!(flow.edges.len(), 1 + 2 + 2 + 1);
        assert!(
            flow.nodes
                .iter()
                .all(|n| n.x + n.w <= flow.width && n.y + n.h <= flow.height)
        );
    }

    #[test]
    fn a_waiting_run_marks_where_it_is_and_what_is_expected() {
        let reference = [
            step("a", "completed", 0, Some(1)),
            step("b", "completed", 1, Some(2)),
            step(
                "a very long step name that cannot fit in the box",
                "completed",
                2,
                Some(3),
            ),
        ];
        let flow = chart(
            "waiting",
            vec![
                step("a", "completed", 0, Some(1)),
                step("b", "pending", 1, None),
            ],
            Some(&reference),
        );
        let active: Vec<_> = flow
            .nodes
            .iter()
            .filter(|n| n.active)
            .map(|n| n.title.as_str())
            .collect();
        assert_eq!(active, ["b"]);
        let expected = &flow.nodes[3];
        assert_eq!(expected.state, "expected");
        assert!(expected.label.ends_with('…') && expected.label.chars().count() == NAME_FIT);
        assert_eq!(
            flow.nodes.last().map(|n| n.title.as_str()),
            Some("Not finished")
        );
        assert!(flow.edges.last().is_some_and(|e| e.dashed));
    }

    #[test]
    fn huge_runs_are_cut_short() {
        let steps = (0..500)
            .map(|i| step("s", "completed", i, Some(i + 1)))
            .collect();
        let flow = chart("failed", steps, None);
        assert_eq!(flow.hidden, 440);
        assert_eq!(flow.nodes.len(), 1 + 60 + 1 + 1);
    }
}
