//! The flow overlay: the session's activities as an indented tree with
//! painted branch lines, and the selected node's details beside it (below
//! it in a narrow window). Keys are handled in `todai_client::nav::flow`.

use egui::{Align, Color32, Label, Layout, RichText, Sense, Stroke, Ui, pos2, vec2};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use todai_client::nav::flow::set_status;
use todai_client::tab::Tab;
use todai_core::flow::{self, Row};

use crate::store::{Actor, DecisionStatus, Flow, FlowStatus, Kind, State};

/// Width of one indent level, in points.
const INDENT: f32 = 18.0;

pub fn overlay(ui: &mut Ui, tab: &mut Tab, md: &mut CommonMarkCache, actions: &mut Vec<Kind>) {
    let ctx = ui.ctx().clone();
    let t = ctx.animate_bool_with_time(egui::Id::new("flow-fade"), tab.nav.flow.open, 0.15);
    if !tab.nav.flow.open {
        return;
    }
    let (state, nav) = (&tab.state, &mut tab.nav);
    let screen = ctx.content_rect();
    let width = (screen.width() * 0.85).clamp(300.0, 1200.0);
    let height = (screen.height() * 0.85 - 110.0).max(120.0);
    let side_by_side = width >= 720.0;

    let rows = nav.flow.rows(state);
    let current = flow::current(state).map(|f| f.id.clone());
    let parked = state.flows.iter().filter(|f| f.status == FlowStatus::Parked).count();

    let (mut close, mut open_link, mut fold, mut select) = (false, None, None, None);
    let modal = egui::Modal::new(egui::Id::new("flow"))
        .backdrop_color(Color32::from_black_alpha((150.0 * t) as u8))
        .show(&ctx, |ui| {
            ui.multiply_opacity(t);
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Flow").strong());
                let mut counts = format!("{} activities", state.flows.len());
                if parked > 0 {
                    counts.push_str(&format!(" · {parked} parked"));
                }
                ui.weak(counts);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = ui.button("×").on_hover_text("Close (Esc)").clicked();
                });
            });
            ui.separator();
            // A fixed body: the panel never grows past the screen, whatever
            // the tree or the summary holds.
            let (body, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            let in_rect = |ui: &mut Ui, r: egui::Rect, add: &mut dyn FnMut(&mut Ui)| {
                ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                    ui.set_clip_rect(r.intersect(ui.clip_rect()));
                    add(ui)
                });
            };
            if rows.is_empty() {
                in_rect(ui, body, &mut |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.weak(
                            "No flow yet. The agent adds a node (todai flow add) each time you choose \
                             what to work on; they show here as a tree.",
                        );
                    });
                });
                return;
            }
            let mut tree = |ui: &mut Ui, h: f32| {
                egui::ScrollArea::vertical().id_salt("flow-tree").max_height(h).auto_shrink([false, false]).show(
                    ui,
                    |ui| {
                        for r in &rows {
                            let sel = nav.flow.cursor.as_deref() == Some(r.flow.id.as_str());
                            let now = current.as_deref() == Some(r.flow.id.as_str());
                            let folded = nav.flow.collapsed.contains(&r.flow.id);
                            let (row, toggle) = tree_row(ui, r, sel, now, folded);
                            if sel && nav.flow.scroll_to_cursor {
                                row.scroll_to_me(None);
                            }
                            if toggle || row.double_clicked() {
                                fold = Some(r.flow.id.clone());
                            } else if row.clicked() {
                                select = Some(r.flow.id.clone());
                            }
                        }
                    },
                );
            };
            let mut details = |ui: &mut Ui, h: f32| {
                egui::ScrollArea::vertical().id_salt("flow-detail").max_height(h).auto_shrink([false, false]).show(
                    ui,
                    |ui| match nav.flow.selected(state) {
                        Some(f) => detail(ui, md, state, f, now_ms(), &mut open_link, actions),
                        None => {
                            ui.weak("Select an activity.");
                        }
                    },
                );
            };
            const GAP: f32 = 12.0;
            let line = Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
            let (tree_r, detail_r) = if side_by_side {
                let x = body.left() + (width * 0.45).max(260.0);
                ui.painter().vline(x + GAP / 2.0, body.y_range(), line);
                (body.with_max_x(x), body.with_min_x(x + GAP))
            } else {
                let y = body.top() + height * 0.5;
                ui.painter().hline(body.x_range(), y + GAP / 2.0, line);
                (body.with_max_y(y), body.with_min_y(y + GAP))
            };
            in_rect(ui, tree_r, &mut |ui| tree(ui, tree_r.height()));
            in_rect(ui, detail_r, &mut |ui| details(ui, detail_r.height()));
            ui.separator();
            ui.weak(
                "j k move · h l fold, parent, child · Enter fold · 1-9 open link · \
                 a p x X active, park, done, drop · c now · Esc close",
            );
        });
    nav.flow.scroll_to_cursor = false;
    if let Some(id) = fold {
        nav.flow.toggle_fold(&id);
        nav.flow.select(state, &id);
    }
    if let Some(id) = select {
        nav.flow.select(state, &id);
    }
    if let Some(id) = open_link {
        nav.flow_open_link(state, &id);
    }
    if close || (modal.should_close() && nav.zoom.is_none()) {
        nav.flow.open = false;
    }
}

/// One row of the tree: branch lines, a fold triangle, status dot, id and
/// title. Returns the row's response and whether the triangle was clicked.
fn tree_row(ui: &mut Ui, r: &Row, selected: bool, now: bool, folded: bool) -> (egui::Response, bool) {
    let line_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), line_h), Sense::click());
    let painter = ui.painter_at(rect);
    let v = ui.visuals();
    if selected {
        painter.rect_filled(rect, 3.0, v.selection.bg_fill.gamma_multiply(0.6));
    } else if row.hovered() {
        painter.rect_filled(rect, 3.0, v.widgets.hovered.weak_bg_fill);
    }
    let lines = Stroke::new(1.0, v.weak_text_color().gamma_multiply(0.7));
    let (top, mid, bottom) = (rect.top(), rect.center().y, rect.bottom());
    let col = |i: usize| rect.left() + 4.0 + i as f32 * INDENT + INDENT / 2.0;
    for (i, &rail) in r.rails.iter().enumerate() {
        if rail {
            painter.line_segment([pos2(col(i), top), pos2(col(i), bottom)], lines);
        }
    }
    if r.depth > 0 {
        let x = col(r.depth - 1);
        painter.line_segment([pos2(x, top), pos2(x, if r.last { mid } else { bottom })], lines);
        painter.line_segment([pos2(x, mid), pos2(x + INDENT / 2.0 + 2.0, mid)], lines);
    }
    let mut x = rect.left() + 4.0 + r.depth as f32 * INDENT;

    // Fold triangle, for nodes with children.
    let tri = egui::Rect::from_center_size(pos2(x + 6.0, mid), vec2(12.0, 12.0));
    let mut toggled = false;
    if r.kids > 0 {
        let resp = ui.interact(tri, row.id.with("fold"), Sense::click());
        toggled = resp.clicked();
        let c = if resp.hovered() { v.strong_text_color() } else { v.text_color() };
        let pts = if folded {
            vec![pos2(tri.left() + 3.0, tri.top() + 2.0), pos2(tri.right() - 2.0, mid), pos2(tri.left() + 3.0, tri.bottom() - 2.0)]
        } else {
            vec![pos2(tri.left() + 2.0, tri.top() + 3.0), pos2(tri.right() - 2.0, tri.top() + 3.0), pos2(tri.center().x, tri.bottom() - 2.0)]
        };
        painter.add(egui::Shape::convex_polygon(pts, c, Stroke::NONE));
    }
    x += 14.0;
    painter.circle_filled(pos2(x + 4.0, mid), 4.0, status_color(ui, r.flow.status));
    x += 14.0;

    let f = r.flow;
    let id_font = egui::FontId::monospace(ui.text_style_height(&egui::TextStyle::Body) * 0.8);
    let id_g = painter.layout_no_wrap(f.id.clone(), id_font, v.weak_text_color());
    painter.galley(pos2(x, mid - id_g.size().y / 2.0), id_g.clone(), v.weak_text_color());
    x += id_g.size().x + 8.0;

    let mut badges = Vec::new();
    if now {
        badges.push("now".to_owned());
    }
    if folded && r.kids > 0 {
        badges.push(format!("+{}", r.kids));
    }
    if folded && r.parked_below > 0 {
        badges.push(format!("{} parked", r.parked_below));
    }
    let badge = badges.join(" · ");
    let badge_w = if badge.is_empty() { 0.0 } else { badge.len() as f32 * 7.0 + 12.0 };

    let color = match f.status {
        FlowStatus::Done | FlowStatus::Dropped => v.weak_text_color(),
        _ if now => v.strong_text_color(),
        _ => v.text_color(),
    };
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob::single_section(
        f.title.clone(),
        egui::TextFormat {
            font_id: font,
            color,
            strikethrough: if f.status == FlowStatus::Dropped { Stroke::new(1.0, color) } else { Stroke::NONE },
            ..Default::default()
        },
    );
    job.wrap.max_width = (rect.right() - x - badge_w - 4.0).max(20.0);
    job.wrap.max_rows = 1;
    job.wrap.overflow_character = Some('…');
    let g = painter.layout_job(job);
    painter.galley(pos2(x, mid - g.size().y / 2.0), g.clone(), color);
    if !badge.is_empty() {
        let bx = (x + g.size().x + 10.0).min(rect.right() - badge_w);
        let bc = if now { status_color(ui, FlowStatus::Active) } else { status_color(ui, FlowStatus::Parked) };
        painter.text(pos2(bx, mid), egui::Align2::LEFT_CENTER, badge, egui::FontId::proportional(11.0), bc);
    }
    let row = row.on_hover_text(format!("{} · {}", f.title, f.status.as_str()));
    (row, toggled)
}

fn status_color(ui: &Ui, s: FlowStatus) -> Color32 {
    let dark = ui.visuals().dark_mode;
    match s {
        FlowStatus::Active => {
            if dark { Color32::from_rgb(90, 200, 120) } else { Color32::from_rgb(30, 140, 60) }
        }
        FlowStatus::Parked => {
            if dark { Color32::from_rgb(230, 170, 60) } else { Color32::from_rgb(180, 110, 0) }
        }
        FlowStatus::Done => ui.visuals().weak_text_color(),
        FlowStatus::Dropped => ui.visuals().weak_text_color().gamma_multiply(0.6),
    }
}

/// The selected node: where it sits, its status, the agent's summary, the
/// board items it links (click to open) and its pointers.
fn detail(
    ui: &mut Ui,
    md: &mut CommonMarkCache,
    state: &State,
    f: &Flow,
    now: u64,
    open_link: &mut Option<String>,
    actions: &mut Vec<Kind>,
) {
    let path = state.flow_path(&f.id);
    if path.len() > 1 {
        let crumbs: Vec<&str> = path.iter().skip(1).rev().map(|p| p.title.as_str()).collect();
        ui.add(Label::new(RichText::new(crumbs.join(" › ")).small().weak()).wrap());
    }
    ui.add(Label::new(RichText::new(&f.title).heading()).wrap());
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(f.status.as_str()).color(status_color(ui, f.status)).strong());
        let by = match f.status_by {
            Actor::Agent => "agent",
            Actor::Operator => "you",
        };
        ui.weak(format!("· set by {by} · {} · started {}", f.id, ago(now, f.ts)));
        if let Some(n) = &f.status_note {
            ui.label(RichText::new(n).italics());
        }
    });
    ui.horizontal(|ui| {
        for (s, label, key) in [
            (FlowStatus::Active, "Switch to", "a"),
            (FlowStatus::Parked, "Park", "p"),
            (FlowStatus::Done, "Done", "x"),
            (FlowStatus::Dropped, "Drop", "X"),
        ] {
            let b = ui.add_enabled(f.status != s, egui::Button::new(label).small());
            if b.on_hover_text(key).clicked()
                && let Some(k) = set_status(state, &f.id, s)
            {
                actions.push(k);
            }
        }
    });
    ui.add_space(6.0);
    match &f.summary {
        Some(s) => {
            ui.push_id(("flow-summary", &f.id), |ui| CommonMarkViewer::new().show(ui, md, s));
        }
        None => {
            ui.weak("No summary.");
        }
    }
    if !f.links.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new("On the board").small().strong());
        for (i, id) in f.links.iter().enumerate() {
            let (title, status) = link_text(state, id);
            ui.horizontal(|ui| {
                let key = if i < 9 { format!("{} ", i + 1) } else { "  ".into() };
                ui.label(RichText::new(key).monospace().weak());
                if title.is_empty() {
                    ui.weak(format!("{id} (removed from the board)"));
                    return;
                }
                let r = ui.link(format!("{id}  {title}"));
                if r.on_hover_text("Open it (number key)").clicked() {
                    *open_link = Some(id.clone());
                }
                ui.weak(status);
            });
        }
    }
    if !f.pointers.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new("Pointers").small().strong());
        for p in &f.pointers {
            ui.horizontal(|ui| {
                ui.add(Label::new(RichText::new(p).monospace()).selectable(true));
                if ui.small_button("copy").clicked() {
                    ui.ctx().copy_text(p.clone());
                }
            });
        }
    }
    let kids = state.flow_children(Some(&f.id));
    if !kids.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new("Branches").small().strong());
        for k in kids {
            ui.horizontal(|ui| {
                ui.label(RichText::new("●").color(status_color(ui, k.status)));
                ui.label(&k.title);
                ui.weak(k.status.as_str());
            });
        }
    }
}

/// An item's title and a short status, or an empty title if it was trashed.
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

fn now_ms() -> u64 {
    crate::store::now_ms()
}

/// "5 min ago", "3 h ago", "2 d ago".
fn ago(now: u64, ts: u64) -> String {
    let s = now.saturating_sub(ts) / 1000;
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86400 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86400),
    }
}
