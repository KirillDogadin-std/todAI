//! The flow overlay in the terminal: the session's activities as a tree
//! drawn with box characters, the selected node's details beside it (below
//! it in a narrow terminal). Keys are handled in `todai_client::nav::flow`.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use todai_client::store::{Actor, DecisionStatus, Flow, FlowStatus, State};
use todai_core::flow;

use crate::app::Open;
use crate::text::{self, ACCENT, str_width};

/// Where the tree was drawn this frame, for the mouse: its rect, scroll
/// offset, and the node on each visible line.
#[derive(Default)]
pub struct Hits {
    pub rect: Rect,
    pub ids: Vec<String>,
}

fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

pub fn status_style(s: FlowStatus) -> Style {
    match s {
        FlowStatus::Active => Style::new().fg(Color::Green),
        FlowStatus::Parked => Style::new().fg(Color::Yellow),
        FlowStatus::Done => dim(),
        FlowStatus::Dropped => dim().add_modifier(Modifier::CROSSED_OUT),
    }
}

fn marker(s: FlowStatus) -> &'static str {
    match s {
        FlowStatus::Active => "●",
        FlowStatus::Parked => "◐",
        FlowStatus::Done => "✓",
        FlowStatus::Dropped => "✗",
    }
}

pub fn draw(f: &mut Frame, open: &mut Open, area: Rect, hits: &mut Hits) {
    let (state, nav) = (&open.tab.state, &mut open.tab.nav);
    let w = (area.width as f32 * 0.92).clamp(40.0, 160.0) as u16;
    let h = (area.height as f32 * 0.9) as u16;
    let r = crate::ui::centered(area, w, h.max(8));
    let parked = state.flows.iter().filter(|f| f.status == FlowStatus::Parked).count();
    let mut title = format!(" Flow · {} activities", state.flows.len());
    if parked > 0 {
        title.push_str(&format!(" · {parked} parked"));
    }
    title.push(' ');
    let hints = " j k move · h l fold · 1-9 open link · a p x X switch, park, done, drop · c now · Esc close ";
    f.render_widget(Clear, r);
    let block = Block::bordered()
        .title(Span::styled(title, Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)))
        .title_bottom(Span::styled(text::truncate(hints, r.width.saturating_sub(2) as usize), dim()))
        .border_style(Style::new().fg(ACCENT));
    let inner = block.inner(r);
    f.render_widget(block, r);

    let rows = nav.flow.rows(state);
    if rows.is_empty() {
        let msg = "No flow yet. The agent adds a node (todai flow add) each time you choose what to work on.";
        let lines = text::wrap_lines(&text::plain_cells(msg, dim()), inner.width.saturating_sub(2) as usize, vec![Span::raw(" ")], vec![Span::raw(" ")]);
        f.render_widget(Paragraph::new(lines), inner);
        *hits = Hits::default();
        return;
    }
    let side = inner.width >= 90;
    let (tree_r, detail_r) = if side {
        let tw = inner.width * 45 / 100;
        let d = Rect { x: inner.x + tw + 1, width: inner.width - tw - 1, ..inner };
        f.render_widget(Block::new().borders(Borders::LEFT).border_style(dim()), Rect { x: inner.x + tw, width: 1, ..inner });
        (Rect { width: tw, ..inner }, d)
    } else {
        let th = inner.height / 2;
        let d = Rect { y: inner.y + th + 1, height: inner.height.saturating_sub(th + 1), ..inner };
        f.render_widget(Block::new().borders(Borders::TOP).border_style(dim()), Rect { y: inner.y + th, height: 1, ..inner });
        (Rect { height: th, ..inner }, d)
    };

    // The tree, scrolled to keep the cursor in view.
    let now = flow::current(state).map(|f| f.id.clone());
    let cursor = rows.iter().position(|r| Some(&r.flow.id) == nav.flow.cursor.as_ref()).unwrap_or(0);
    let th = tree_r.height as usize;
    let mut scroll = hits.ids.first().and_then(|first| rows.iter().position(|r| &r.flow.id == first)).unwrap_or(0);
    if cursor < scroll {
        scroll = cursor;
    } else if cursor >= scroll + th {
        scroll = cursor + 1 - th;
    }
    scroll = scroll.min(rows.len().saturating_sub(th));
    let tw = tree_r.width as usize;
    let mut lines = Vec::new();
    let mut ids = Vec::new();
    for (i, row) in rows.iter().enumerate().skip(scroll).take(th) {
        let fl = row.flow;
        let folded = nav.flow.collapsed.contains(&fl.id) && row.kids > 0;
        let mut spans = vec![Span::raw(" "), Span::styled(row.prefix(), dim())];
        spans.push(Span::styled(format!("{} ", marker(fl.status)), status_style(fl.status)));
        spans.push(Span::styled(format!("{} ", fl.id), dim()));
        let mut badge = String::new();
        if now.as_deref() == Some(fl.id.as_str()) {
            badge.push_str(" now");
        }
        if folded {
            badge.push_str(&format!(" +{}", row.kids));
            if row.parked_below > 0 {
                badge.push_str(&format!(" · {} parked", row.parked_below));
            }
        }
        let used: usize = spans.iter().map(|s| str_width(&s.content)).sum();
        let room = tw.saturating_sub(used + str_width(&badge) + 1);
        let mut style = match fl.status {
            FlowStatus::Done => dim(),
            FlowStatus::Dropped => dim().add_modifier(Modifier::CROSSED_OUT),
            _ if now.as_deref() == Some(fl.id.as_str()) => Style::new().add_modifier(Modifier::BOLD),
            _ => Style::new(),
        };
        if i == cursor {
            style = style.add_modifier(Modifier::REVERSED);
        }
        spans.push(Span::styled(text::truncate(&fl.title, room), style));
        if !badge.is_empty() {
            let c = if folded && row.parked_below > 0 { FlowStatus::Parked } else { FlowStatus::Active };
            spans.push(Span::styled(badge, status_style(c)));
        }
        lines.push(Line::from(spans));
        ids.push(fl.id.clone());
    }
    f.render_widget(Paragraph::new(lines), tree_r);
    *hits = Hits { rect: tree_r, ids };
    nav.flow.scroll_to_cursor = false;

    if let Some(fl) = nav.flow.selected(state) {
        let w = detail_r.width.saturating_sub(2) as usize;
        let lines: Vec<Line> = detail(state, fl, w).into_iter().take(detail_r.height as usize).collect();
        let lines: Vec<Line> = lines
            .into_iter()
            .map(|l| {
                let mut s = vec![Span::raw(" ")];
                s.extend(l.spans);
                Line::from(s)
            })
            .collect();
        f.render_widget(Paragraph::new(lines), detail_r);
    }
}

/// The selected node: where it sits, status, summary, linked items, pointers.
pub fn detail(state: &State, fl: &Flow, width: usize) -> Vec<Line<'static>> {
    let mut v = Vec::new();
    let path = state.flow_path(&fl.id);
    if path.len() > 1 {
        let crumbs: Vec<&str> = path.iter().skip(1).rev().map(|p| p.title.as_str()).collect();
        v.extend(text::wrap_lines(&text::plain_cells(&crumbs.join(" › "), dim()), width, vec![], vec![]));
    }
    let bold = Style::new().add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
    v.extend(text::wrap_lines(&text::plain_cells(&fl.title, bold), width, vec![], vec![]));
    let by = match fl.status_by {
        Actor::Agent => "agent",
        Actor::Operator => "you",
    };
    let mut status = vec![
        Span::styled(fl.status.as_str().to_owned(), status_style(fl.status).add_modifier(Modifier::BOLD)),
        Span::styled(format!(" · set by {by} · {}", fl.id), dim()),
    ];
    if let Some(n) = &fl.status_note {
        status.push(Span::styled(format!(" · {n}"), Style::new().add_modifier(Modifier::ITALIC)));
    }
    v.push(Line::from(status));
    v.push(Line::default());
    match &fl.summary {
        Some(s) => v.extend(crate::markdown::render(s, width, Style::new())),
        None => v.push(Line::styled("No summary.", dim())),
    }
    if !fl.links.is_empty() {
        v.push(Line::default());
        v.push(Line::styled("On the board", Style::new().add_modifier(Modifier::BOLD)));
        for (i, id) in fl.links.iter().enumerate() {
            let key = if i < 9 { format!("{} ", i + 1) } else { "  ".into() };
            let (title, st) = link_text(state, id);
            let mut spans = vec![Span::styled(key, Style::new().fg(ACCENT))];
            if title.is_empty() {
                spans.push(Span::styled(format!("{id} (removed from the board)"), dim()));
            } else {
                spans.push(Span::styled(format!("{id} "), dim()));
                let room = width.saturating_sub(str_width(id) + 4 + str_width(&st) + 1);
                spans.push(Span::styled(text::truncate(&title, room), Style::new().add_modifier(Modifier::UNDERLINED)));
                spans.push(Span::styled(format!(" {st}"), dim()));
            }
            v.push(Line::from(spans));
        }
    }
    if !fl.pointers.is_empty() {
        v.push(Line::default());
        v.push(Line::styled("Pointers", Style::new().add_modifier(Modifier::BOLD)));
        for p in &fl.pointers {
            v.push(Line::styled(text::truncate(p, width), Style::new().fg(text::CODE)));
        }
    }
    v
}

fn link_text(state: &State, id: &str) -> (String, String) {
    if let Some(d) = state.decision(id) {
        let s = match &d.status {
            DecisionStatus::Pending => "pending".to_owned(),
            DecisionStatus::Resolved { text, .. } => format!("→ {text}"),
            DecisionStatus::Withdrawn => "withdrawn".to_owned(),
        };
        return (d.title.clone(), s);
    }
    if let Some(t) = state.todo(id) {
        return (t.title.clone(), if t.done.is_some() { "done" } else { "pending" }.to_owned());
    }
    (String::new(), String::new())
}
