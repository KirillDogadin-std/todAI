mod board;
mod boards;
mod flow;
mod input;

use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::mpsc;

use anyhow::{Result, anyhow};
use egui::{Align, Key, KeyboardShortcut, Layout, Modifiers, Panel, RichText, TextEdit, TextStyle};
use egui_commonmark::CommonMarkCache;

use crate::config::{Config, InputMode, Theme};
use crate::ipc::{self, Incoming, Reply, Request};
use crate::session::Session;
use crate::store::{DecisionStatus, Kind};
use board::Board;
use todai_client::boardlist::{Action, BoardList};
use todai_client::follow::Follows;
use todai_client::{boardlist, manage, tracked};
use todai_client::nav::{self, FocusRequest, Mode};
use todai_client::tab::Tab;
pub use todai_client::tab::Location;

/// The window's open tabs, in the state dir (the TUI keeps its own).
const SESSION: &str = "session.json";

/// Width, in body-text characters, at which elaborations move into their own column.
const SPLIT_CHARS: f32 = 120.0;

/// Shown in the cheatsheet overlay; keep in sync with `nav.rs`.
const CHEATSHEET: &[(&str, &[(&str, &str)])] = &[
    (
        "Move",
        &[
            ("j k  Down Up", "next / previous"),
            ("gg  G", "first / last"),
            ("[  ]", "previous / next section"),
            ("Ctrl+d  Ctrl+u", "5 down / up"),
            ("h  Left", "to section header, collapse; back to left column"),
            ("l  Right", "expand section; to elaborations column"),
        ],
    ),
    (
        "Act",
        &[
            ("Enter  i  a", "answer item / toggle section / jump to elaborated item"),
            ("1-9", "pick option N, then Enter to submit"),
            ("x", "todo done / undone; reopen decision"),
            ("space", "select / unselect an item or elaboration (multi-select)"),
            ("d", "remove the selected finished items, or this one, from the board"),
            ("o  za", "on an item or elaboration: expand / collapse it (zo / zc)"),
            ("zR  zM", "expand / collapse the selected items and elaborations (or all)"),
            ("K", "zoom: open the item or thread large"),
            ("f", "flow: the session's activities as a tree (Ctrl+Shift+F)"),
            ("Esc", "clear the selection"),
            ("e", "elaborate on the whole item; on a thread, follow up"),
            ("v  V", "select text / select all (visual)"),
            ("za  space", "on a section header: toggle it (zo / zc open / close)"),
            ("gt  gT", "next / previous tab"),
            ("gb", "board list (also Ctrl+O)"),
            ("gA", "away / back: agents assume answers for you to audit (Ctrl+Shift+A)"),
        ],
    ),
    (
        "Board list (Ctrl+O, gb)",
        &[
            ("j k  gg G", "move"),
            ("Enter", "open the board"),
            ("space", "mark (actions use marks, else the cursor)"),
            ("/", "filter (mouse mode: just type)"),
            ("a", "archive / unarchive"),
            ("d", "delete (to the trash, asks first)"),
            ("n", "new board in this project"),
            ("c", "add a server: address, Tab, token, Enter"),
            ("S", "archive all stale (asks first)"),
            (".  s", "show archived / sort by activity"),
            ("Esc  q", "clear filter, marks, then close"),
        ],
    ),
    (
        "Visual (selecting text)",
        &[
            ("h l  w b e", "char / word"),
            ("0  ^  $", "line start / first char / end"),
            ("j k", "row down / up"),
            ("gg  G", "text start / end"),
            ("v", "set / drop selection anchor"),
            ("o", "swap selection ends"),
            ("y", "copy selection (whole text if none)"),
            ("Enter", "elaborate on selection (word under caret if none)"),
            ("Esc", "cancel"),
        ],
    ),
    (
        "Zoom (overlay)",
        &[
            ("j k  Down Up", "scroll"),
            ("Ctrl+d  Ctrl+u", "scroll a page (also PageDown / PageUp)"),
            ("gg  G", "top / bottom"),
            ("n  p", "next / previous item or thread"),
            ("e", "elaborate on the item / follow up on the thread"),
            ("Esc  q", "close (or click outside)"),
        ],
    ),
    (
        "Flow (f, Ctrl+Shift+F)",
        &[
            ("j k  gg G", "move"),
            ("h l", "fold / to parent; unfold / to first child"),
            ("Enter  o", "fold / unfold"),
            ("1-9", "open the Nth linked item (Esc comes back)"),
            ("a p x X", "switch to it / park / done / drop"),
            ("c", "jump to what is being done now"),
            ("Esc  q  f", "close"),
        ],
    ),
    (
        "Typing (answers, notes, elaborate message)",
        &[("Enter", "submit"), ("Shift+Enter", "newline"), ("Esc", "stop typing / cancel elaborate")],
    ),
    (
        "Anywhere",
        &[
            ("?  F1", "this cheatsheet"),
            ("Ctrl+Shift+M", "vim / mouse mode"),
            ("Ctrl+Shift+L", "dark / light"),
            ("Ctrl+Tab  Ctrl+1-9", "switch tab"),
            ("Ctrl+W", "close tab (asks if items wait or an answer is started)"),
            ("Ctrl+O", "board list"),
            ("Ctrl+Shift+F", "flow tree"),
            ("Ctrl+Shift+A", "away / back"),
            ("Ctrl+Q", "close window (asks first; tabs are restored next time)"),
            ("Ctrl +  Ctrl -", "zoom (also moves the two-column breakpoint)"),
        ],
    ),
];

/// Runs the window until it is closed. `listener` is the already-bound
/// single-instance socket; it is removed on exit.
pub fn run(listener: UnixListener, socket: PathBuf, paths: Vec<PathBuf>) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("💀 todai")
            .with_app_id("todai")
            .with_inner_size([900.0, 700.0]),
        glow_options: eframe::egui_glow::GlowConfiguration { vsync: !wayland_session(), ..Default::default() },
        ..Default::default()
    };
    let result =
        eframe::run_native("todai", options, Box::new(move |cc| Ok(Box::new(App::new(cc, listener, paths)))))
            .map_err(|e| anyhow!("{e}"));
    let _ = std::fs::remove_file(&socket);
    result
}

/// Whether winit will pick its Wayland backend. Wayland compositors send no
/// frame callbacks to hidden windows, and with vsync Mesa blocks
/// `swap_buffers` until one arrives. winit can't report occlusion there, so
/// eframe keeps swapping and the stalled event loop stops answering the
/// compositor's pings ("not responding"). Elsewhere eframe skips hidden
/// windows itself, so vsync stays on.
fn wayland_session() -> bool {
    cfg!(all(unix, not(target_os = "macos")))
        && (std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("WAYLAND_SOCKET").is_some())
}

struct App {
    tabs: Vec<Tab>,
    active: usize,
    config: Config,
    md: CommonMarkCache,
    cheatsheet: bool,
    confirm_quit: bool,
    /// Set once the user confirmed, so our own Close isn't intercepted.
    closing: bool,
    requests: mpsc::Receiver<Incoming>,
    saved: Session,
    follows: Follows,
    /// The board list, while open.
    boards: Option<BoardList>,
    /// A board-list action waiting for "are you sure".
    confirm_boards: Option<Action>,
    /// A tab whose closing waits for "are you sure" (pending items or a draft).
    confirm_close: Option<usize>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, listener: UnixListener, paths: Vec<PathBuf>) -> App {
        let config = Config::load();
        apply_theme(&cc.egui_ctx, config.theme);
        let sans = fc_match("sans-serif");
        // Only if it's a different file: the system font may already cover them.
        let symbols = fc_match(SYMBOLS).filter(|s| Some(s) != sans.as_ref());
        cc.egui_ctx.set_fonts(font_definitions(sans.and_then(load_font), symbols.and_then(load_font)));
        let (tx, requests) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        ipc::serve(listener, tx, move || ctx.request_repaint());

        let saved = Session::load(SESSION);
        let mut app = App {
            tabs: Vec::new(),
            active: 0,
            config,
            md: CommonMarkCache::default(),
            cheatsheet: false,
            confirm_quit: false,
            closing: false,
            requests,
            saved: saved.clone(),
            follows: Follows::default(),
            boards: None,
            confirm_boards: None,
            confirm_close: None,
        };
        // Restore last session, skipping boards that were deleted since.
        for loc in &saved.tabs {
            if let Location::File(p) = loc
                && p.exists()
            {
                // Boards opened before tracking existed join the list too.
                todai_client::tracked::track(p);
            }
            if !matches!(loc, Location::File(p) if !p.exists()) {
                app.open_or_focus(&cc.egui_ctx, loc.clone());
            }
        }
        app.active = saved.active.min(app.tabs.len().saturating_sub(1));
        app.follows.restore(&saved.follow, &input::wake(&cc.egui_ctx));
        for p in paths {
            app.open_or_focus(&cc.egui_ctx, Location::File(p));
        }
        app
    }

    fn open_or_focus(&mut self, ctx: &egui::Context, loc: Location) {
        self.active = self.open(ctx, loc);
    }

    /// Opens `loc` in a new tab unless one shows it already; its index.
    fn open(&mut self, ctx: &egui::Context, loc: Location) -> usize {
        if let Some(i) = self.tabs.iter().position(|t| t.location.same(&loc)) {
            return i;
        }
        let tab = match &loc {
            Location::File(p) => Tab::open(p.clone(), input::wake(ctx)),
            Location::Remote { server, .. } => match crate::remote::client_for(server) {
                Some(client) => Tab::remote(loc.clone(), client, input::wake(ctx)),
                None => {
                    // Without a token the tab can't load; keep it so the
                    // session remembers it, and say why it is empty.
                    let mut tab = Tab::open_failed(loc.clone());
                    tab.error = Some(format!("no token saved for {server}; run: todai open --server {server} --token ..."));
                    tab
                }
            },
        };
        self.tabs.push(tab);
        self.tabs.len() - 1
    }

    /// Boards new on followed servers open as background tabs, like an
    /// agent's board appearing; following ends with a server's last tab.
    fn follow_servers(&mut self, ctx: &egui::Context) {
        for loc in self.follows.new_boards() {
            self.open(ctx, loc);
        }
        self.follows.retain_open(&self.tabs.iter().map(|t| &t.location).collect::<Vec<_>>());
    }

    fn serve_requests(&mut self, ctx: &egui::Context) {
        while let Ok((req, reply)) = self.requests.try_recv() {
            let r = match req {
                Request::Open { path } => {
                    self.open_or_focus(ctx, Location::File(path));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    Reply::ok()
                }
                Request::OpenRemote { server, board, name } => {
                    self.open_or_focus(ctx, Location::Remote { server, board, name });
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    Reply::ok()
                }
                Request::Follow { server, known } => match crate::remote::client_for(&server) {
                    Some(client) => {
                        self.follows.follow(client, known, input::wake(ctx));
                        Reply::ok()
                    }
                    None => Reply { error: Some(format!("no token saved for {server}")), ..Reply::default() },
                },
                Request::Focus => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    Reply::ok()
                }
                Request::List => Reply {
                    ok: true,
                    tabs: self.tabs.iter().map(|t| t.location.label()).collect(),
                    active: self.active,
                    error: None,
                },
            };
            let _ = reply.send(r);
        }
    }

    /// Desktop notification for agent posts that arrived while the window
    /// is unfocused. Silently does nothing without `notify-send`.
    fn notify(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused) == Some(true);
        for t in &mut self.tabs {
            let posts = std::mem::take(&mut t.new_posts);
            if !focused {
                todai_client::notify::desktop(&t.title(), &posts);
            }
        }
    }

    fn save_session(&mut self) {
        let now = Session {
            tabs: self.tabs.iter().map(|t| t.location.clone()).collect(),
            active: self.active,
            follow: self.follows.saved(),
        };
        if now != self.saved {
            if let Err(e) = now.save(SESSION)
                && let Some(t) = self.tabs.get_mut(self.active)
            {
                t.error = Some(format!("saving session: {e:#}"));
            }
            self.saved = now;
        }
    }

    fn vim(&self) -> bool {
        self.config.input == InputMode::Vim
    }

    fn save_config(&mut self) {
        if let Err(e) = self.config.save()
            && let Some(t) = self.tabs.get_mut(self.active)
        {
            t.error = Some(format!("saving config: {e:#}"));
        }
    }

    fn toggle_theme(&mut self, ctx: &egui::Context) {
        self.config.theme = match self.config.theme {
            Theme::Dark => Theme::Light,
            Theme::Light => Theme::Dark,
        };
        apply_theme(ctx, self.config.theme);
        self.save_config();
    }

    fn toggle_input(&mut self) {
        self.config.input = match self.config.input {
            InputMode::Vim => InputMode::Mouse,
            InputMode::Mouse => InputMode::Vim,
        };
        self.save_config();
    }

    fn step_tab(&mut self, d: i32) {
        let n = self.tabs.len() as i32;
        if n > 0 {
            self.active = (self.active as i32 + d).rem_euclid(n) as usize;
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let shortcut = |m, k| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        if shortcut(Modifiers::COMMAND | Modifiers::SHIFT, Key::Tab) {
            self.step_tab(-1);
        } else if shortcut(Modifiers::COMMAND, Key::Tab) {
            self.step_tab(1);
        }
        let digits = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        for (i, k) in digits.into_iter().enumerate() {
            if shortcut(Modifiers::COMMAND, k) && i < self.tabs.len() {
                self.active = i;
            }
        }
        if shortcut(Modifiers::COMMAND, Key::W) {
            self.close_tab(self.active);
        }
        if shortcut(Modifiers::COMMAND, Key::O) {
            self.toggle_boards(ctx);
        }
        if shortcut(Modifiers::COMMAND, Key::Q) {
            self.confirm_quit = true;
        }
        if shortcut(Modifiers::COMMAND | Modifiers::SHIFT, Key::L) {
            self.toggle_theme(ctx);
        }
        if shortcut(Modifiers::COMMAND | Modifiers::SHIFT, Key::M) {
            self.toggle_input();
        }
        if shortcut(Modifiers::COMMAND | Modifiers::SHIFT, Key::F) {
            self.toggle_flow();
        }
        if shortcut(Modifiers::COMMAND | Modifiers::SHIFT, Key::A) {
            self.toggle_away();
        }
        if shortcut(Modifiers::NONE, Key::F1) {
            self.cheatsheet = !self.cheatsheet;
        }
        if self.cheatsheet && shortcut(Modifiers::NONE, Key::Escape) {
            self.cheatsheet = false;
        }
    }

    /// Marks the operator away on every open board, or back if they are
    /// away on all of them.
    fn toggle_away(&mut self) {
        let on = todai_client::tab::away_target(self.tabs.iter().map(|t| &t.state));
        for t in &mut self.tabs {
            if t.state.away.is_some() != on {
                t.send(Kind::Away { on });
            }
        }
    }

    fn toggle_flow(&mut self) {
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.nav.toggle_flow(&t.state);
        }
    }

    /// Closes tab `i`, asking first if it holds something you'd lose sight
    /// of: items waiting for you, or an answer you started typing.
    fn close_tab(&mut self, i: usize) {
        let Some(t) = self.tabs.get(i) else { return };
        if waiting(t) > 0 || t.drafts.values().any(|d| !d.trim().is_empty()) {
            self.confirm_close = Some(i);
        } else {
            self.close_tab_now(i);
        }
    }

    fn close_tab_now(&mut self, i: usize) {
        if i < self.tabs.len() {
            self.tabs.remove(i);
            self.active = active_after_close(self.active, i, self.tabs.len());
        }
    }

    fn close_dialog(&mut self, ctx: &egui::Context) -> bool {
        let Some(i) = self.confirm_close else { return false };
        let Some(t) = self.tabs.get(i) else {
            self.confirm_close = None;
            return false;
        };
        let mut why = Vec::new();
        match waiting(t) {
            0 => {}
            1 => why.push("1 item waits for you".to_owned()),
            n => why.push(format!("{n} items wait for you")),
        }
        if t.drafts.values().any(|d| !d.trim().is_empty()) {
            why.push("an answer you started is lost".to_owned());
        }
        let body = format!("{}. The board stays; reopen it from Boards (Ctrl+O).", why.join("; "));
        match confirm(ctx, "close-tab", &format!("Close {}?", t.title()), &body, "Close tab") {
            Some(true) => {
                self.confirm_close = None;
                self.close_tab_now(i);
            }
            Some(false) => self.confirm_close = None,
            None => {}
        }
        true
    }

    fn open_locations(&self) -> Vec<Location> {
        self.tabs.iter().map(|t| t.location.clone()).collect()
    }

    /// Opens the board list (local boards at once, servers' in the
    /// background), or closes it.
    fn toggle_boards(&mut self, ctx: &egui::Context) {
        self.boards = match self.boards {
            Some(_) => None,
            None => {
                let mut list = BoardList::new(&tracked::list(), &self.open_locations(), boardlist::now_ms());
                list.fetch(&crate::remote::saved_servers(), input::wake(ctx));
                Some(list)
            }
        };
    }

    fn reload_boards(&mut self) {
        let open = self.open_locations();
        if let Some(list) = &mut self.boards {
            list.reload(&tracked::list(), &open, boardlist::now_ms());
        }
    }

    /// Closes the tabs showing `loc` (it is being moved away).
    fn close_tabs_of(&mut self, loc: &Location) {
        while let Some(i) = self.tabs.iter().position(|t| t.location.same(loc)) {
            self.close_tab_now(i);
        }
    }

    fn board_action(&mut self, ctx: &egui::Context, action: Action) {
        let mut notice = None;
        match action {
            Action::Close => self.boards = None,
            Action::Open(loc) => {
                self.open_or_focus(ctx, loc);
                self.boards = None;
                return;
            }
            Action::Delete(_) | Action::ArchiveStale(_) => {
                self.confirm_boards = Some(action);
                return;
            }
            Action::ToggleArchive(rows) => notice = Some(self.toggle_archive(ctx, &rows)),
            Action::Create { next_to, name } => match boardlist::create(&next_to, &name) {
                Ok(loc) => {
                    match &loc {
                        Location::File(path) => tracked::track(path),
                        Location::Remote { server, .. } => self.refetch(ctx, [server.clone()].into()),
                    }
                    self.open(ctx, loc);
                    notice = Some(boardlist::created_notice(&name));
                }
                Err(e) => notice = Some(format!("{e:#}")),
            },
            Action::Connect { url, token } => notice = Some(self.connect(ctx, &url, &token)),
        }
        self.reload_boards();
        if let Some(list) = &mut self.boards {
            list.notice = notice;
        }
    }

    /// The add-a-server form: opens every board of the server as background
    /// tabs and follows it, as `todai open --server URL --token T` does.
    fn connect(&mut self, ctx: &egui::Context, url: &str, token: &str) -> String {
        match crate::remote::connect(url, token) {
            Ok((client, boards)) => {
                let known: Vec<String> = boards.iter().map(|b| b.id.clone()).collect();
                for b in &boards {
                    let loc = Location::Remote { server: client.base().into(), board: b.id.clone(), name: b.name.clone() };
                    self.open(ctx, loc);
                }
                let base = client.base().to_owned();
                self.follows.follow(client, known, input::wake(ctx));
                self.refetch(ctx, [base.clone()].into());
                format!("Connected to {base}: {} board(s) opened in tabs; new ones open as they come.", boards.len())
            }
            Err(e) => format!("Couldn't connect: {e:#}"),
        }
    }

    /// Archives (unarchives) rows, local or remote; their tabs close first.
    fn toggle_archive(&mut self, ctx: &egui::Context, rows: &[boardlist::Row]) -> String {
        for r in rows.iter().filter(|r| r.host.is_some()) {
            self.close_tabs_of(&r.location());
        }
        let (msg, refetch) = boardlist::archive_all(rows, true, |p| self.close_tabs_of(&Location::File(p.to_owned())));
        self.refetch(ctx, refetch);
        msg
    }

    /// Lists these servers' boards again, after acting on them.
    fn refetch(&mut self, ctx: &egui::Context, servers: boardlist::Refetch) {
        if let Some(list) = &mut self.boards
            && !servers.is_empty()
        {
            list.fetch(&servers.into_iter().collect::<Vec<_>>(), input::wake(ctx));
        }
    }

    /// "Are you sure" for deleting boards and archiving all stale ones.
    fn boards_dialog(&mut self, ctx: &egui::Context) -> bool {
        let Some(action) = self.confirm_boards.clone() else { return false };
        let Some((title, body, yes)) = boardlist::confirm_text(&action) else { return false };
        match confirm(ctx, "boards", &title, &body, yes) {
            Some(true) => {
                self.confirm_boards = None;
                let notice = match action {
                    Action::Delete(rows) => boardlist::delete_all(&rows, manage::home_trash().as_deref(), |p| {
                        self.close_tabs_of(&Location::File(p.to_owned()))
                    }),
                    Action::ArchiveStale(rows) => self.toggle_archive(ctx, &rows),
                    _ => unreachable!(),
                };
                self.reload_boards();
                if let Some(list) = &mut self.boards {
                    list.notice = Some(notice);
                }
            }
            Some(false) => self.confirm_boards = None,
            None => {}
        }
        true
    }

    /// Confirmation for closing the window. Returns true while it is shown;
    /// it takes all keys so nothing reaches the board underneath.
    fn quit_dialog(&mut self, ctx: &egui::Context) -> bool {
        if !self.confirm_quit {
            return false;
        }
        let body = "Open tabs come back the next time you run todai.";
        match confirm(ctx, "quit", "Close todai?", body, "Close window") {
            Some(true) => {
                self.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(false) => self.confirm_quit = false,
            None => {}
        }
        true
    }

    fn trash_dialog(&mut self, ctx: &egui::Context) -> bool {
        let Some(tab) = self.tabs.get_mut(self.active) else { return false };
        let Some(ids) = tab.confirm_trash.clone() else { return false };
        let title = match ids.len() {
            1 => format!("Remove {} from the board?", ids[0]),
            n => format!("Remove {n} items from the board?"),
        };
        let body = format!("{}\nThey are gone from the board for good; the agent is not told.", ids.join(", "));
        match confirm(ctx, "trash", &title, &body, "Remove") {
            Some(true) => {
                tab.confirm_trash = None;
                if tab.send(Kind::Trash { ids }) {
                    tab.nav.marked.clear();
                }
            }
            Some(false) => tab.confirm_trash = None,
            None => {}
        }
        true
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let (mut theme, mut input, mut help, mut boards, mut flow, mut away, mut close) = (false, false, false, false, false, false, None);
        Panel::top("tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, t) in self.tabs.iter().enumerate() {
                    let label = match waiting(t) {
                        0 => t.title_marked(),
                        n => format!("{}  {n}", t.title_marked()),
                    };
                    let r = ui.selectable_label(i == self.active, label);
                    let hover = match t.link() {
                        todai_client::tab::Link::Ok => t.location.label(),
                        l => format!("{}\n{}", t.location.label(), l.describe()),
                    };
                    if r.on_hover_text(hover).clicked() {
                        self.active = i;
                    }
                    let x = ui.add(egui::Button::new(RichText::new("×").weak()).small().frame(false));
                    if x.on_hover_text("Close tab (Ctrl+W)").clicked() {
                        close = Some(i);
                    }
                    ui.add_space(6.0);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Quit").on_hover_text("Close the window (Ctrl+Q)").clicked() {
                        self.confirm_quit = true;
                    }
                    let label = match self.config.theme {
                        Theme::Dark => "Light",
                        Theme::Light => "Dark",
                    };
                    theme = ui.small_button(label).on_hover_text("Ctrl+Shift+L").clicked();
                    let label = match self.config.input {
                        InputMode::Vim => "vim",
                        InputMode::Mouse => "mouse",
                    };
                    input = ui
                        .small_button(label)
                        .on_hover_text("Input mode. Mouse works in both; vim adds single-key commands. Ctrl+Shift+M")
                        .clicked();
                    help = ui.small_button("?").on_hover_text("Keyboard cheatsheet (? or F1)").clicked();
                    boards = ui.small_button("Boards").on_hover_text("Tracked boards: open, create, archive, delete (Ctrl+O, gb)").clicked();
                    let since = todai_client::tab::away_since(self.tabs.iter().map(|t| &t.state));
                    away = match since {
                        Some(t) => ui
                            .add(egui::Button::new(
                                RichText::new(format!("Away {} · I'm back", todai_client::tab::since_label(t)))
                                    .color(ui.visuals().warn_fg_color)
                                    .strong(),
                            ).small())
                            .on_hover_text("Agents are assuming answers; you audit them on return (Ctrl+Shift+A, gA)")
                            .clicked(),
                        None => ui
                            .small_button("Away")
                            .on_hover_text("Tell agents you are away: they assume answers instead of waiting, for you to audit later (Ctrl+Shift+A, gA)")
                            .clicked(),
                    };
                    if let Some(t) = self.tabs.get(self.active) {
                        flow = ui
                            .small_button(flow_label(&t.state))
                            .on_hover_text("The session's activities as a tree; parked ones are work set aside (f, Ctrl+Shift+F)")
                            .clicked();
                    }
                });
            });
        });
        if let Some(i) = close {
            self.close_tab(i);
        }
        if theme {
            self.toggle_theme(ui.ctx());
        }
        if input {
            self.toggle_input();
        }
        if help {
            self.cheatsheet = !self.cheatsheet;
        }
        if boards {
            self.toggle_boards(ui.ctx());
        }
        if flow {
            self.toggle_flow();
        }
        if away {
            self.toggle_away();
        }
    }

    fn cheatsheet(&mut self, ctx: &egui::Context) {
        let screen = ctx.content_rect();
        let font = egui::FontId::monospace(13.0);
        let char_w = ctx.fonts_mut(|f| f.glyph_width(&font, 'n'));
        let key_w = 20.0 * char_w;
        let width = (screen.width() - 32.0).clamp(240.0, 1000.0);
        // Two columns only when each still fits the key column plus a readable description.
        let columns = if width >= 2.0 * (key_w + 40.0 * char_w) { 2 } else { 1 };

        let mut open = self.cheatsheet;
        egui::Window::new("Keyboard")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .fixed_size([width, (screen.height() - 80.0).max(120.0)])
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    if !self.vim() {
                        ui.add(
                            egui::Label::new(
                                RichText::new("Mouse mode: single-key commands are off. Ctrl+Shift+M turns them on.")
                                    .weak(),
                            )
                            .wrap(),
                        );
                        ui.add_space(6.0);
                    }
                    let section = |ui: &mut egui::Ui, title: &str, rows: &[(&str, &str)]| {
                        ui.label(RichText::new(title).strong());
                        for (keys, what) in rows {
                            ui.horizontal_top(|ui| {
                                ui.add_sized(
                                    [key_w, ui.spacing().interact_size.y],
                                    egui::Label::new(RichText::new(*keys).font(font.clone())).halign(Align::LEFT),
                                );
                                ui.add(egui::Label::new(*what).wrap());
                            });
                        }
                        ui.add_space(8.0);
                    };
                    if columns == 2 {
                        ui.columns(2, |cols| {
                            for (i, (title, rows)) in CHEATSHEET.iter().enumerate() {
                                section(&mut cols[usize::from(i >= 3)], title, rows);
                            }
                        });
                    } else {
                        for (title, rows) in CHEATSHEET {
                            section(ui, title, rows);
                        }
                    }
                });
            });
        self.cheatsheet = open;
    }
}

/// "Flow", with how many activities are parked.
fn flow_label(state: &crate::store::State) -> String {
    match state.flows.iter().filter(|f| f.status == crate::store::FlowStatus::Parked).count() {
        0 => "Flow".into(),
        n => format!("Flow · {n} parked"),
    }
}

/// Decisions and todos waiting for the operator on a tab.
fn waiting(t: &Tab) -> usize {
    t.state.decisions.iter().filter(|d| d.status == DecisionStatus::Pending).count()
        + t.state.todos.iter().filter(|t| t.done.is_none()).count()
}

/// Index of the active tab after closing tab `closed`, given the count left.
fn active_after_close(active: usize, closed: usize, remaining: usize) -> usize {
    if closed < active || active >= remaining { active.saturating_sub(1) } else { active }
}

impl eframe::App for App {
    // Runs even while the window is hidden, so socket requests never stall.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // A close from the compositor (or the title bar) asks first, like Quit.
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_quit = true;
        }
        self.serve_requests(ctx);
        self.follow_servers(ctx);
        for t in &mut self.tabs {
            t.reload_if_dirty();
        }
        self.notify(ctx);
        self.save_session();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.shortcuts(&ctx);

        let vim = self.vim();
        let dialog = self.quit_dialog(&ctx)
            || self.trash_dialog(&ctx)
            || self.close_dialog(&ctx)
            || self.boards_dialog(&ctx);
        let mut outcome = None;
        if !dialog && let Some(list) = &mut self.boards {
            // The board list owns the keyboard while open.
            if let Some(a) = input::handle_boards(&ctx, list, vim) {
                self.board_action(&ctx, a);
            }
        } else if !dialog && let Some(tab) = self.tabs.get_mut(self.active) {
            outcome = Some(input::handle(&ctx, tab, vim));
        }
        if let Some(o) = &outcome {
            if o.toggle_cheatsheet {
                self.cheatsheet = !self.cheatsheet;
            }
            if o.close_cheatsheet {
                self.cheatsheet = false;
            }
            if let Some(text) = &o.copy {
                ctx.copy_text(text.clone());
            }
            if let (Some(ids), Some(tab)) = (&o.trash, self.tabs.get_mut(self.active)) {
                tab.confirm_trash = Some(ids.clone());
            }
            if o.open_boards && self.boards.is_none() {
                self.toggle_boards(&ctx);
            }
            if o.toggle_away {
                self.toggle_away();
            }
            self.step_tab(o.tab_step);
        }

        self.top_bar(ui);
        if self.cheatsheet {
            self.cheatsheet(&ctx);
        }
        if let Some(list) = &mut self.boards {
            // Servers' boards arrive in the background.
            list.poll();
        }
        if let Some(list) = &mut self.boards
            && let Some(a) = boards::show(&ctx, list, vim)
        {
            self.board_action(&ctx, a);
        }

        let Some(tab) = self.tabs.get_mut(self.active) else {
            egui::CentralPanel::default_margins().show(ui, |ui| {
                ui.centered_and_justified(|ui| ui.weak("No files open. Run: todai FILE"));
            });
            return;
        };
        // Actions from a frame that also switched tabs belonged to the old tab; drop them.
        let actions = outcome.filter(|o| o.tab_step == 0).map(|o| o.kinds).unwrap_or_default();

        draw_tab(ui, tab, &mut self.md, vim, actions);
    }
}

/// One frame of a tab's board, after its keys were handled. Sends `actions`
/// plus whatever the widgets produced.
fn draw_tab(ui: &mut egui::Ui, tab: &mut Tab, md: &mut CommonMarkCache, vim: bool, mut actions: Vec<Kind>) {
    tab.nav.begin_render();
    #[cfg(test)]
    input::text_rects::clear(ui.ctx());
    status_bar(ui, tab, vim);
    prompt_panel(ui, tab, &mut actions);
    action_bar(ui, tab);

    let font = TextStyle::Body.resolve(ui.style());
    let char_w = ui.ctx().fonts_mut(|f| f.glyph_width(&font, 'n'));
    let split = ui.available_width() >= SPLIT_CHARS * char_w;

    let mut board =
        Board { state: &tab.state, drafts: &mut tab.drafts, nav: &mut tab.nav, md, vim, out: Vec::new() };
    if split {
        let half = ui.available_width() / 2.0;
        Panel::right("elaborations").resizable(true).default_size(half).show(ui, |ui| {
            ui.add_space(2.0);
            board::section_row(ui, "Elaborations", &board::elab_count(board.state), None);
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("right").auto_shrink(false).show(ui, |ui| board.elaborations(ui, true));
        });
    }
    egui::CentralPanel::default_margins().show(ui, |ui| board.left_column(ui, !split));
    actions.extend(board.out);
    tab.nav.end_render();
    flow::overlay(ui, tab, md, &mut actions);
    zoom_overlay(ui, tab, md);

    for kind in actions {
        let draft_key = match &kind {
            Kind::DecisionResolve { id, .. } | Kind::TodoDone { id, .. } => Some(id.clone()),
            _ => None,
        };
        if tab.send(kind)
            && let Some(k) = draft_key
        {
            tab.drafts.remove(&k);
        }
    }
}

fn status_bar(ui: &mut egui::Ui, tab: &Tab, vim: bool) {
    Panel::bottom("status").show(ui, |ui| {
        ui.horizontal(|ui| {
            let mode = match (vim, tab.nav.mode) {
                _ if tab.nav.zoom.is_some() => "ZOOM",
                _ if tab.nav.flow.open => "FLOW",
                (_, Mode::Insert) => "INSERT",
                (_, Mode::Prompt) => "ELABORATE",
                (true, Mode::Visual) => "VISUAL",
                (true, _) => "NORMAL",
                (false, _) => "MOUSE",
            };
            ui.label(RichText::new(mode).monospace().strong());
            if let Some(p) = tab.nav.prefix {
                ui.label(RichText::new(p.to_string()).monospace());
            }
            if let Some(err) = &tab.error {
                ui.colored_label(ui.visuals().error_fg_color, RichText::new(err).monospace());
            }
            if let Some(nav::MouseSelection { text: sel, .. }) = &tab.nav.mouse_selection {
                let short: String = sel.chars().take(40).collect();
                let more = if sel.chars().count() > 40 { "…" } else { "" };
                ui.label(format!("“{short}{more}”  Enter or right-click: elaborate · Esc: clear"));
            }
            // An error can be long (a remote tab's server is down); it wins the space.
            if tab.error.is_none() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.weak("? keys · Ctrl+Shift+M vim/mouse");
                    // Where the session is, so it's visible without opening the tree.
                    if let Some(f) = todai_core::flow::current(&tab.state) {
                        ui.separator();
                        ui.add(egui::Label::new(RichText::new(format!("now: {}", f.title)).weak()).truncate());
                    }
                });
            }
        });
    });
}

/// The zoomed item or elaboration thread: a large panel over a dimmed board
/// that fades in, like Arc's Peek. Keys are handled in `Nav::on_zoom_event`.
fn zoom_overlay(ui: &mut egui::Ui, tab: &mut Tab, md: &mut CommonMarkCache) {
    let ctx = ui.ctx().clone();
    // Animated every frame, so each opening fades in from zero.
    let t = ctx.animate_bool_with_time(egui::Id::new("zoom-fade"), tab.nav.zoom.is_some(), 0.15);
    let Some(id) = tab.nav.zoom.clone() else { return };
    let (state, nav) = (&tab.state, &mut tab.nav);
    let focus = nav::zoom_focus(&id);
    let is_item = matches!(focus, nav::Focus::Item(_));
    let thread = state.thread(&id);
    let (target, can_follow_up) = if is_item {
        (id.clone(), true)
    } else {
        match (thread.first(), thread.last()) {
            (Some(r), Some(newest)) => (r.target.clone(), newest.answer.is_some()),
            _ => (String::new(), false),
        }
    };
    if state.decision(&target).is_none() && state.todo(&target).is_none() {
        nav.zoom = None; // trashed while open
        return;
    }
    let order: Vec<String> = if is_item {
        nav.left.iter().filter_map(|f| if let nav::Focus::Item(i) = f { Some(i.clone()) } else { None }).collect()
    } else {
        state.threads().into_iter().map(|t| t[0].rid.clone()).collect()
    };
    let index = order.iter().position(|x| *x == id).unwrap_or(0);
    let title = board::item_title(state, &target);
    let screen = ctx.content_rect();
    let width = (screen.width() * 0.8).clamp(280.0, 1100.0);
    let body_height = (screen.height() * 0.85 - 150.0).max(80.0);

    let (mut close, mut step, mut follow_up) = (false, 0, false);
    let modal = egui::Modal::new(egui::Id::new("zoom"))
        .backdrop_color(egui::Color32::from_black_alpha((150.0 * t) as u8))
        .show(&ctx, |ui| {
            ui.multiply_opacity(t);
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&id).monospace().weak());
                if !is_item {
                    ui.label(RichText::new(format!("on {target}")).monospace().weak());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = ui.button("×").on_hover_text("Close (Esc)").clicked();
                    step += i32::from(ui.add_enabled(index + 1 < order.len(), egui::Button::new("Next")).on_hover_text("n").clicked());
                    step -= i32::from(ui.add_enabled(index > 0, egui::Button::new("Prev")).on_hover_text("p").clicked());
                    ui.weak(format!("{} / {}", index + 1, order.len()));
                    if !is_item {
                        ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
                    }
                });
            });
            ui.separator();
            // Fixed height: short content leaves empty space instead of the
            // panel shrinking and jumping around as you step through.
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt(("zoom", &id))
                .min_scrolled_height(body_height)
                .max_height(body_height)
                .auto_shrink(false);
            if let Some(to) = nav.zoom_scroll_to.take() {
                scroll = scroll.vertical_scroll_offset(to);
            }
            let out = scroll.show(ui, |ui| {
                ui.push_id("zoom-md", |ui| {
                    if is_item {
                        board::item_zoom(ui, md, state, &id);
                    } else {
                        for (i, t) in thread.iter().enumerate() {
                            if i > 0 {
                                ui.separator();
                            }
                            board::turn(ui, md, state, t);
                        }
                    }
                });
            });
            nav.zoom_offset = out.state.offset.y;
            ui.separator();
            ui.horizontal(|ui| {
                let (label, hint) = if is_item { ("Elaborate", "e elaborate") } else { ("Follow up", "e follow up") };
                if can_follow_up {
                    follow_up = ui.button(label).on_hover_text("e").clicked();
                }
                ui.weak(format!("j k scroll · n p next / previous · {hint} · Esc close"));
            });
        });
    if close || modal.should_close() {
        nav.zoom = None;
    } else if step != 0 {
        nav.zoom_step(state, step as isize);
    } else if follow_up {
        nav.zoom = None;
        nav.follow_up(state, &focus);
    }
}

/// What you can do with the selection; shown only while something is selected.
fn action_bar(ui: &mut egui::Ui, tab: &mut Tab) {
    let n = tab.nav.marked.len();
    if n == 0 {
        return;
    }
    let trashable = tab.nav.trashable_marked(&tab.state);
    Panel::bottom("actions").show(ui, |ui| {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{n} selected")).strong());
            ui.separator();
            if ui.button("Expand").on_hover_text("Expand the selected items and elaborations (zR)").clicked() {
                tab.nav.fold_marked(&tab.state, true);
            }
            if ui.button("Collapse").on_hover_text("Collapse the selected items and elaborations (zM)").clicked() {
                tab.nav.fold_marked(&tab.state, false);
            }
            let label = if trashable.len() == n { "🗑 Delete".to_owned() } else { format!("🗑 Delete {}", trashable.len()) };
            let hint = if trashable.len() == n {
                "Remove from the board (d)"
            } else {
                "Remove the finished items and elaborations among the selected (d); pending items stay"
            };
            if ui.add_enabled(!trashable.is_empty(), egui::Button::new(label)).on_hover_text(hint).clicked() {
                tab.confirm_trash = Some(trashable.clone());
            }
            if ui.button("Deselect all").on_hover_text("Clear the selection (Esc)").clicked() {
                tab.nav.marked.clear();
            }
        });
        ui.add_space(2.0);
    });
}

/// The elaboration message editor, shown while a request is being written.
fn prompt_panel(ui: &mut egui::Ui, tab: &mut Tab, actions: &mut Vec<Kind>) {
    let state = &tab.state;
    let nav = &mut tab.nav;
    let Some(p) = nav.prompt.as_mut() else { return };
    let mut send = false;
    let mut cancel = false;
    Panel::bottom("prompt").show(ui, |ui| {
        ui.add_space(4.0);
        let title = state
            .decision(&p.target)
            .map(|d| d.title.as_str())
            .or_else(|| state.todo(&p.target).map(|t| t.title.as_str()))
            .unwrap_or("");
        ui.horizontal_wrapped(|ui| {
            match &p.parent {
                Some(rid) => {
                    ui.label(RichText::new("Follow up on").strong());
                    ui.label(RichText::new(rid).monospace().weak());
                    ui.label(RichText::new(format!("in thread {} on {}", state.thread_root(rid), p.target)).monospace().weak());
                }
                None => {
                    ui.label(RichText::new("Elaborate on").strong());
                    ui.label(RichText::new(&p.target).monospace().weak());
                }
            }
            ui.weak(title);
        });
        let quote: String = p.selection.chars().take(300).collect();
        let ellipsis = if p.selection.chars().count() > 300 { "…" } else { "" };
        ui.label(RichText::new(format!("“{quote}{ellipsis}”")).italics());
        ui.horizontal(|ui| {
            let edit = TextEdit::multiline(&mut p.note)
                .desired_rows(2)
                .hint_text("message for the agent (optional) · Enter sends · Shift+Enter newline · Esc cancels")
                .desired_width(ui.available_width() - 130.0);
            let resp = ui.add(edit);
            if matches!(nav.focus_request, Some(FocusRequest::Prompt)) {
                resp.request_focus();
                nav.focus_request = None;
            }
            nav.prompt_focused = resp.has_focus();
            send = ui.button("Send").clicked();
            cancel = ui.button("Cancel").clicked();
        });
        ui.add_space(4.0);
    });
    if send && let Some(p) = nav.prompt.take() {
        let note = Some(p.note.trim().to_owned()).filter(|n| !n.is_empty());
        actions.push(Kind::ElabRequest { rid: String::new(), target: p.target, selection: p.selection, note, parent: p.parent });
    }
    if cancel {
        nav.prompt = None;
    }
}

/// A yes/no dialog that owns the keyboard while shown: `Enter`/`y` confirm,
/// `Esc`/`n` cancel. Returns `None` while undecided.
fn confirm(ctx: &egui::Context, id: &str, title: &str, body: &str, yes_label: &str) -> Option<bool> {
    let (mut yes, mut no) = (false, false);
    ctx.input_mut(|i| {
        i.events.retain(|ev| match ev {
            egui::Event::Key { key, pressed, .. } => {
                yes |= *pressed && *key == Key::Enter;
                no |= *pressed && *key == Key::Escape;
                false
            }
            egui::Event::Text(t) => {
                yes |= t == "y";
                no |= t == "n";
                false
            }
            _ => true,
        });
    });
    let modal = egui::Modal::new(egui::Id::new(id)).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.heading(title);
        ui.add_space(4.0);
        ui.add(egui::Label::new(body).wrap());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            yes |= ui.button(yes_label).clicked();
            no |= ui.button("Cancel").clicked();
            ui.weak("Enter / y · Esc / n");
        });
    });
    if yes {
        Some(true)
    } else if no || modal.should_close() {
        Some(false)
    } else {
        None
    }
}

/// A fontconfig pattern for symbols agents write that neither the usual
/// sans-serif fonts nor Hack have: check and cross marks (U+2713, U+2717).
const SYMBOLS: &str = "sans-serif:charset=2713 2717";

/// Body text: the system's sans-serif first, then egui's bundled fonts, then
/// Hack (already loaded for monospace), which has arrows and box drawing that
/// the bundled proportional fonts lack and would draw as boxes, then a system
/// font that has the remaining symbols.
fn font_definitions(system: Option<Vec<u8>>, symbols: Option<Vec<u8>>) -> egui::FontDefinitions {
    let mut defs = egui::FontDefinitions::default();
    let prop = defs.families.entry(egui::FontFamily::Proportional).or_default();
    prop.push("Hack".to_owned());
    if let Some(bytes) = system {
        prop.insert(0, "system".to_owned());
        defs.font_data.insert("system".to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
    }
    if let Some(bytes) = symbols {
        prop.push("symbols".to_owned());
        defs.font_data.insert("symbols".to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
    }
    defs
}

/// The font file fontconfig picks for `pattern`, if fontconfig is there.
fn fc_match(pattern: &str) -> Option<String> {
    let out = std::process::Command::new("fc-match").args(["-f", "%{file}", pattern]).output().ok()?;
    out.status.success().then(|| String::from_utf8(out.stdout).ok()).flatten().filter(|p| !p.is_empty())
}

/// The font at `path`, if it parses (egui panics on a font it can't read).
fn load_font(path: String) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    skrifa::FontRef::from_index(&bytes, 0).is_ok().then_some(bytes)
}

fn apply_theme(ctx: &egui::Context, theme: Theme) {
    ctx.set_theme(match theme {
        Theme::Dark => egui::Theme::Dark,
        Theme::Light => egui::Theme::Light,
    });
}

#[cfg(test)]
mod tests;
