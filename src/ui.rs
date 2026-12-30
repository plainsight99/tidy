//! The window: a sidebar of modules and, for each module, an intro, a scan, results and a finish screen.
//!
//! Each [`Module`] moves through [`Phase`]s: Intro → Scanning → Results → Cleaning → Done.
//! Scans and cleans run on background threads; [`App::poll`] collects their results each frame.
//! Quick Clean runs the Cleanup, Large Files and Startup Items scans together and shows their results side by side.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use eframe::egui::{
    self, epaint::Mesh, Align, Align2, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText, Sense, Shape,
    Stroke, Vec2,
};

use crate::platform;
use crate::reminder::{Interval, Reminder};
use crate::scan::{self, plural, CleanReport, Group, Job, Msg};

const TEXT: Color32 = Color32::from_rgb(245, 243, 250);
const TEXT_DIM: Color32 = Color32::from_rgb(178, 170, 196);
const BASE_TOP: Color32 = Color32::from_rgb(38, 26, 58);
const BASE_BOTTOM: Color32 = Color32::from_rgb(16, 12, 28);

/// One section of the sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Module {
    QuickClean,
    Cleanup,
    LargeFiles,
    Startup,
    Apps,
}

impl Module {
    const ALL: [Module; 5] = [Module::QuickClean, Module::Cleanup, Module::LargeFiles, Module::Startup, Module::Apps];

    /// Whether this module does anything on the current OS (the Uninstaller is macOS-only).
    fn available(self) -> bool {
        self != Module::Apps || !platform::app_dirs(&platform::home()).is_empty()
    }
    fn index(self) -> usize {
        Module::ALL.iter().position(|m| *m == self).unwrap()
    }
    fn title(self) -> &'static str {
        match self {
            Module::QuickClean => "Quick Clean",
            Module::Cleanup => "Cleanup",
            Module::LargeFiles => "Large Files",
            Module::Startup => "Startup Items",
            Module::Apps => "Applications",
        }
    }
    fn accent(self) -> Color32 {
        match self {
            Module::QuickClean => Color32::from_rgb(232, 72, 196),
            Module::Cleanup => Color32::from_rgb(60, 200, 90),
            Module::LargeFiles => Color32::from_rgb(40, 196, 204),
            Module::Startup => Color32::from_rgb(70, 130, 255),
            Module::Apps => Color32::from_rgb(255, 150, 50),
        }
    }
    fn subtitle(self) -> &'static str {
        match self {
            Module::QuickClean => "One scan for junk, large files and startup items.",
            Module::Cleanup => "Find caches, logs and other leftovers that are safe to remove.",
            Module::LargeFiles => "Find big files you may have forgotten about.",
            Module::Startup => "Review the helpers that start when you log in.",
            Module::Apps => "See installed apps and how much space each one takes.",
        }
    }
    fn bullets(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Module::QuickClean => &[
                ("Cleanup", "Junk files and the trash"),
                ("Large Files", "Big files to review"),
                ("Startup Items", "Helpers to check"),
            ],
            Module::Cleanup => &[("System Junk", platform::JUNK_SUMMARY), (platform::TRASH_NAME, "Everything already deleted but not yet emptied")],
            Module::LargeFiles => &[("Large Files", "Files over 50 MB, filtered by when you last opened them")],
            Module::Startup => &[("Startup Items", "Background helpers that start at login")],
            Module::Apps => &[("Uninstaller", "All apps with the space they take")],
        }
    }
    fn jobs(self) -> &'static [Job] {
        match self {
            Module::QuickClean => &[Job::Junk, Job::Large, Job::Startup],
            Module::Cleanup => &[Job::Junk],
            Module::LargeFiles => &[Job::Large],
            Module::Startup => &[Job::Startup],
            Module::Apps => &[Job::Apps],
        }
    }
    fn scanning_title(self) -> &'static str {
        match self {
            Module::QuickClean => "Scanning...",
            Module::Cleanup => "Looking for junk...",
            Module::LargeFiles => "Looking for large files...",
            Module::Startup => "Checking startup items...",
            Module::Apps => "Measuring your apps...",
        }
    }
    fn action(self) -> &'static str {
        match self {
            Module::QuickClean => "Run",
            Module::Cleanup => "Clean",
            Module::LargeFiles => "Remove",
            Module::Startup => "Remove",
            Module::Apps => "Uninstall",
        }
    }
    /// The module whose results a job fills in (Quick Clean borrows the other modules' results).
    fn owner_of(job: Job) -> Module {
        match job {
            Job::Junk => Module::Cleanup,
            Job::Large => Module::LargeFiles,
            Job::Startup => Module::Startup,
            Job::Apps => Module::Apps,
        }
    }
}

enum Phase {
    Intro,
    Scanning,
    Results,
    Cleaning,
    Done(CleanReport),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AgeFilter {
    All,
    Week,
    Month,
    HalfYear,
    Year,
}

impl AgeFilter {
    const ALL: [AgeFilter; 5] = [AgeFilter::All, AgeFilter::Week, AgeFilter::Month, AgeFilter::HalfYear, AgeFilter::Year];
    fn label(self) -> &'static str {
        match self {
            AgeFilter::All => "All Files",
            AgeFilter::Week => "One Week Ago",
            AgeFilter::Month => "One Month Ago",
            AgeFilter::HalfYear => "Six Months Ago",
            AgeFilter::Year => "One Year Ago",
        }
    }
    fn min_days(self) -> u64 {
        match self {
            AgeFilter::All => 0,
            AgeFilter::Week => 7,
            AgeFilter::Month => 30,
            AgeFilter::HalfYear => 182,
            AgeFilter::Year => 365,
        }
    }
    fn keeps(self, accessed: Option<SystemTime>) -> bool {
        if self == AgeFilter::All {
            return true;
        }
        let Some(t) = accessed else { return true };
        SystemTime::now().duration_since(t).map(|d| d.as_secs() / 86_400 >= self.min_days()).unwrap_or(false)
    }
}

struct ModuleState {
    phase: Phase,
    groups: Vec<Group>,
    status: String,
    rx: Option<Receiver<Msg>>,
    clean_rx: Option<Receiver<CleanReport>>,
    pending: usize,
    started: f64,
    confirm: bool,
    filter: AgeFilter,
}

impl ModuleState {
    fn new() -> Self {
        Self {
            phase: Phase::Intro,
            groups: Vec::new(),
            status: String::new(),
            rx: None,
            clean_rx: None,
            pending: 0,
            started: 0.0,
            confirm: false,
            filter: AgeFilter::All,
        }
    }
    fn selected(&self) -> (usize, u64) {
        let items = self.groups.iter().flat_map(|g| g.items.iter()).filter(|i| i.selected);
        items.fold((0, 0), |(n, s), i| (n + 1, s + i.size))
    }
}

pub struct App {
    current: Module,
    states: Vec<ModuleState>,
    screenshot: Option<PathBuf>,
    frames: u32,
    shot_requested: bool,
    shot_done: Arc<AtomicBool>,
    reminder: Reminder,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<PathBuf>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.override_text_color = Some(TEXT);
        visuals.selection.bg_fill = Color32::from_rgb(232, 72, 196);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_white_alpha(18);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_white_alpha(32);
        visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        visuals.widgets.active.corner_radius = CornerRadius::same(8);
        cc.egui_ctx.set_visuals(visuals);
        Self {
            current: Module::QuickClean,
            states: Module::ALL.iter().map(|_| ModuleState::new()).collect(),
            screenshot,
            frames: 0,
            shot_requested: false,
            shot_done: Arc::new(AtomicBool::new(false)),
            reminder: Reminder::load(),
        }
    }

    fn state(&mut self, m: Module) -> &mut ModuleState {
        &mut self.states[m.index()]
    }

    fn start_scan(&mut self, m: Module, now: f64, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let jobs: Vec<Job> = m.jobs().to_vec();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for job in jobs {
                let groups = scan::run(job, &tx);
                let _ = tx.send(Msg::Done { job, groups });
                ctx.request_repaint();
            }
        });
        let st = self.state(m);
        st.phase = Phase::Scanning;
        st.rx = Some(rx);
        st.pending = m.jobs().len();
        st.started = now;
        st.status = "Starting...".into();
        if m == Module::QuickClean {
            for job in m.jobs() {
                let owner = Module::owner_of(*job);
                self.state(owner).phase = Phase::Scanning;
            }
        }
    }

    fn start_clean(&mut self, m: Module, ctx: &egui::Context) {
        // Quick Clean runs the cleanup of everything selected in the modules it scanned.
        let sources: Vec<Module> = if m == Module::QuickClean {
            vec![Module::Cleanup, Module::LargeFiles, Module::Startup]
        } else {
            vec![m]
        };
        let groups: Vec<Group> = sources.iter().flat_map(|s| self.states[s.index()].groups.clone()).collect();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let report = scan::clean(&groups);
            let _ = tx.send(report);
            ctx.request_repaint();
        });
        let st = self.state(m);
        st.phase = Phase::Cleaning;
        st.clean_rx = Some(rx);
        if m == Module::QuickClean {
            for s in sources {
                let st = self.state(s);
                st.phase = Phase::Intro;
                st.groups.clear();
            }
        }
    }

    fn poll(&mut self) {
        let mut arrived: Vec<(Module, Msg)> = Vec::new();
        for m in Module::ALL {
            let st = &mut self.states[m.index()];
            if let Some(rx) = &st.rx {
                while let Ok(msg) = rx.try_recv() {
                    arrived.push((m, msg));
                }
            }
            if let Some(rx) = &st.clean_rx {
                if let Ok(report) = rx.try_recv() {
                    st.phase = Phase::Done(report);
                    st.clean_rx = None;
                }
            }
        }
        for (m, msg) in arrived {
            match msg {
                Msg::Progress { text, .. } => self.state(m).status = text,
                Msg::Done { job, groups } => {
                    let owner = Module::owner_of(job);
                    {
                        let o = self.state(owner);
                        o.groups = groups;
                        o.phase = Phase::Results;
                    }
                    let st = self.state(m);
                    st.pending = st.pending.saturating_sub(1);
                    let finished_smart_care = st.pending == 0 && m == Module::QuickClean;
                    if st.pending == 0 {
                        st.rx = None;
                        if m == Module::QuickClean {
                            st.phase = Phase::Results;
                        }
                    }
                    if finished_smart_care && self.screenshot.is_none() {
                        self.reminder.mark_run();
                    }
                }
            }
        }
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        self.frames += 1;
        ctx.request_repaint();
        if self.shot_done.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.frames >= 120 && !self.shot_requested {
            self.shot_requested = true;
            let done = self.shot_done.clone();
            let repaint = ctx.clone();
            ctx.request_screenshot(move |image| {
                let [w, h] = image.size;
                let bytes: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                match image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                    Some(img) => {
                        if let Err(e) = img.save(&path) {
                            eprintln!("could not save screenshot: {e}");
                        }
                    }
                    None => eprintln!("screenshot had an unexpected size"),
                }
                done.store(true, Ordering::SeqCst);
                repaint.request_repaint();
            });
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll();
        self.handle_screenshot(&ctx);

        let accent = self.current.accent();
        paint_background(ui.painter(), ui.max_rect(), accent);

        egui::Panel::left("sidebar")
            .exact_size(230.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(Color32::from_black_alpha(70)).inner_margin(egui::Margin::same(14)))
            .show(ui, |ui| self.sidebar(ui));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(36, 28)))
            .show(ui, |ui| self.module_view(ui, &ctx));

        let busy = self.states.iter().any(|s| matches!(s.phase, Phase::Scanning | Phase::Cleaning));
        if busy {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}

// ---------- sidebar ----------

impl App {
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(26.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
            let p = ui.painter();
            p.circle_filled(r.center(), 13.0, Color32::from_rgb(232, 72, 196));
            p.circle_filled(r.center(), 6.0, Color32::from_rgb(38, 26, 58));
            ui.label(RichText::new("Tidy").size(19.0).strong());
        });
        ui.add_space(24.0);
        for m in Module::ALL.into_iter().filter(|m| m.available()) {
            if m == Module::Cleanup {
                ui.add_space(8.0);
                ui.label(RichText::new("MODULES").size(11.0).color(TEXT_DIM));
                ui.add_space(4.0);
            }
            let selected = self.current == m;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
            let p = ui.painter();
            if selected {
                p.rect_filled(rect, 10.0, Color32::from_white_alpha(28));
            } else if resp.hovered() {
                p.rect_filled(rect, 10.0, Color32::from_white_alpha(12));
            }
            let icon = Rect::from_center_size(Pos2::new(rect.left() + 24.0, rect.center().y), Vec2::splat(28.0));
            module_icon(p, icon, m);
            p.text(
                Pos2::new(rect.left() + 48.0, rect.center().y),
                Align2::LEFT_CENTER,
                m.title(),
                FontId::proportional(14.5),
                if selected { TEXT } else { TEXT_DIM },
            );
            let st = &self.states[m.index()];
            let badge = match &st.phase {
                Phase::Scanning | Phase::Cleaning => Some("•••".to_string()),
                Phase::Results if m != Module::QuickClean && m != Module::Apps => {
                    let (n, s) = st.selected();
                    if n > 0 { Some(scan::human(s)) } else { None }
                }
                _ => None,
            };
            if let Some(b) = badge {
                p.text(Pos2::new(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, b, FontId::proportional(11.5), TEXT_DIM);
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.current = m;
            }
            ui.add_space(2.0);
        }

        // Quick Clean reminder setting, pinned to the bottom of the sidebar.
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(6.0);
            ui.label(RichText::new(self.reminder.last_run_text()).size(11.5).color(TEXT_DIM));
            let mut changed = false;
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut self.reminder.enabled, "").changed();
                ui.add_enabled_ui(self.reminder.enabled, |ui| {
                    egui::ComboBox::from_id_salt("reminder_interval")
                        .selected_text(self.reminder.interval.label())
                        .width(140.0)
                        .show_ui(ui, |ui| {
                            for i in Interval::ALL {
                                changed |= ui.selectable_value(&mut self.reminder.interval, i, i.label()).changed();
                            }
                        });
                });
            });
            ui.label(RichText::new("QUICK CLEAN REMINDER").size(11.0).color(TEXT_DIM));
            if changed && self.screenshot.is_none() {
                self.reminder.save();
            }
        });
    }
}

// ---------- module screens ----------

impl App {
    fn module_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let m = self.current;
        let now = ctx.input(|i| i.time);
        match self.states[m.index()].phase {
            Phase::Intro => self.intro(ui, m, now, ctx),
            Phase::Scanning => self.scanning(ui, m, now),
            Phase::Results => {
                if m == Module::QuickClean {
                    self.smart_results(ui, ctx)
                } else {
                    self.results(ui, m, ctx)
                }
            }
            Phase::Cleaning => self.cleaning(ui, m, now),
            Phase::Done(_) => self.done(ui, m),
        }
        self.confirm_dialog(ctx, m);
    }

    fn intro(&mut self, ui: &mut egui::Ui, m: Module, now: f64, ctx: &egui::Context) {
        let full = ui.available_rect_before_wrap();
        let accent = m.accent();
        let text_w = (full.width() * 0.48).min(420.0);
        let art_center = Pos2::new(full.left() + text_w + (full.width() - text_w) / 2.0, full.top() + full.height() * 0.42);
        hero(ui.painter(), art_center, (full.height() * 0.24).min(full.width() * 0.16), accent, now, false);

        let text_rect = Rect::from_min_size(Pos2::new(full.left() + 8.0, full.top() + full.height() * 0.2), Vec2::new(text_w, full.height() * 0.6));
        ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
            ui.label(RichText::new(m.title()).size(38.0).strong());
            ui.add_space(8.0);
            ui.label(RichText::new(m.subtitle()).size(16.0).color(TEXT_DIM));
            if m == Module::QuickClean {
                if let Some(note) = self.reminder.due_message() {
                    ui.add_space(14.0);
                    egui::Frame::new()
                        .fill(accent.gamma_multiply(0.22))
                        .corner_radius(10.0)
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.label(RichText::new(note).size(13.5));
                        });
                }
            }
            ui.add_space(26.0);
            for (title, sub) in m.bullets() {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 13.0, accent.gamma_multiply(0.25));
                    ui.painter().circle_filled(r.center(), 5.0, accent);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(*title).size(15.0).strong());
                        ui.label(RichText::new(*sub).size(13.0).color(TEXT_DIM));
                    });
                });
                ui.add_space(10.0);
            }
        });

        if round_button(ui, full, "Scan", accent, true).clicked() {
            self.start_scan(m, now, ctx);
        }
    }

    fn scanning(&mut self, ui: &mut egui::Ui, m: Module, now: f64) {
        let full = ui.available_rect_before_wrap();
        let accent = m.accent();
        let center = Pos2::new(full.center().x, full.top() + full.height() * 0.38);
        hero(ui.painter(), center, (full.height() * 0.22).min(150.0), accent, now, true);
        let st = &self.states[m.index()];
        let p = ui.painter();
        p.text(Pos2::new(full.center().x, full.top() + full.height() * 0.68), Align2::CENTER_CENTER, m.scanning_title(), FontId::proportional(24.0), TEXT);
        p.text(Pos2::new(full.center().x, full.top() + full.height() * 0.68 + 30.0), Align2::CENTER_CENTER, &st.status, FontId::proportional(13.5), TEXT_DIM);
        let elapsed = (now - st.started).max(0.0) as u64;
        p.text(
            Pos2::new(full.center().x, full.top() + full.height() * 0.68 + 52.0),
            Align2::CENTER_CENTER,
            format!("{}:{:02}", elapsed / 60, elapsed % 60),
            FontId::monospace(12.0),
            TEXT_DIM,
        );
    }

    fn cleaning(&mut self, ui: &mut egui::Ui, m: Module, now: f64) {
        let full = ui.available_rect_before_wrap();
        let center = Pos2::new(full.center().x, full.top() + full.height() * 0.38);
        hero(ui.painter(), center, (full.height() * 0.22).min(150.0), m.accent(), now, true);
        let title = match m {
            Module::QuickClean => "Running your tasks...",
            Module::Cleanup => "Cleaning junk...",
            Module::Apps => "Uninstalling...",
            _ => "Removing items...",
        };
        ui.painter().text(Pos2::new(full.center().x, full.top() + full.height() * 0.7), Align2::CENTER_CENTER, title, FontId::proportional(24.0), TEXT);
    }

    fn done(&mut self, ui: &mut egui::Ui, m: Module) {
        let full = ui.available_rect_before_wrap();
        let (freed, failed) = match &self.states[m.index()].phase {
            Phase::Done(r) => (r.freed, r.failed),
            _ => (0, 0),
        };
        let center = Pos2::new(full.center().x, full.top() + full.height() * 0.32);
        let p = ui.painter();
        p.circle_filled(center, 70.0, m.accent().gamma_multiply(0.25));
        p.circle_filled(center, 52.0, m.accent());
        let check = vec![center + Vec2::new(-22.0, 0.0), center + Vec2::new(-6.0, 16.0), center + Vec2::new(24.0, -16.0)];
        p.add(Shape::line(check, Stroke::new(7.0, Color32::WHITE)));
        let (title, sub) = if failed == 0 {
            ("All done".to_string(), format!("{} freed", scan::human(freed)))
        } else {
            (
                if freed > 0 { "Partly done".to_string() } else { "Nothing was removed".to_string() },
                format!(
                    "{} freed. {} item{} could not be removed, usually because an app still has it open. Quit that app and try again.",
                    scan::human(freed),
                    failed,
                    plural(failed)
                ),
            )
        };
        p.text(Pos2::new(full.center().x, full.top() + full.height() * 0.55), Align2::CENTER_CENTER, title, FontId::proportional(30.0), TEXT);
        let sub_rect = Rect::from_center_size(Pos2::new(full.center().x, full.top() + full.height() * 0.62 + 14.0), Vec2::new(520.0, 50.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(sub_rect), |ui| {
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                ui.label(RichText::new(sub).size(15.0).color(TEXT_DIM));
            });
        });
        if round_button(ui, full, "Done", m.accent(), true).clicked() {
            let st = self.state(m);
            st.phase = Phase::Intro;
            st.groups.clear();
        }
    }

    fn smart_results(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let full = ui.available_rect_before_wrap();
        let (_, junk) = self.states[Module::Cleanup.index()].selected();
        let large = &self.states[Module::LargeFiles.index()].groups;
        let large_n: usize = large.iter().map(|g| g.items.len()).sum();
        let large_size: u64 = large.iter().map(|g| g.size()).sum();
        let login_n: usize = self.states[Module::Startup.index()].groups.iter().map(|g| g.items.len()).sum();
        let (_, all_selected) = {
            let a = self.states[Module::Cleanup.index()].selected();
            let b = self.states[Module::LargeFiles.index()].selected();
            let c = self.states[Module::Startup.index()].selected();
            (a.0 + b.0 + c.0, a.1 + b.1 + c.1)
        };

        ui.label(RichText::new("Your scan results are ready").size(30.0).strong());
        ui.label(RichText::new("Run the selected tasks, or review each part first.").size(15.0).color(TEXT_DIM));
        ui.add_space(26.0);

        let cards = [
            (Module::Cleanup, if junk > 0 { format!("{} of junk", scan::human(junk)) } else { "No junk found".into() }, "to clean"),
            (
                Module::LargeFiles,
                if large_n > 0 { format!("{} large file{} ({})", large_n, plural(large_n), scan::human(large_size)) } else { "No large files".into() },
                "to review",
            ),
            (Module::Startup, if login_n > 0 { format!("{} startup item{}", login_n, plural(login_n)) } else { "No items".into() }, "to review"),
        ];
        let gap = 18.0;
        let w = ((ui.available_width() - gap * 2.0) / 3.0).max(150.0);
        let mut go_to = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (module, value, hint) in &cards {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 230.0), Sense::click());
                let p = ui.painter();
                p.rect_filled(rect, 18.0, Color32::from_white_alpha(if resp.hovered() { 22 } else { 14 }));
                let icon = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 62.0), Vec2::splat(64.0));
                module_icon(p, icon, *module);
                p.text(Pos2::new(rect.center().x, rect.top() + 122.0), Align2::CENTER_CENTER, module.title(), FontId::proportional(15.0), TEXT_DIM);
                p.text(Pos2::new(rect.center().x, rect.top() + 150.0), Align2::CENTER_CENTER, value, FontId::proportional(17.0), TEXT);
                p.text(Pos2::new(rect.center().x, rect.top() + 172.0), Align2::CENTER_CENTER, *hint, FontId::proportional(12.5), TEXT_DIM);
                let review = Rect::from_center_size(Pos2::new(rect.center().x, rect.bottom() - 30.0), Vec2::new(96.0, 28.0));
                p.rect_filled(review, 14.0, Color32::from_white_alpha(30));
                p.text(review.center(), Align2::CENTER_CENTER, "Review", FontId::proportional(13.0), TEXT);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    go_to = Some(*module);
                }
            }
        });
        if let Some(m) = go_to {
            self.current = m;
        }

        let label = if all_selected > 0 { format!("Run\n{}", scan::human(all_selected)) } else { "Run".into() };
        if round_button(ui, full, &label, Module::QuickClean.accent(), all_selected > 0).clicked() {
            self.state(Module::QuickClean).confirm = true;
        }
        let _ = ctx;
    }

    fn results(&mut self, ui: &mut egui::Ui, m: Module, ctx: &egui::Context) {
        let full = ui.available_rect_before_wrap();
        let accent = m.accent();
        let st = &mut self.states[m.index()];
        let total: u64 = st.groups.iter().map(|g| g.size()).sum();
        let count: usize = st.groups.iter().map(|g| g.items.len()).sum();

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                let header = match m {
                    Module::Cleanup if total > 0 => format!("Found {} of junk", scan::human(total)),
                    Module::Cleanup => "No junk found".to_string(),
                    Module::LargeFiles => format!("{} large file{} found", count, plural(count)),
                    Module::Startup => format!("{} startup item{} found", count, plural(count)),
                    _ => format!("{} apps, {} in total", count, scan::human(total)),
                };
                ui.label(RichText::new(header).size(26.0).strong());
                let bin = platform::TRASH_NAME;
                let sub = match m {
                    Module::Cleanup => "Selected items are safe to remove. Review the list if you like.".to_string(),
                    Module::LargeFiles => format!("Nothing is selected for you. Pick what you no longer need; it goes to the {bin}."),
                    Module::Startup => format!("Pick helpers you don't recognise or no longer need. They go to the {bin}."),
                    _ => format!("Pick apps to uninstall. They go to the {bin}."),
                };
                ui.label(RichText::new(sub).size(14.0).color(TEXT_DIM));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(RichText::new("Start Over").size(13.0)).clicked() {
                    st.phase = Phase::Intro;
                    st.groups.clear();
                }
            });
        });
        ui.add_space(10.0);

        if m == Module::LargeFiles {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Last opened:").color(TEXT_DIM));
                for f in AgeFilter::ALL {
                    if ui.selectable_label(st.filter == f, f.label()).clicked() {
                        st.filter = f;
                    }
                }
            });
            ui.add_space(6.0);
        }

        let list_rect = Rect::from_min_max(ui.cursor().min, Pos2::new(full.right(), full.bottom() - 120.0));
        let filter = st.filter;
        ui.scope_builder(egui::UiBuilder::new().max_rect(list_rect), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if count == 0 {
                    ui.add_space(30.0);
                    ui.label(RichText::new("Nothing to tidy up here.").size(16.0).color(TEXT_DIM));
                }
                for (gi, g) in st.groups.iter_mut().enumerate() {
                    if g.items.is_empty() {
                        continue;
                    }
                    group_card(ui, g, gi, accent, filter);
                    ui.add_space(10.0);
                }
            });
        });

        let (n, size) = st.selected();
        let label = if n > 0 { format!("{}\n{}", m.action(), scan::human(size)) } else { m.action().to_string() };
        if round_button(ui, full, &label, accent, n > 0).clicked() {
            st.confirm = true;
        }
        let _ = ctx;
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context, m: Module) {
        if !self.states[m.index()].confirm {
            return;
        }
        let (n, size) = if m == Module::QuickClean {
            [Module::Cleanup, Module::LargeFiles, Module::Startup]
                .iter()
                .map(|s| self.states[s.index()].selected())
                .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
        } else {
            self.states[m.index()].selected()
        };
        let mut go = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(RichText::new(format!("Remove {} item{}?", n, plural(n))).size(18.0).strong());
            ui.add_space(6.0);
            let bin = platform::TRASH_NAME;
            let note = match m {
                Module::Cleanup | Module::QuickClean => format!("Junk and {bin} contents are deleted for good. Other files go to the {bin}."),
                _ => format!("These items will be moved to the {bin}."),
            };
            ui.label(format!("{} will be freed. {}", scan::human(size), note));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
                if ui.button(RichText::new(m.action()).strong()).clicked() {
                    go = true;
                }
            });
        });
        if go {
            self.state(m).confirm = false;
            self.start_clean(m, ctx);
        } else if cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.state(m).confirm = false;
        }
    }
}

// ---------- drawing helpers ----------

fn group_card(ui: &mut egui::Ui, g: &mut Group, gi: usize, accent: Color32, filter: AgeFilter) {
    egui::Frame::new()
        .fill(Color32::from_white_alpha(14))
        .corner_radius(14.0)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let mut all = g.items.iter().all(|i| i.selected);
                if ui.checkbox(&mut all, "").changed() {
                    for i in g.items.iter_mut().filter(|i| filter.keeps(i.accessed)) {
                        i.selected = all;
                    }
                }
                let arrow = if g.expanded { "▾" } else { "▸" };
                if ui.add(egui::Label::new(RichText::new(format!("{arrow} {}", g.title)).size(16.0).strong()).sense(Sense::click())).clicked() {
                    g.expanded = !g.expanded;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(scan::human(g.size())).size(15.0).strong());
                    let sel = g.selected_size();
                    if sel > 0 && sel != g.size() {
                        ui.label(RichText::new(format!("{} selected ·", scan::human(sel))).size(12.5).color(accent));
                    }
                });
            });
            ui.label(RichText::new(&g.description).size(12.5).color(TEXT_DIM));
            if g.expanded {
                ui.add_space(6.0);
                for (ii, item) in g.items.iter_mut().enumerate() {
                    if !filter.keeps(item.accessed) {
                        continue;
                    }
                    ui.push_id((gi, ii), |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(22.0);
                            ui.checkbox(&mut item.selected, "");
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&item.name).size(13.5));
                                let when = scan::ago(item.accessed);
                                let detail = if when.is_empty() { item.detail.clone() } else { format!("{} · {}", item.detail, when) };
                                ui.label(RichText::new(detail).size(11.5).color(TEXT_DIM));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(scan::human(item.size)).size(13.0).color(TEXT_DIM));
                            });
                        });
                    });
                }
            }
        });
}

fn paint_background(p: &egui::Painter, rect: Rect, accent: Color32) {
    let top = lerp_color(BASE_TOP, accent, 0.22);
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), lerp_color(BASE_TOP, accent, 0.08));
    mesh.colored_vertex(rect.right_bottom(), BASE_BOTTOM);
    mesh.colored_vertex(rect.left_bottom(), lerp_color(BASE_BOTTOM, accent, 0.06));
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(Shape::mesh(mesh));
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn arc(center: Pos2, r: f32, start: f32, sweep: f32) -> Vec<Pos2> {
    let n = 48;
    (0..=n).map(|i| {
        let a = start + sweep * i as f32 / n as f32;
        center + Vec2::new(a.cos(), a.sin()) * r
    }).collect()
}

/// The big glowing disc drawn on intro and progress screens.
fn hero(p: &egui::Painter, c: Pos2, r: f32, accent: Color32, t: f64, spinning: bool) {
    for i in (1..=6).rev() {
        p.circle_filled(c, r * (1.0 + i as f32 * 0.09), accent.gamma_multiply(0.035 * (7 - i) as f32));
    }
    p.circle_filled(c, r, lerp_color(accent, Color32::BLACK, 0.35));
    p.circle_filled(c + Vec2::new(-r * 0.06, -r * 0.06), r * 0.92, accent);
    p.circle_filled(c + Vec2::new(-r * 0.22, -r * 0.26), r * 0.5, Color32::from_white_alpha(38));
    p.circle_filled(c, r * 0.38, Color32::from_white_alpha(225));
    p.circle_filled(c, r * 0.2, lerp_color(accent, Color32::WHITE, 0.25));
    if spinning {
        let a = (t * 2.4) as f32;
        p.add(Shape::line(arc(c, r * 1.18, a, 1.6), Stroke::new(5.0, Color32::WHITE)));
        p.add(Shape::line(arc(c, r * 1.18, a + 1.6, 4.68), Stroke::new(5.0, Color32::from_white_alpha(30))));
    }
}

/// The large round action button centred at the bottom of the screen.
fn round_button(ui: &mut egui::Ui, area: Rect, label: &str, accent: Color32, enabled: bool) -> egui::Response {
    let center = Pos2::new(area.center().x, area.bottom() - 58.0);
    let rect = Rect::from_center_size(center, Vec2::splat(96.0));
    let resp = ui.interact(rect, egui::Id::unique(("round_button", label.lines().next().unwrap_or(""))), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let hover = enabled && resp.hovered();
    p.circle_filled(center, 52.0, Color32::from_white_alpha(if hover { 60 } else { 36 }));
    let fill = if enabled { lerp_color(accent, Color32::WHITE, if hover { 0.2 } else { 0.08 }) } else { Color32::from_white_alpha(30) };
    p.circle_filled(center, 44.0, fill);
    p.circle_filled(center + Vec2::new(0.0, -14.0), 30.0, Color32::from_white_alpha(if enabled { 26 } else { 0 }));
    let mut lines = label.lines();
    let first = lines.next().unwrap_or("");
    let color = if enabled { Color32::WHITE } else { TEXT_DIM };
    match lines.next() {
        Some(second) => {
            p.text(center + Vec2::new(0.0, -8.0), Align2::CENTER_CENTER, first, FontId::proportional(18.0), color);
            p.text(center + Vec2::new(0.0, 13.0), Align2::CENTER_CENTER, second, FontId::proportional(11.5), color);
        }
        None => {
            p.text(center, Align2::CENTER_CENTER, first, FontId::proportional(19.0), color);
        }
    }
    if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }
}

/// A small coloured tile with a simple white symbol for each module.
fn module_icon(p: &egui::Painter, r: Rect, m: Module) {
    let accent = m.accent();
    let s = r.width();
    p.rect_filled(r, s * 0.28, lerp_color(accent, Color32::BLACK, 0.15));
    p.rect_filled(r.shrink(s * 0.04).translate(Vec2::new(0.0, -s * 0.03)), s * 0.26, accent);
    let c = r.center();
    let w = Color32::WHITE;
    let st = Stroke::new((s * 0.08).max(1.5), w);
    match m {
        Module::QuickClean => {
            let screen = Rect::from_center_size(c + Vec2::new(0.0, -s * 0.06), Vec2::new(s * 0.56, s * 0.38));
            p.rect_stroke(screen, s * 0.06, st, egui::StrokeKind::Middle);
            p.line_segment([c + Vec2::new(0.0, s * 0.13), c + Vec2::new(0.0, s * 0.24)], st);
            p.line_segment([c + Vec2::new(-s * 0.14, s * 0.25), c + Vec2::new(s * 0.14, s * 0.25)], st);
        }
        Module::Cleanup => {
            p.circle_stroke(c, s * 0.26, st);
            p.circle_filled(c + Vec2::new(0.0, -s * 0.09), s * 0.06, w);
            p.circle_filled(c + Vec2::new(0.0, s * 0.09), s * 0.06, w);
        }
        Module::LargeFiles => {
            for (dx, dy) in [(-0.1, -0.1), (0.1, 0.1)] {
                let rr = Rect::from_center_size(c + Vec2::new(s * dx, s * dy), Vec2::splat(s * 0.34));
                p.rect_stroke(rr, s * 0.06, st, egui::StrokeKind::Middle);
            }
        }
        Module::Startup => {
            p.add(Shape::line(arc(c + Vec2::new(0.0, s * 0.08), s * 0.26, std::f32::consts::PI, std::f32::consts::PI), st));
            p.line_segment([c + Vec2::new(0.0, s * 0.08), c + Vec2::new(s * 0.14, -s * 0.1)], st);
        }
        Module::Apps => {
            for dx in [-0.12, 0.12] {
                for dy in [-0.12, 0.12] {
                    p.circle_filled(c + Vec2::new(s * dx, s * dy), s * 0.08, w);
                }
            }
        }
    }
}
