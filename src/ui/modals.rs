//! Custom modal dialogs.

use super::app::{App, Modal, Target};
use super::theme::{lerp_color, with_alpha, Theme};
use super::widgets::{self, bold, cr, display, font, BtnStyle, Icon};
use crate::delete::Mode;
use crate::i18n::{tr, tr_phase, tr_reason, trf};
use crate::safety::Verdict;
use crate::sound::Sfx;
use crate::tree::fmt_size;
use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use std::f32::consts::TAU;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

thread_local! {
    /// Rects registered inside modal closures (which can't borrow `App`).
    static MARKS: std::cell::RefCell<Vec<(String, Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) fn mark(name: impl Into<String>, rect: Rect) {
    MARKS.with(|m| m.borrow_mut().push((name.into(), rect)));
}

/// Draws backdrop + card; returns whether the backdrop was clicked.
pub(super) fn modal_frame(ctx: &egui::Context, opened: Instant, size: Vec2, theme: &Theme, add: impl FnOnce(&mut Ui, Rect)) -> bool {
    let screen = ctx.content_rect();
    let t = (opened.elapsed().as_secs_f32() / 0.18).min(1.0);
    let e = 1.0 - (1.0 - t).powi(3);
    let mut backdrop_clicked = false;
    egui::Area::new(Id::new("modal")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let resp = ui.allocate_rect(screen, Sense::click());
        ui.painter().rect_filled(screen, cr(0.0), with_alpha(Color32::from_rgb(8, 5, 14), 0.55 * e));
        let size = Vec2::new(size.x.min(screen.width() - 32.0), size.y.min(screen.height() - 32.0));
        let card = Rect::from_center_size(screen.center() + Vec2::new(0.0, (1.0 - e) * 8.0), size);
        let p = ui.painter();
        widgets::shadow(p, card, 14.0, 1.3 * e, theme);
        p.rect_filled(card, cr(14.0), with_alpha(lerp_color(theme.surface, theme.bg_top, 0.3), e));
        p.rect_stroke(card, cr(14.0), Stroke::new(1.0, with_alpha(theme.stroke, e)), egui::StrokeKind::Inside);
        // gentle accent glow at the top
        let p2 = p.with_clip_rect(card);
        let _ = &p2;
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                backdrop_clicked = !card.contains(pos);
            }
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(card), |ui| add(ui, card));
    });
    backdrop_clicked
}

pub(super) fn title(ui: &Ui, card: Rect, text: &str, sub: Option<&str>, theme: &Theme) {
    let p = ui.painter();
    // the title stops at the close button; the line under it may pass it
    let text = widgets::truncate(p, text, &display(19.0), card.width() - 28.0 - 52.0);
    p.text(card.left_top() + Vec2::new(28.0, 26.0), Align2::LEFT_TOP, text, display(19.0), theme.text);
    if let Some(s) = sub {
        let s = widgets::truncate(p, s, &font(12.5), card.width() - 56.0);
        p.text(card.left_top() + Vec2::new(28.0, 58.0), Align2::LEFT_TOP, s, font(12.5), theme.text_dim);
    }
}

pub(super) fn close_button(ui: &mut Ui, card: Rect, theme: &Theme) -> bool {
    let r = Rect::from_center_size(Pos2::new(card.right() - 30.0, card.top() + 32.0), Vec2::splat(30.0));
    mark("modal-close", r);
    widgets::icon_button(ui, r, Id::new("modal-close"), Icon::Close, theme, true).clicked()
}

pub(super) fn wrapped(ui: &Ui, pos: Pos2, width: f32, text: &str, f: egui::FontId, color: Color32) -> f32 {
    let g = ui.painter().layout(text.to_string(), f, color, width);
    let h = g.size().y;
    ui.painter().galley(pos, g, color);
    h
}

/// The thin scrollbar at a card's right edge for `body`, once `content_h` is
/// taller than it; dragging the thumb moves `scroll`.
pub(super) fn scrollbar(ui: &mut Ui, card: Rect, body: Rect, content_h: f32, scroll: &mut f32, id: &str, theme: &Theme) {
    let max_scroll = (content_h - body.height()).max(0.0);
    if max_scroll <= 0.0 {
        return;
    }
    let track = Rect::from_min_max(Pos2::new(card.right() - 11.0, body.top() + 4.0), Pos2::new(card.right() - 6.0, body.bottom() - 4.0));
    let thumb_h = (track.height() * body.height() / content_h).max(28.0);
    let t = *scroll / max_scroll;
    let thumb = Rect::from_min_size(Pos2::new(track.left(), track.top() + (track.height() - thumb_h) * t), Vec2::new(track.width(), thumb_h));
    let resp = ui.interact(thumb.expand2(Vec2::new(4.0, 0.0)), Id::new(id), Sense::drag());
    if resp.dragged() {
        *scroll = (*scroll + resp.drag_delta().y * max_scroll / (track.height() - thumb_h).max(1.0)).clamp(0.0, max_scroll);
    }
    let h = ui.ctx().animate_bool_with_time(Id::new((id, "hover")), resp.hovered() || resp.dragged(), 0.12);
    let p = ui.painter();
    p.rect_filled(track, widgets::cr(3.0), with_alpha(theme.stroke, 0.35));
    p.rect_filled(thumb, widgets::cr(3.0), lerp_color(with_alpha(theme.text_faint, 0.8), theme.text_dim, h));
}

/// The licenses of the fonts and crates built in (scripts/third-party-licenses.py).
const THIRD_PARTY: &str = include_str!("../../THIRD-PARTY-LICENSES.txt");

/// THIRD_PARTY cut into lines of at most `cols` characters, at spaces where
/// possible. Kept until the width changes: the text is long.
fn license_lines(cols: usize) -> Arc<Vec<&'static str>> {
    static CACHE: Mutex<Option<(usize, Arc<Vec<&'static str>>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap();
    if let Some((_, lines)) = cache.as_ref().filter(|(c, _)| *c == cols) {
        return lines.clone();
    }
    let lines = Arc::new(wrap_lines(THIRD_PARTY, cols.max(20)));
    *cache = Some((cols, lines.clone()));
    lines
}

fn wrap_lines(text: &str, cols: usize) -> Vec<&str> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line.trim_end();
        while let Some((cut, _)) = rest.char_indices().nth(cols) {
            // a break after the indent, else mid-word
            let indent = rest.len() - rest.trim_start().len();
            let at = match rest[..cut].rfind(' ') {
                Some(s) if s > indent => s,
                _ => cut,
            };
            out.push(rest[..at].trim_end());
            rest = rest[at..].trim_start();
        }
        out.push(rest);
    }
    out
}

impl App {
    pub fn modal_ui(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.modal.take() else { return };
        MARKS.with(|m| m.borrow_mut().clear());
        let keep = match modal {
            Modal::Settings => self.settings_modal(ctx),
            Modal::Ssh { host, path } => self.ssh_modal(ctx, host, path),
            Modal::Rclone { path, confirm_remove } => self.cloud_modal(ctx, path, confirm_remove),
            Modal::CloudAccount(f) => self.account_modal(ctx, f),
            Modal::ConfirmDelete { session, items, mode, backup_folder, backup_remote, ack, secure } => {
                self.confirm_delete_modal(ctx, session, items, mode, backup_folder, backup_remote, ack, secure)
            }
            Modal::Deleting { session, finished_at } => self.deleting_modal(ctx, session, finished_at),
            Modal::Error { title: t, message } => self.error_modal(ctx, t, message),
            Modal::SshAuth { host, path, secret, retry } => self.ssh_auth_modal(ctx, host, path, secret, retry),
            Modal::Update { scroll, content_h } => self.update_modal(ctx, scroll, content_h),
            Modal::DupesConfirm { ack, permanent } => self.dupes_confirm_modal(ctx, ack, permanent),
            Modal::DupesRemoving { finished_at } => self.dupes_removing_modal(ctx, finished_at),
            Modal::Preview => self.preview_modal(ctx),
            Modal::Folder(f) => self.folder_modal(ctx, f),
            Modal::Smb(f) => self.smb_modal(ctx, f),
            Modal::Licenses { scroll } => self.licenses_modal(ctx, scroll),
            #[cfg(target_os = "macos")]
            Modal::FullDiskAccess { target, checked } => self.full_disk_access_modal(ctx, target, checked),
        };
        // a modal may have opened another one
        if self.modal.is_none() {
            self.modal = keep;
        }
        for (name, rect) in MARKS.with(|m| std::mem::take(&mut *m.borrow_mut())) {
            self.mark(name, rect);
        }
    }

    fn ssh_auth_modal(&mut self, ctx: &egui::Context, host: String, path: String, mut secret: String, retry: bool) -> Option<Modal> {
        let theme = self.theme.clone();
        let mut close = false;
        let mut go = false;
        let install_id = Id::new("auth-install-key-on");
        #[cfg_attr(not(target_os = "android"), allow(unused_mut))]
        let mut install_key = ctx.data(|d| d.get_temp::<bool>(install_id)).unwrap_or(false);
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(500.0, 290.0), &theme, |ui, card| {
            title(ui, card, tr("Authentication needed"), Some(&trf("{host} needs your SSH key passphrase or password.", &[("host", &host)])), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            let mut y = card.top() + 96.0;
            ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("PASSPHRASE OR PASSWORD"), bold(11.0), theme.text_faint);
            y += 18.0;
            let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 38.0));
            let id = Id::new("ssh-secret");
            {
                let p = ui.painter();
                p.rect_filled(r, cr(6.0), with_alpha(theme.bg_bottom, 0.9));
                p.rect_stroke(r, cr(6.0), Stroke::new(1.0, if retry { theme.danger } else { theme.accent }), egui::StrokeKind::Inside);
            }
            let edit = egui::TextEdit::singleline(&mut secret)
                .id(id)
                .password(true)
                .frame(egui::Frame::NONE)
                .font(font(14.0))
                .text_color(theme.text)
                .desired_width(w - 24.0)
                .vertical_align(egui::Align::Center);
            let resp = ui.put(r.shrink2(Vec2::new(12.0, 0.0)), edit);
            if !resp.has_focus() && secret.is_empty() {
                resp.request_focus();
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            y += 48.0;
            let note = if retry { tr("That didn't work, please try again.") } else { tr("Kept in memory for this session only, never saved to disk.") };
            ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, note, font(12.0), if retry { theme.danger } else { theme.text_faint });
            // Android: after a password sign-in, the phone's own key can be
            // added to the server, so the next scan needs no password
            #[cfg(target_os = "android")]
            {
                let r = Rect::from_min_size(Pos2::new(x0, y + 26.0), Vec2::new(w, 22.0));
                widgets::checkbox(ui, r, Id::new("auth-install-key"), &mut install_key, &trf("Add this phone's key to {host}", &[("host", &host)]), &theme);
            }
            let b = Rect::from_min_size(Pos2::new(card.right() - 150.0, card.bottom() - 60.0), Vec2::new(122.0, 36.0));
            go |= widgets::button_ex(ui, b, Id::new("auth-go"), tr("Connect"), Some(Icon::Bolt), BtnStyle::Primary, &theme, !secret.is_empty()).clicked();
            let c = Rect::from_min_size(Pos2::new(card.right() - 260.0, card.bottom() - 60.0), Vec2::new(100.0, 36.0));
            close |= widgets::button(ui, c, Id::new("auth-cancel"), tr("Cancel"), None, BtnStyle::Ghost, &theme).clicked();
        });
        ctx.data_mut(|d| d.insert_temp(install_id, install_key));
        if go && !secret.is_empty() {
            if install_key {
                crate::scan::remote::install_key_on(&host);
            }
            crate::scan::remote::set_secret(&host, secret);
            self.modal = None;
            self.start_session(Target::Ssh { host, path });
            return None;
        }
        if close || bd {
            self.ssh_tried.remove(&host);
            None
        } else {
            Some(Modal::SshAuth { host, path, secret, retry })
        }
    }

    /// A newer version: what is new in it, and update or restart now, or later.
    fn update_modal(&mut self, ctx: &egui::Context, mut scroll: f32, mut content_h: f32) -> Option<Modal> {
        use crate::update::{Note, State as UpState};
        let theme = self.theme.clone();
        let state = self.updater.state();
        let release = self.updater.latest.lock().unwrap().clone()?;
        let (action, sub, enabled) = match &state {
            UpState::Ready(_) if self.update_restart => {
                crate::update::restart();
                return None;
            }
            UpState::Ready(v) => (tr("Restart now").to_string(), Some(trf("{version} is ready — restart to update", &[("version", v)])), true),
            UpState::Available(_) => (tr("Update now").to_string(), None, true),
            UpState::Downloading => {
                let d = self.updater.downloaded.load(Ordering::Relaxed);
                let total = self.updater.total.load(Ordering::Relaxed).max(1);
                (trf("Downloading {percent}%", &[("percent", &(d * 100 / total))]), Some(tr("Downloading update…").to_string()), false)
            }
            // the update failed or went away: the ribbon and Settings say so
            _ => return None,
        };
        let lines = crate::update::notes(&release.notes);
        let head = if sub.is_some() { 92.0 } else { 70.0 };
        let (mut later, mut go) = (false, false);
        let size = Vec2::new(560.0, (head + content_h + 78.0).clamp(230.0, 640.0));
        let bd = modal_frame(ctx, self.modal_opened, size, &theme, |ui, card| {
            title(ui, card, &trf("Version {version} is available", &[("version", &release.version)]), sub.as_deref(), &theme);
            let (x0, w) = (card.left() + 28.0, card.width() - 56.0);
            // Scrollable middle: title and buttons stay put.
            let body = Rect::from_min_max(Pos2::new(card.left(), card.top() + head), Pos2::new(card.right(), card.bottom() - 70.0));
            if ui.rect_contains_pointer(body) {
                scroll -= super::app::scroll_delta(ui);
            }
            scroll = scroll.clamp(0.0, (content_h - body.height()).max(0.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
                ui.set_clip_rect(body.intersect(ui.clip_rect()));
                let top = body.top() + 4.0 - scroll;
                let mut y = top;
                let p = ui.painter().clone();
                p.text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("WHAT'S NEW"), bold(11.0), theme.text_faint);
                y += 24.0;
                for line in &lines {
                    match line {
                        Note::Heading(h) => {
                            y += 6.0;
                            y += wrapped(ui, Pos2::new(x0, y), w, h, bold(13.5), theme.text) + 8.0;
                        }
                        Note::Text(t) => y += wrapped(ui, Pos2::new(x0, y), w, t, font(13.0), theme.text_dim) + 8.0,
                        Note::Bullet(lead, rest) => {
                            p.circle_filled(Pos2::new(x0 + 5.0, y + 8.5), 2.2, theme.text_faint);
                            let mut job = egui::text::LayoutJob::default();
                            job.wrap.max_width = w - 18.0;
                            if !lead.is_empty() {
                                job.append(lead, 0.0, egui::TextFormat { font_id: bold(13.0), color: theme.text, ..Default::default() });
                            }
                            let rest = if lead.is_empty() { rest.clone() } else { format!(" {rest}") };
                            job.append(&rest, 0.0, egui::TextFormat { font_id: font(13.0), color: theme.text_dim, ..Default::default() });
                            let g = p.layout_job(job);
                            y += g.size().y + 8.0;
                            p.galley(Pos2::new(x0 + 18.0, y - g.size().y - 8.0), g, theme.text_dim);
                        }
                    }
                }
                content_h = y - top + 8.0;
            });
            // scrollbar, when the notes are longer than the window
            scrollbar(ui, card, body, content_h, &mut scroll, "update-scroll", &theme);
            let p = ui.painter();
            p.line_segment([Pos2::new(x0, body.bottom() + 4.0), Pos2::new(x0 + w, body.bottom() + 4.0)], Stroke::new(1.0, with_alpha(theme.stroke, 0.7)));
            let width = |label: &str| p.layout_no_wrap(label.to_string(), bold(13.0), theme.text).size().x + 40.0;
            let (wa, wl) = (width(&action).max(120.0), width(tr("Later")).max(90.0));
            let ra = Rect::from_min_size(Pos2::new(card.right() - 28.0 - wa, card.bottom() - 54.0), Vec2::new(wa, 36.0));
            let rl = Rect::from_min_size(Pos2::new(ra.left() - 10.0 - wl, ra.top()), Vec2::new(wl, 36.0));
            mark("update-later", rl);
            mark("update-go", ra);
            later = widgets::button(ui, rl, Id::new("update-later"), tr("Later"), None, BtnStyle::Subtle, &theme).clicked();
            go = widgets::button_ex(ui, ra, Id::new("update-go"), &action, None, BtnStyle::Primary, &theme, enabled).clicked();
        });
        if go {
            match state {
                UpState::Ready(_) => crate::update::restart(),
                UpState::Available(r) => {
                    self.update_restart = true;
                    self.updater.install(r, ctx.clone());
                }
                _ => {}
            }
        }
        if later || bd {
            // the ribbon stays; an update already started goes on in the background
            self.update_restart = false;
            return None;
        }
        Some(Modal::Update { scroll, content_h })
    }

    /// macOS: how to give Full Disk Access, so the scan doesn't stop at a
    /// permission prompt for every protected folder. "Scan without it" goes
    /// on as before, prompts included.
    #[cfg(target_os = "macos")]
    fn full_disk_access_modal(&mut self, ctx: &egui::Context, target: Target, mut checked: Instant) -> Option<Modal> {
        let theme = self.theme.clone();
        // turning it on can take effect without a relaunch: keep checking
        if checked.elapsed() > std::time::Duration::from_secs(1) {
            checked = Instant::now();
            if super::macos::has_full_disk_access() {
                self.toasts.push(tr("Full Disk Access is on").into(), theme.accent);
                self.begin_session(target);
                return None;
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        let (mut open, mut skip, mut close) = (false, false, false);
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(580.0, 430.0), &theme, |ui, card| {
            title(ui, card, tr("Give SquirrelDisk Full Disk Access"), None, &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            let mut y = card.top() + 70.0;
            let intro = tr("Without it, macOS asks again for each protected folder the scan reaches, like Desktop, Documents, Downloads or other apps' data. With it, SquirrelDisk sees the whole disk in one go.");
            y += wrapped(ui, Pos2::new(x0, y), w, intro, font(13.0), theme.text_dim) + 20.0;
            let steps = [
                tr("Click Open System Settings below."),
                tr("In the Full Disk Access list, turn on SquirrelDisk. If it isn't there, click + and choose it from Applications."),
                tr("If macOS asks, choose Quit & Reopen, then start the scan again."),
            ];
            for (k, step) in steps.iter().enumerate() {
                let c = Pos2::new(x0 + 11.0, y + 10.0);
                ui.painter().circle_filled(c, 11.0, theme.accent);
                ui.painter().text(c, Align2::CENTER_CENTER, (k + 1).to_string(), bold(12.0), Color32::WHITE);
                y += wrapped(ui, Pos2::new(x0 + 34.0, y + 1.0), w - 34.0, step, font(13.0), theme.text).max(22.0) + 14.0;
            }
            let note = tr("This reminder shows before every scan until Full Disk Access is on.");
            wrapped(ui, Pos2::new(x0, y + 4.0), w, note, font(12.0), theme.text_faint);
            let p = ui.painter();
            let label_w = |s: &str| p.layout_no_wrap(s.to_string(), bold(13.0), theme.text).size().x + 52.0;
            let ow = label_w(tr("Open System Settings")).clamp(170.0, w * 0.6);
            let sw = label_w(tr("Scan without it")).clamp(130.0, w - ow - 12.0);
            let b = Rect::from_min_size(Pos2::new(card.right() - 28.0 - ow, card.bottom() - 60.0), Vec2::new(ow, 36.0));
            open = widgets::button(ui, b, Id::new("fda-open"), tr("Open System Settings"), Some(Icon::Gear), BtnStyle::Primary, &theme).clicked();
            let s = Rect::from_min_size(Pos2::new(b.left() - 12.0 - sw, card.bottom() - 60.0), Vec2::new(sw, 36.0));
            skip = widgets::button(ui, s, Id::new("fda-skip"), tr("Scan without it"), None, BtnStyle::Ghost, &theme).clicked();
        });
        if open {
            super::macos::open_full_disk_access_settings();
        }
        if skip {
            self.begin_session(target);
            return None;
        }
        if close || bd {
            None
        } else {
            Some(Modal::FullDiskAccess { target, checked })
        }
    }

    fn error_modal(&mut self, ctx: &egui::Context, t: String, message: String) -> Option<Modal> {
        let theme = self.theme.clone();
        let mut close = false;
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(460.0, 220.0), &theme, |ui, card| {
            title(ui, card, &t, None, &theme);
            wrapped(ui, card.left_top() + Vec2::new(28.0, 66.0), card.width() - 56.0, &message, font(13.0), theme.text_dim);
            let b = Rect::from_min_size(Pos2::new(card.right() - 128.0, card.bottom() - 60.0), Vec2::new(100.0, 36.0));
            close = widgets::button(ui, b, Id::new("err-ok"), tr("OK"), None, BtnStyle::Primary, &theme).clicked();
        });
        if close || bd { None } else { Some(Modal::Error { title: t, message }) }
    }

    /// The fonts' and crates' licenses; closing it goes back to Settings.
    fn licenses_modal(&mut self, ctx: &egui::Context, mut scroll: f32) -> Option<Modal> {
        let theme = self.theme.clone();
        let mut close = false;
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(680.0, 760.0), &theme, |ui, card| {
            title(ui, card, tr("Open-source licenses"), Some(tr("The fonts and libraries built into SquirrelDisk, and their licenses.")), &theme);
            close = close_button(ui, card, &theme);
            let (x0, w) = (card.left() + 28.0, card.width() - 56.0);
            let body = Rect::from_min_max(Pos2::new(card.left(), card.top() + 92.0), Pos2::new(card.right(), card.bottom() - 16.0));
            let f = egui::FontId::monospace(11.5);
            let glyph = ui.painter().layout_no_wrap("0".into(), f.clone(), theme.text).size();
            let lines = license_lines((w / glyph.x).floor() as usize);
            let line_h = glyph.y + 2.0;
            let content_h = lines.len() as f32 * line_h + 8.0;
            if ui.rect_contains_pointer(body) {
                scroll -= super::app::scroll_delta(ui);
            }
            scroll = scroll.clamp(0.0, (content_h - body.height()).max(0.0));
            // only the lines in view: the text is thousands of lines long
            let p = ui.painter().with_clip_rect(body.intersect(ui.clip_rect()));
            let first = (scroll / line_h) as usize;
            let shown = (body.height() / line_h) as usize + 2;
            for (k, line) in lines.iter().enumerate().skip(first).take(shown) {
                let y = body.top() + 4.0 + k as f32 * line_h - scroll;
                p.text(Pos2::new(x0, y), Align2::LEFT_TOP, *line, f.clone(), theme.text_dim);
            }
            scrollbar(ui, card, body, content_h, &mut scroll, "licenses-scroll", &theme);
        });
        if close || bd {
            self.open_modal(Modal::Settings);
            return None;
        }
        Some(Modal::Licenses { scroll })
    }

    fn preview_modal(&mut self, ctx: &egui::Context) -> Option<Modal> {
        use super::preview::{Kind, Shown};
        let mut pv = self.preview.take()?;
        pv.poll(ctx);
        let theme = self.theme.clone();
        let (mut close, mut open) = (false, false);
        let name = std::path::Path::new(&pv.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| pv.path.clone());
        let size = std::fs::metadata(&pv.path).map(|m| fmt_size(m.len())).unwrap_or_default();
        let what = match pv.kind {
            Kind::Image => tr("Picture"),
            Kind::Video => tr("Video, one frame"),
            Kind::Text => tr("Text"),
        };
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(980.0, 780.0), &theme, |ui, card| {
            title(ui, card, &name, Some(&format!("{what} · {size}")), &theme);
            close = close_button(ui, card, &theme);
            let body = Rect::from_min_max(Pos2::new(card.left() + 20.0, card.top() + 86.0), Pos2::new(card.right() - 20.0, card.bottom() - 66.0));
            let p = ui.painter().with_clip_rect(body.intersect(ui.clip_rect()));
            p.rect_filled(body, cr(10.0), with_alpha(theme.bg_bottom, 0.8));
            match &pv.shown {
                Shown::Loading => {
                    p.text(body.center(), Align2::CENTER_CENTER, tr("Loading…"), font(13.0), theme.text_faint);
                }
                Shown::Failed(e) => {
                    p.text(body.center(), Align2::CENTER_CENTER, e, font(13.0), theme.text_dim);
                }
                Shown::Image(tex) => {
                    // the picture's own shape, as big as fits but never blown up
                    let [w, h] = tex.size().map(|x| x as f32 / ui.ctx().pixels_per_point());
                    let k = (body.width() / w).min(body.height() / h).min(1.0);
                    let r = Rect::from_center_size(body.center(), Vec2::new(w * k, h * k));
                    p.image(tex.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    if pv.kind == Kind::Video {
                        let c = r.center();
                        p.circle_filled(c, 26.0, with_alpha(Color32::BLACK, 0.45));
                        p.circle_stroke(c, 26.0, Stroke::new(1.5, with_alpha(Color32::WHITE, 0.8)));
                        widgets::draw_icon(&p, Icon::Play, Rect::from_center_size(c + Vec2::new(2.0, 0.0), Vec2::splat(20.0)), Color32::WHITE);
                    }
                }
                Shown::Text(t) => {
                    let g = p.layout(t.clone(), egui::FontId::monospace(12.5), theme.text, body.width() - 32.0);
                    let max_scroll = (g.size().y + 32.0 - body.height()).max(0.0);
                    if ui.rect_contains_pointer(body) {
                        pv.scroll -= super::app::scroll_delta(ui);
                    }
                    pv.scroll = pv.scroll.clamp(0.0, max_scroll);
                    p.galley(body.left_top() + Vec2::new(16.0, 16.0 - pv.scroll), g, theme.text);
                }
            }
            let b = Rect::from_min_size(Pos2::new(card.right() - 150.0, card.bottom() - 54.0), Vec2::new(122.0, 36.0));
            open = widgets::button(ui, b, Id::new("preview-open"), tr("Open"), Some(Icon::LinkOut), BtnStyle::Primary, &theme).clicked();
            let c = Rect::from_min_size(Pos2::new(card.right() - 260.0, card.bottom() - 54.0), Vec2::new(100.0, 36.0));
            close |= widgets::button(ui, c, Id::new("preview-close"), tr("Close"), None, BtnStyle::Ghost, &theme).clicked();
        });
        if open {
            super::app::os_open(&pv.path, false);
        }
        if close || bd {
            return None;
        }
        self.preview = Some(pv);
        Some(Modal::Preview)
    }

    fn settings_modal(&mut self, ctx: &egui::Context) -> Option<Modal> {
        let theme = self.theme.clone();
        let themes = self.themes.clone();
        let mut close = false;
        let mut new_theme: Option<String> = None;
        let mut s = self.settings.clone();
        let gl_error = self.gl_error.clone();
        let mut picker = self.lang_picker;
        let mut lang_btn = Rect::NOTHING;
        let mut new_lang: Option<String> = None;
        let mut scroll = self.settings_scroll;
        let mut content_h = self.settings_content_h;
        let mut open_licenses = false;
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(620.0, 760.0), &theme, |ui, card| {
            title(ui, card, tr("Settings"), Some(tr("Appearance, sounds and behaviour.")), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            // Scrollable middle: title and footer stay put.
            let body = Rect::from_min_max(Pos2::new(card.left(), card.top() + 88.0), Pos2::new(card.right(), card.bottom() - 66.0));
            let max_scroll = (content_h - body.height()).max(0.0);
            if ui.rect_contains_pointer(body) {
                scroll -= super::app::scroll_delta(ui);
            }
            scroll = scroll.clamp(0.0, max_scroll);
            let mut end_y = 0.0;
            ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
                ui.set_clip_rect(body.intersect(ui.clip_rect()));
                let top = body.top() + 8.0 - scroll;
                let mut y = top;
                ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("THEME"), bold(11.0), theme.text_faint);
                y += 20.0;
                // narrow (a phone, a small panel): two theme columns, and
                // each control goes below its label instead of beside it
                let narrow = w < 430.0;
                let cols = if narrow { 2 } else { 4 };
                let gap = 10.0;
                // (top left of a row's control, its width, the room for the label, the row's height)
                let ctl = |y: f32, cw: f32| {
                    if narrow {
                        (Pos2::new(x0, y + 44.0), cw.min(w), w, 86.0)
                    } else {
                        (Pos2::new(x0 + w - cw, y), cw, w - cw - 12.0, 50.0)
                    }
                };
                let tw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
                let th = 76.0;
                for (k, t) in themes.iter().enumerate() {
                    let r = Rect::from_min_size(Pos2::new(x0 + (k % cols) as f32 * (tw + gap), y + (k / cols) as f32 * (th + gap)), Vec2::new(tw, th));
                    mark(format!("theme:{}", t.name), r);
                    if theme_swatch(ui, r, t, t.name == theme.name, self.time).clicked() {
                        new_theme = Some(t.name.to_string());
                    }
                }
                y += themes.len().div_ceil(cols) as f32 * (th + gap) + 12.0;

                // language
                let (at, cw, room, row_h) = ctl(y, 220.0);
                {
                    let p = ui.painter();
                    p.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, tr("Language"), bold(13.5), theme.text);
                    let sub = widgets::truncate(p, tr("Automatic follows your system language"), &font(11.5), room);
                    p.text(Pos2::new(x0, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                }
                let current = if s.language == "auto" {
                    trf("Automatic ({language})", &[("language", &crate::i18n::lang(crate::i18n::current()).native)])
                } else {
                    crate::i18n::lang(&s.language).native.to_string()
                };
                let lb = Rect::from_min_size(at + Vec2::new(0.0, 6.0), Vec2::new(cw, 32.0));
                lang_btn = lb;
                if widgets::select(ui, lb, Id::new("lang-btn"), &current, picker, &theme).clicked() {
                    picker = !picker;
                }
                y += row_h;

                // chart style: sunburst or treemap
                let (at, _, room, row_h) = ctl(y, 220.0);
                {
                    let p = ui.painter();
                    p.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, tr("Chart style"), bold(13.5), theme.text);
                    let sub = widgets::truncate(p, tr("Rings (sunburst) or nested boxes (treemap)"), &font(11.5), room);
                    p.text(Pos2::new(x0, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                }
                for (k, (value, label)) in [("sunburst", tr("Sunburst")), ("treemap", tr("Treemap"))].into_iter().enumerate() {
                    let r = Rect::from_min_size(at + Vec2::new(k as f32 * 112.0, 6.0), Vec2::new(108.0, 32.0));
                    let style = if s.chart_style == value { BtnStyle::Primary } else { BtnStyle::Subtle };
                    if widgets::button(ui, r, Id::new(("chart-style", k)), label, None, style, &theme).clicked() {
                        s.chart_style = value.to_string();
                    }
                }
                y += row_h;

                // interface size: Ctrl +/− on a keyboard, these on a touch screen
                let (at, _, room, row_h) = ctl(y, 128.0);
                {
                    let p = ui.painter();
                    p.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, tr("Interface size"), bold(13.5), theme.text);
                    let sub = widgets::truncate(p, tr("Bigger text and buttons, for touch screens and small displays"), &font(11.5), room);
                    p.text(Pos2::new(x0, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                    let scale = if s.ui_scale.is_finite() { s.ui_scale.clamp(0.5, 2.0) } else { 1.0 };
                    let pct = format!("{}%", (scale * 100.0).round());
                    p.text(at + Vec2::new(64.0, 22.0), Align2::CENTER_CENTER, pct, bold(13.0), theme.text);
                }
                let minus = Rect::from_min_size(at + Vec2::new(0.0, 6.0), Vec2::new(36.0, 32.0));
                let plus = Rect::from_min_size(at + Vec2::new(92.0, 6.0), Vec2::new(36.0, 32.0));
                if widgets::button(ui, minus, Id::new("ui-scale-minus"), "\u{2212}", None, BtnStyle::Subtle, &theme).clicked() {
                    s.ui_scale = super::app::stepped_scale(s.ui_scale, -0.1);
                }
                if widgets::button(ui, plus, Id::new("ui-scale-plus"), "+", None, BtnStyle::Subtle, &theme).clicked() {
                    s.ui_scale = super::app::stepped_scale(s.ui_scale, 0.1);
                }
                y += row_h;

                let rows: [(&str, &str, u8); 4] = [
                    (tr("Sound effects"), tr("Plops, crunches and a little fanfare"), 0),
                    (tr("Shader effects"), tr("GPU-rendered, anti-aliased segments (turn off on very old GPUs)"), 1),
                    (tr("Watch for changes"), tr("Update the chart when files change on disk"), 2),
                    (tr("Stripe what can be cleaned"), tr("Caches, logs and leftovers that apps make again"), 7),
                ];
                for (label, sub, k) in rows {
                    let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 44.0));
                    let p = ui.painter();
                    p.text(Pos2::new(r.left(), r.top() + 12.0), Align2::LEFT_CENTER, label, bold(13.5), theme.text);
                    let sub = widgets::truncate(p, sub, &font(11.5), w - 60.0);
                    p.text(Pos2::new(r.left(), r.top() + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                    let tgl = Rect::from_center_size(Pos2::new(r.right() - 22.0, r.center().y), Vec2::new(44.0, 26.0));
                    let v = match k {
                        0 => &mut s.sound,
                        1 => &mut s.shader_fx,
                        2 => &mut s.watch_fs,
                        _ => &mut s.cleanup_stripes,
                    };
                    widgets::toggle(ui, tgl, Id::new(("set-toggle", k)), v, &theme);
                    y += 46.0;
                }
                let p = ui.painter();
                p.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, tr("Chart depth"), bold(13.5), theme.text);
                let sub = trf("{rings} rings — fewer is faster on old machines", &[("rings", &s.rings)]);
                let (at, cw, room, row_h) = ctl(y, 200.0);
                let sub = widgets::truncate(p, &sub, &font(11.5), room);
                p.text(Pos2::new(x0, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                let sr = Rect::from_min_size(at + Vec2::new(0.0, 8.0), Vec2::new(cw, 28.0));
                widgets::stepper(ui, sr, Id::new("rings"), &mut s.rings, 3, 9, &theme);
                y += row_h;

                // system integration: the folder menu and the terminal command
                let folder_menu = if cfg!(target_os = "macos") {
                    tr("Adds “Scan with SquirrelDisk” to Quick Actions when you right-click a folder in Finder")
                } else if cfg!(windows) {
                    tr("Adds “Scan with SquirrelDisk” when you right-click a folder (under “Show more options” on Windows 11)")
                } else {
                    tr("Adds “Scan with SquirrelDisk” to your file manager, or to its “Open with” menu")
                };
                let p = ui.painter();
                p.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, tr("Folder menu"), bold(13.5), theme.text);
                let sub = widgets::truncate(p, folder_menu, &font(11.5), w - 60.0);
                p.text(Pos2::new(x0, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                let tgl = Rect::from_center_size(Pos2::new(x0 + w - 22.0, y + 22.0), Vec2::new(44.0, 26.0));
                widgets::toggle(ui, tgl, Id::new("set-folder-menu"), &mut s.folder_menu, &theme);
                y += 46.0;

                use super::integration::Cli;
                let status = super::integration::cli_status();
                let installing = self.cli_job.is_some();
                let sub = match &status {
                    Cli::Installed(link) if !cfg!(target_os = "linux") || super::integration::cli_on_path(link) => trf("Type {command} in a terminal", &[("command", &"squirreldisk scan <folder>")]),
                    Cli::Installed(link) => trf("Linked at {path}, but that folder isn't on your PATH", &[("path", &link.display())]),
                    Cli::Missing(_) => trf("Scan folders from a terminal, without the window: {command}", &[("command", &"squirreldisk scan <folder>")]),
                    Cli::Taken(link) => trf("{path} already belongs to another program", &[("path", &link.display())]),
                    Cli::Unavailable(why) => why.clone(),
                };
                let p = ui.painter();
                p.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, tr("Command-line tool"), bold(13.5), theme.text);
                let room = if matches!(status, Cli::Missing(_)) { w - 130.0 } else { w };
                let sub = widgets::truncate(p, &sub, &font(11.5), room);
                p.text(Pos2::new(x0, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                if matches!(status, Cli::Missing(_)) {
                    let b = Rect::from_min_size(Pos2::new(x0 + w - 116.0, y + 6.0), Vec2::new(116.0, 32.0));
                    let label = if installing { tr("Installing…") } else { tr("Install") };
                    if widgets::button_ex(ui, b, Id::new("cli-install"), label, None, BtnStyle::Subtle, &theme, !installing).clicked() {
                        let job = Arc::new(Mutex::new(None));
                        let (slot, ctx) = (job.clone(), ui.ctx().clone());
                        std::thread::spawn(move || {
                            *slot.lock().unwrap() = Some(super::integration::install_cli(false));
                            ctx.request_repaint();
                        });
                        self.cli_job = Some(job);
                    }
                }
                y += 50.0;

                // the legal notice the AGPL asks every interactive interface to show
                y += 6.0;
                ui.painter().line_segment([Pos2::new(x0, y), Pos2::new(x0 + w, y)], Stroke::new(1.0, with_alpha(theme.stroke, 0.5)));
                y += 14.0;
                let notice = format!("SquirrelDisk © 2023–{} Adileo Barone. {}", current_year(), tr("Free software under the GNU AGPL 3.0, distributed without warranty. Back up important files before deleting them."));
                y += wrapped(ui, Pos2::new(x0, y), w, &notice, font(11.5), theme.text_faint) + 6.0;
                let link = tr("Read the license");
                let lw = ui.painter().layout_no_wrap(link.to_string(), font(11.5), theme.text).size().x;
                let lr = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(lw, 16.0));
                let lresp = ui.interact(lr, Id::new("license-link"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let lc = if lresp.hovered() { theme.text } else { theme.text_dim };
                ui.painter().text(lr.left_top(), Align2::LEFT_TOP, link, font(11.5), lc);
                ui.painter().line_segment([Pos2::new(lr.left(), lr.bottom()), Pos2::new(lr.right(), lr.bottom())], Stroke::new(1.0, with_alpha(lc, 0.6)));
                if lresp.clicked() {
                    super::app::open_url(&format!("https://{}/blob/main/LICENSE", crate::SOURCE_URL));
                }
                y += 22.0;

                end_y = y - top + 16.0;
            });
            content_h = end_y;
            if max_scroll > 0.0 {
                // soft fades hint that there is more
                let p = ui.painter();
                let bg = lerp_color(theme.surface, theme.bg_top, 0.3);
                if scroll > 1.0 {
                    let r = Rect::from_min_size(body.left_top(), Vec2::new(body.width() - 14.0, 18.0));
                    widgets::vgradient(p, r, bg, with_alpha(bg, 0.0));
                }
                if scroll < max_scroll - 1.0 {
                    let r = Rect::from_min_max(Pos2::new(body.left(), body.bottom() - 18.0), Pos2::new(body.right() - 14.0, body.bottom()));
                    widgets::vgradient(p, r, with_alpha(bg, 0.0), bg);
                }
            }
            scrollbar(ui, card, body, content_h, &mut scroll, "settings-scroll", &theme);
            let y = card.bottom() - 62.0;
            let p = ui.painter();
            p.line_segment([Pos2::new(x0, y), Pos2::new(x0 + w, y)], Stroke::new(1.0, with_alpha(theme.stroke, 0.7)));
            // No-network build: no update checks, so just the version.
            let mut line = format!("SquirrelDisk {} · AGPL-3.0, no warranty", env!("CARGO_PKG_VERSION"));
            if let Some(e) = &gl_error {
                line = format!("{line}  ·  {}", trf("CPU renderer ({reason})", &[("reason", e)]));
            }
            let line = widgets::truncate(p, &line, &font(12.0), w);
            p.text(Pos2::new(x0, y + 18.0), Align2::LEFT_CENTER, line, font(12.0), theme.text_dim);
            // AGPL-3.0 §5: say it's modified, under which license, and where the source is
            let legal = format!("© Adileo Barone · {} · {}", tr("modified by Randy420Marsh"), crate::SOURCE_URL);
            // and, at its end, the bundled fonts' and crates' licenses
            let link = tr("Licenses");
            let lw = p.layout_no_wrap(link.to_string(), bold(11.0), theme.text).size().x;
            let legal = widgets::truncate(p, &legal, &font(11.0), w - lw - 16.0);
            p.text(Pos2::new(x0, y + 38.0), Align2::LEFT_CENTER, legal, font(11.0), theme.text_faint);
            let lr = Rect::from_center_size(Pos2::new(x0 + w - lw / 2.0, y + 38.0), Vec2::new(lw + 12.0, 26.0));
            mark("settings-licenses", lr);
            let resp = ui.interact(lr, Id::new("settings-licenses"), Sense::click());
            let p = ui.painter();
            let h = ui.ctx().animate_bool_with_time(Id::new("settings-licenses"), resp.hovered(), 0.1);
            p.text(Pos2::new(x0 + w, y + 38.0), Align2::RIGHT_CENTER, link, bold(11.0), lerp_color(theme.accent, theme.text, h));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            open_licenses |= resp.clicked();
            if picker {
                // grid of languages drawn over the settings card
                let cols = 3;
                let (cw, ch) = ((w - 16.0) / cols as f32, 30.0);
                let n = crate::i18n::LANGS.len() + 1;
                let rows_n = n.div_ceil(cols);
                let pr = Rect::from_min_size(Pos2::new(x0, card.top() + 90.0), Vec2::new(w, rows_n as f32 * ch + 56.0));
                // a click anywhere else closes the picker
                if ui.input(|i| i.pointer.any_pressed()) {
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        if !pr.contains(pos) && !lang_btn.contains(pos) {
                            picker = false;
                        }
                    }
                }
                let p = ui.painter();
                widgets::shadow(p, pr, 12.0, 1.2, &theme);
                p.rect_filled(pr, widgets::cr(12.0), theme.surface_hi);
                p.rect_stroke(pr, widgets::cr(12.0), Stroke::new(1.0, theme.stroke), egui::StrokeKind::Inside);
                p.text(pr.left_top() + Vec2::new(14.0, 20.0), Align2::LEFT_CENTER, tr("Language"), bold(13.0), theme.text);
                let codes: Vec<(&str, String)> = std::iter::once(("auto", tr("Automatic").to_string()))
                    .chain(crate::i18n::LANGS.iter().map(|l| (l.code, l.native.to_string())))
                    .collect();
                for (k, (code, name)) in codes.iter().enumerate() {
                    let cell = Rect::from_min_size(
                        Pos2::new(pr.left() + 8.0 + (k % cols) as f32 * cw, pr.top() + 40.0 + (k / cols) as f32 * ch),
                        Vec2::new(cw - 4.0, ch - 4.0),
                    );
                    let id = Id::new(("lang", *code));
                    let resp = ui.interact(cell, id, Sense::click());
                    let selected = s.language == *code;
                    let h = ui.ctx().animate_bool_with_time(id, resp.hovered(), 0.08);
                    let p = ui.painter();
                    let fill = if selected { with_alpha(theme.accent, 0.35) } else { with_alpha(theme.surface, h) };
                    p.rect_filled(cell, widgets::cr(6.0), fill);
                    p.text(Pos2::new(cell.left() + 10.0, cell.center().y), Align2::LEFT_CENTER, name, font(13.0), theme.text);
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        new_lang = Some(code.to_string());
                        picker = false;
                    }
                }
            }
        });
        if picker != self.lang_picker {
            // native names need every script's font while the picker is open
            crate::ui::app::install_fonts(ctx, crate::i18n::current(), picker);
        }
        self.lang_picker = picker;
        self.settings_scroll = scroll;
        self.settings_content_h = content_h;
        if let Some(code) = new_lang {
            s.language = code.clone();
            self.set_language(ctx, &code);
            self.sfx(Sfx::Blip);
        }
        if s.sound && !self.settings.sound {
            self.settings.sound = true;
            self.sfx(Sfx::Plop);
        }
        let rings_changed = s.rings != self.settings.rings;
        if rings_changed {
            self.sfx(Sfx::Blip);
        }
        if let Some(n) = new_theme {
            s.theme = n.clone();
            self.theme = super::theme::by_name(&n);
            self.sfx(Sfx::Blip);
        }
        if s.folder_menu != self.settings.folder_menu {
            if let Err(e) = super::integration::set_folder_menu(s.folder_menu) {
                s.folder_menu = self.settings.folder_menu;
                self.toasts.push(e, self.theme.danger);
            }
        }
        if let Some(Some(done)) = self.cli_job.as_ref().map(|j| j.lock().unwrap().take()) {
            self.cli_job = None;
            if let Err(e) = done {
                self.toasts.push(trf("Couldn't install the command: {error}", &[("error", &e)]), self.theme.danger);
            }
        }
        if !s.sound {
            if let Some(snd) = self.sounds.as_mut() {
                snd.close();
            }
        }
        let changed = serde_json::to_string(&s).ok() != serde_json::to_string(&self.settings).ok();
        self.settings = s;
        if changed {
            self.settings.save();
        }
        if open_licenses {
            self.open_modal(Modal::Licenses { scroll: 0.0 });
            return None;
        }
        if close || bd { None } else { Some(Modal::Settings) }
    }

    fn ssh_modal(&mut self, ctx: &egui::Context, mut host: String, mut path: String) -> Option<Modal> {
        let theme = self.theme.clone();
        let mut close = false;
        let mut go = false;
        let mut hosts: Vec<String> = self.settings.ssh_history.clone();
        for h in &self.ssh_hosts {
            if !hosts.contains(h) {
                hosts.push(h.clone());
            }
        }
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(560.0, 420.0), &theme, |ui, card| {
            title(ui, card, tr("Scan a remote server"), Some(tr("Over SSH, using your keys and ~/.ssh/config.")), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            let mut y = card.top() + 96.0;
            let p = ui.painter();
            p.text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("HOST"), bold(11.0), theme.text_faint);
            y += 18.0;
            let r = widgets::text_input(ui, Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 38.0)), Id::new("ssh-host"), &mut host, "user@server.example.com", &theme);
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            y += 46.0;
            // host chips
            let mut x = x0;
            for h in hosts.iter().take(8) {
                let wch = ui.painter().layout_no_wrap(h.clone(), font(12.0), Color32::WHITE).size().x + 20.0;
                if x + wch > x0 + w {
                    break;
                }
                let cr_ = Rect::from_min_size(Pos2::new(x, y), Vec2::new(wch, 26.0));
                let id = Id::new(("chip", h));
                let resp = ui.interact(cr_, id, Sense::click());
                let hh = ui.ctx().animate_bool_with_time(id, resp.hovered() || &host == h, 0.1);
                ui.painter().rect_filled(cr_, cr(6.0), lerp_color(theme.surface_hi, with_alpha(theme.accent, 0.5), hh));
                ui.painter().text(cr_.center(), Align2::CENTER_CENTER, h, font(12.0), theme.text);
                if resp.clicked() {
                    host = h.clone();
                }
                x += wch + 6.0;
            }
            if !hosts.is_empty() {
                y += 36.0;
            }
            ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("PATH"), bold(11.0), theme.text_faint);
            y += 18.0;
            widgets::text_input(ui, Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 38.0)), Id::new("ssh-path"), &mut path, "/", &theme);
            y += 50.0;
            wrapped(
                ui,
                Pos2::new(x0, y),
                w,
                if cfg!(target_os = "android") {
                    tr("Give it as user@host, or user@host -p 2222 for another port. SquirrelDisk signs in with this phone's own key or asks for the password, then lists files with find or du.")
                } else {
                    tr("SquirrelDisk installs a tiny agent in ~/.cache/squirreldisk on the server when possible, otherwise it uses find or du. If your key has a passphrase, you'll be asked for it.")
                },
                font(11.5),
                theme.text_faint,
            );
            let b = Rect::from_min_size(Pos2::new(card.right() - 150.0, card.bottom() - 60.0), Vec2::new(122.0, 36.0));
            go |= widgets::button_ex(ui, b, Id::new("ssh-go"), tr("Connect"), Some(Icon::Bolt), BtnStyle::Primary, &theme, !host.trim().is_empty()).clicked();
            let c = Rect::from_min_size(Pos2::new(card.right() - 260.0, card.bottom() - 60.0), Vec2::new(100.0, 36.0));
            close |= widgets::button(ui, c, Id::new("ssh-cancel"), tr("Cancel"), None, BtnStyle::Ghost, &theme).clicked();
        });
        if go && !host.trim().is_empty() {
            let h = crate::scan::remote::destination(&host);
            self.settings.ssh_history.retain(|x| x != &h);
            self.settings.ssh_history.insert(0, h.clone());
            self.settings.ssh_history.truncate(10);
            self.settings.save();
            let p = if path.trim().is_empty() { "/".to_string() } else { path.trim().to_string() };
            self.modal = None;
            self.start_session(Target::Ssh { host: h, path: p });
            return None;
        }
        if close || bd { None } else { Some(Modal::Ssh { host, path }) }
    }

    #[allow(clippy::too_many_arguments)]
    fn confirm_delete_modal(
        &mut self,
        ctx: &egui::Context,
        session: usize,
        items: Vec<super::app::DeleteItem>,
        mut mode: usize,
        mut backup_folder: String,
        mut backup_remote: String,
        mut ack: bool,
        mut secure: bool,
    ) -> Option<Modal> {
        let theme = self.theme.clone();
        let s = self.sessions.get(session)?;
        let local = s.source().is_local();
        let has_rclone = matches!(*self.rclone.lock().unwrap(), super::app::RcloneState::Ready(_));
        let ok_items: Vec<&super::app::DeleteItem> = items.iter().filter(|i| !i.verdict.is_forbidden()).collect();
        let total: u64 = ok_items.iter().map(|i| i.size).sum();
        let caution = items.iter().any(|i| matches!(i.verdict, Verdict::Caution(_)));
        let mut close = false;
        let mut confirm = false;
        let mut browse = false;
        let list_rows = items.len().min(5);
        let show_secure = mode == 1 && local;
        let for_good = mode == 1;
        let height = 330.0 + list_rows as f32 * 44.0 + if caution { 36.0 } else { 0.0 } + if mode >= 2 { 52.0 } else { 0.0 } + if show_secure { 58.0 } else { 0.0 } + if for_good { 52.0 } else { 0.0 };
        // the modes stack on a narrow window (see one_column below)
        let height = height + if ctx.content_rect().width().min(640.0 + 32.0) - 32.0 - 56.0 < 400.0 { 2.0 * 62.0 } else { 0.0 };
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(640.0, height), &theme, |ui, card| {
            let n = ok_items.len();
            let t = if n == 1 { tr("Delete 1 item?").to_string() } else { trf("Delete {count} items?", &[("count", &n)]) };
            title(ui, card, &t, Some(&trf("{size} will be freed", &[("size", &fmt_size(total))])), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            // Scrollable middle on a short window: title and buttons stay put.
            let body = Rect::from_min_max(Pos2::new(card.left(), card.top() + 84.0), Pos2::new(card.right(), card.bottom() - 70.0));
            let scroll_id = Id::new("del-scroll");
            let (mut scroll, content_h) = ui.ctx().data(|d| d.get_temp::<(f32, f32)>(scroll_id)).unwrap_or((0.0, 0.0));
            if ui.rect_contains_pointer(body) {
                scroll -= super::app::scroll_delta(ui);
            }
            scroll = scroll.clamp(0.0, (content_h - body.height()).max(0.0));
            let mut mid = ui.new_child(egui::UiBuilder::new().max_rect(body));
            mid.set_clip_rect(body.intersect(ui.clip_rect()));
            let top = body.top() + 8.0 - scroll;
            let mut y = top;
            if for_good {
                // nothing comes back from here: said first, so that a short
                // window, where the rest scrolls, shows it too
                let p = mid.painter();
                let msg = tr("Deleted files can't be recovered, not even from the Trash. Keep a backup of anything you may need.");
                let g = p.layout(msg.to_string(), font(11.5), theme.text, w - 46.0);
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, (g.size().y + 14.0).max(36.0)));
                p.rect_filled(r, widgets::cr(8.0), with_alpha(theme.danger, 0.12));
                widgets::draw_icon(p, Icon::Warning, Rect::from_center_size(Pos2::new(r.left() + 18.0, r.center().y), Vec2::splat(15.0)), theme.danger);
                p.galley(Pos2::new(r.left() + 34.0, r.center().y - g.size().y / 2.0), g, theme.text);
                y = r.bottom() + 8.0;
            }
            for it in items.iter().take(5) {
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 40.0));
                let p = mid.painter();
                let (icon, col, note) = match &it.verdict {
                    Verdict::Ok => (Icon::Check, theme.ok, None),
                    Verdict::Caution(why) => (Icon::Warning, theme.warn, Some(tr_reason(why))),
                    Verdict::Forbidden(why) => (Icon::Shield, theme.danger, Some(trf("protected, will be skipped: {reason}", &[("reason", &tr_reason(why))]))),
                };
                p.rect_filled(r, cr(10.0), with_alpha(theme.bg_bottom, 0.45));
                widgets::draw_icon(p, icon, Rect::from_center_size(Pos2::new(r.left() + 18.0, r.center().y), Vec2::splat(14.0)), col);
                let lw = w - 150.0;
                p.text(Pos2::new(r.left() + 36.0, r.top() + 13.0), Align2::LEFT_CENTER, widgets::truncate(p, &it.name, &bold(12.5), lw), bold(12.5), if it.verdict.is_forbidden() { theme.text_faint } else { theme.text });
                let second = note.unwrap_or_else(|| it.path.clone());
                p.text(Pos2::new(r.left() + 36.0, r.top() + 28.0), Align2::LEFT_CENTER, widgets::truncate(p, &second, &font(11.0), lw), font(11.0), if it.verdict == Verdict::Ok { theme.text_faint } else { col });
                p.text(Pos2::new(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, fmt_size(it.size), bold(12.5), theme.text_dim);
                y += 44.0;
            }
            if items.len() > 5 {
                mid.painter().text(Pos2::new(x0 + 4.0, y), Align2::LEFT_TOP, trf("and {count} more…", &[("count", &(items.len() - 5))]), font(12.0), theme.text_faint);
                y += 20.0;
            }
            y += 8.0;
            // modes: two by two, or one under the other on a narrow window
            let gap = 10.0;
            let one_column = w < 400.0;
            let cw = if one_column { w } else { (w - gap) / 2.0 };
            let modes: [(&str, &str, Icon, bool); 4] = [
                (tr("Move to Trash"), tr("Recoverable from the system trash"), Icon::Trash, local),
                (tr("Delete permanently"), tr("Frees space now, no undo"), Icon::Bolt, true),
                (tr("Back up, then delete"), tr("Copy to a folder (e.g. external disk)"), Icon::External, true),
                (tr("Cloud backup, then delete"), if has_rclone { tr("Upload with rclone first") } else { tr("Needs rclone") }, Icon::Cloud, local && has_rclone),
            ];
            for (k, (tt, sub, icon, en)) in modes.iter().enumerate() {
                let (col, row) = if one_column { (0, k) } else { (k % 2, k / 2) };
                let r = Rect::from_min_size(Pos2::new(x0 + col as f32 * (cw + gap), y + row as f32 * 62.0), Vec2::new(cw, 54.0));
                mark(format!("mode-{k}"), r);
                if widgets::choice_card(&mut mid, r, Id::new(("mode", k)), mode == k, tt, sub, *icon, &theme, *en).clicked() {
                    mode = k;
                }
            }
            y += if one_column { 4.0 * 62.0 } else { 128.0 };
            if mode == 2 {
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w - 110.0, 38.0));
                widgets::text_input(&mut mid, r, Id::new("bk-folder"), &mut backup_folder, tr("Backup folder, e.g. /Volumes/External"), &theme);
                let b = Rect::from_min_size(Pos2::new(x0 + w - 100.0, y + 2.0), Vec2::new(100.0, 34.0));
                browse = widgets::button(&mut mid, b, Id::new("bk-browse"), tr("Browse…"), Some(Icon::Folder), BtnStyle::Subtle, &theme).clicked();
                y += 52.0;
            } else if mode == 3 {
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 38.0));
                widgets::text_input(&mut mid, r, Id::new("bk-remote"), &mut backup_remote, "remote:bucket/backups", &theme);
                y += 52.0;
            }
            if show_secure {
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 24.0));
                mark("secure", r);
                widgets::checkbox(&mut mid, r, Id::new("secure"), &mut secure, tr("Secure erase: overwrite files before deleting them"), &theme);
                let hint = tr("3 passes (DoD 5220.22-M). On SSDs and APFS some old data may survive: disk encryption protects it fully.");
                wrapped(&mid, Pos2::new(x0 + 28.0, y + 22.0), w - 28.0, hint, font(11.0), theme.text_faint);
                y += 58.0;
            }
            if caution {
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 28.0));
                widgets::checkbox(&mut mid, r, Id::new("ack"), &mut ack, tr("I know some items are app or system data and want to delete them anyway"), &theme);
                y += 36.0;
            }
            ui.ctx().data_mut(|d| d.insert_temp(scroll_id, (scroll, y - top)));
            let backup_ok = match mode {
                2 => !backup_folder.trim().is_empty() && std::path::Path::new(backup_folder.trim()).is_dir(),
                3 => backup_remote.contains(':'),
                _ => true,
            };
            let enabled = !ok_items.is_empty() && backup_ok && (!caution || ack);
            let label = match mode {
                0 => tr("Move to Trash"),
                2 | 3 => tr("Back up & delete"),
                _ if secure && show_secure => tr("Securely erase"),
                _ => tr("Delete forever"),
            };
            let b = Rect::from_min_size(Pos2::new(card.right() - 196.0, card.bottom() - 60.0), Vec2::new(168.0, 38.0));
            mark("del-go", b);
            confirm = widgets::button_ex(ui, b, Id::new("del-go"), label, Some(Icon::Trash), BtnStyle::Danger, &theme, enabled).clicked();
            let c = Rect::from_min_size(Pos2::new(card.right() - 306.0, card.bottom() - 60.0), Vec2::new(100.0, 38.0));
            close |= widgets::button(ui, c, Id::new("del-cancel"), tr("Cancel"), None, BtnStyle::Ghost, &theme).clicked();
            if mode == 2 && !backup_folder.trim().is_empty() && !backup_ok {
                ui.painter().text(Pos2::new(x0, card.bottom() - 40.0), Align2::LEFT_CENTER, tr("Folder not found"), font(12.0), theme.danger);
            }
        });
        if browse {
            if let Some(p) = super::pick::folder(tr("Choose where to put the backup")) {
                backup_folder = p.to_string_lossy().into_owned();
            }
        }
        if confirm {
            let m = match mode {
                0 => Mode::Trash,
                2 => {
                    self.settings.backup_folder = Some(backup_folder.trim().to_string());
                    Mode::BackupFolder(backup_folder.trim().into())
                }
                3 => {
                    self.settings.backup_remote = Some(backup_remote.trim().to_string());
                    Mode::BackupRclone(backup_remote.trim().to_string())
                }
                _ if secure && local => Mode::SecureErase,
                _ => Mode::Permanent,
            };
            self.settings.save();
            self.start_delete(session, items, m);
            return None; // start_delete opened the progress modal
        }
        if close || bd {
            None
        } else {
            Some(Modal::ConfirmDelete { session, items, mode, backup_folder, backup_remote, ack, secure })
        }
    }

    fn deleting_modal(&mut self, ctx: &egui::Context, session: usize, mut finished_at: Option<Instant>) -> Option<Modal> {
        let theme = self.theme.clone();
        let job = self.sessions.get(session).and_then(|s| s.delete.clone())?;
        let finished = job.finished.load(Ordering::Relaxed);
        if finished && finished_at.is_none() {
            finished_at = Some(Instant::now());
            let errs = job.errors.lock().unwrap().len();
            let freed = job.freed.load(Ordering::Relaxed);
            if freed > 0 {
                self.sfx(Sfx::Success);
                let colors: Vec<Color32> = theme.wheel.iter().map(|c| Color32::from_rgb(c[0], c[1], c[2])).collect();
                self.particles.confetti(ctx.content_rect(), &colors);
            } else if errs > 0 {
                self.sfx(Sfx::Error);
            }
        }
        let frac = job.fraction();
        let freed = job.freed.load(Ordering::Relaxed);
        let total = job.total_bytes.load(Ordering::Relaxed);
        let errors = job.errors.lock().unwrap().clone();
        let phase = job.phase.lock().unwrap().clone();
        let current = job.current.lock().unwrap().clone();
        let backup = job.backup_location.lock().unwrap().clone();
        let items_done = job.done_items.load(Ordering::Relaxed);
        let items_total = job.total_items.load(Ordering::Relaxed);
        let mut close = false;
        let mut cancel = false;
        let h = 380.0 + if errors.is_empty() { 0.0 } else { 90.0 };
        let time = self.time;
        modal_frame(ctx, self.modal_opened, Vec2::new(520.0, h), &theme, |ui, card| {
            let p = ui.painter();
            let c = Pos2::new(card.center().x, card.top() + 120.0);
            let disp = ui.ctx().animate_value_with_time(Id::new("del-frac"), if finished { 1.0 } else { frac }, 0.25);
            // glowing ring
            widgets::glow(p, c, 110.0, with_alpha(if finished { theme.ok } else { theme.danger }, 0.18));
            p.circle_stroke(c, 70.0, Stroke::new(10.0, with_alpha(theme.bg_bottom, 0.8)));
            let n = 120;
            let seg = ((disp * n as f32) as usize).max(1);
            for i in 0..seg {
                let a0 = -TAU / 4.0 + TAU * i as f32 / n as f32;
                let a1 = -TAU / 4.0 + TAU * (i + 1) as f32 / n as f32;
                let col = lerp_color(theme.accent2, if finished { theme.ok } else { theme.danger }, i as f32 / n as f32);
                p.line_segment([c + Vec2::angled(a0) * 70.0, c + Vec2::angled(a1) * 70.0], Stroke::new(10.0, col));
            }
            if !finished {
                let a = time as f32 * 3.0;
                p.circle_filled(c + Vec2::angled(a) * 86.0, 3.0, with_alpha(theme.danger, 0.8));
            }
            if finished {
                widgets::draw_icon(p, Icon::Check, Rect::from_center_size(c - Vec2::new(0.0, 14.0), Vec2::splat(30.0)), theme.ok);
                p.text(c + Vec2::new(0.0, 22.0), Align2::CENTER_CENTER, tr("Done"), display(18.0), theme.text);
            } else {
                p.text(c - Vec2::new(0.0, 6.0), Align2::CENTER_CENTER, format!("{:.0}%", disp * 100.0), display(30.0), theme.text);
                p.text(c + Vec2::new(0.0, 22.0), Align2::CENTER_CENTER, format!("{items_done} / {items_total}"), font(12.0), theme.text_dim);
            }
            let mut y = card.top() + 222.0;
            let headline = if finished {
                trf("Freed {size}", &[("size", &fmt_size(freed))])
            } else {
                trf("{phase}… {freed} freed of {total}", &[("phase", &tr_phase(&phase)), ("freed", &fmt_size(freed)), ("total", &fmt_size(total / if backup.is_some() { 2 } else { 1 }))])
            };
            p.text(Pos2::new(card.center().x, y), Align2::CENTER_CENTER, headline, bold(15.0), theme.text);
            y += 24.0;
            let sub = if finished {
                backup.map(|b| trf("Backup saved to {path}", &[("path", &b)])).unwrap_or_else(|| tr("The squirrel is pleased.").into())
            } else {
                current.clone()
            };
            let sub = widgets::truncate(p, &sub, &font(11.5), card.width() - 60.0);
            p.text(Pos2::new(card.center().x, y), Align2::CENTER_CENTER, sub, font(11.5), theme.text_faint);
            y += 24.0;
            if !errors.is_empty() {
                let r = Rect::from_min_size(Pos2::new(card.left() + 28.0, y), Vec2::new(card.width() - 56.0, 80.0));
                p.rect_filled(r, cr(10.0), with_alpha(theme.danger, 0.12));
                p.text(r.left_top() + Vec2::new(12.0, 14.0), Align2::LEFT_CENTER, if errors.len() == 1 { tr("1 problem").to_string() } else { trf("{count} problems", &[("count", &errors.len())]) }, bold(12.0), theme.danger);
                for (k, e) in errors.iter().take(3).enumerate() {
                    let e = widgets::truncate(p, e, &font(11.0), r.width() - 24.0);
                    p.text(r.left_top() + Vec2::new(12.0, 32.0 + k as f32 * 15.0), Align2::LEFT_CENTER, e, font(11.0), theme.text_dim);
                }
            }
            let b = Rect::from_min_size(Pos2::new(card.center().x - 60.0, card.bottom() - 58.0), Vec2::new(120.0, 38.0));
            if finished {
                close = widgets::button(ui, b, Id::new("del-close"), tr("Close"), None, BtnStyle::Primary, &theme).clicked();
            } else {
                cancel = widgets::button(ui, b, Id::new("del-stop"), tr("Stop"), Some(Icon::Close), BtnStyle::Subtle, &theme).clicked();
            }
        });
        if cancel {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if close {
            if let Some(s) = self.sessions.get_mut(session) {
                s.delete = None;
            }
            return None;
        }
        Some(Modal::Deleting { session, finished_at })
    }
}

/// Mini preview of a theme: its background with a tiny sunburst.
fn theme_swatch(ui: &mut Ui, r: Rect, t: &Theme, selected: bool, time: f64) -> egui::Response {
    let id = Id::new(("swatch", t.name));
    let resp = ui.interact(r, id, Sense::click());
    let h = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.12);
    let s = ui.ctx().animate_bool_with_time(id.with("s"), selected, 0.15);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let p = ui.painter();
    let rr = r.translate(Vec2::new(0.0, -2.0 * h));
    p.rect_filled(rr, cr(12.0), lerp_color(t.bg_top, t.bg_bottom, 0.5));
    let c = Pos2::new(rr.left() + 32.0, rr.top() + 30.0);
    let spin = if h > 0.0 { (time as f32 * 0.8) * h } else { 0.0 };
    let n = 10;
    for ring in 0..2 {
        let (r0, r1) = (7.0 + ring as f32 * 7.0, 13.0 + ring as f32 * 7.0);
        for i in 0..n {
            let a0 = spin + TAU * i as f32 / n as f32 + 0.03;
            let a1 = spin + TAU * (i + 1) as f32 / n as f32 - 0.03;
            let col = t.segment_color(i as f32 / n as f32, ring + 1, false);
            let mut pts = Vec::new();
            for k in 0..=6 {
                let a = a0 + (a1 - a0) * k as f32 / 6.0;
                pts.push(c + Vec2::angled(a) * r1);
            }
            for k in (0..=6).rev() {
                let a = a0 + (a1 - a0) * k as f32 / 6.0;
                pts.push(c + Vec2::angled(a) * r0);
            }
            // non-convex: draw as two triangles fan per step
            for k in 0..6 {
                let q = vec![pts[k], pts[k + 1], pts[13 - k - 1], pts[13 - k]];
                p.add(Shape::convex_polygon(q, col, Stroke::NONE));
            }
        }
    }
    p.circle_filled(c, 6.5, t.surface);
    // fake UI lines
    for k in 0..3 {
        let y = rr.top() + 18.0 + k as f32 * 10.0;
        p.rect_filled(Rect::from_min_size(Pos2::new(rr.left() + 62.0, y), Vec2::new(rr.width() - 76.0 - k as f32 * 8.0, 4.0)), cr(2.0), with_alpha(t.text_dim, 0.5));
    }
    p.text(Pos2::new(rr.left() + 10.0, rr.bottom() - 13.0), Align2::LEFT_CENTER, t.name, bold(11.5), t.text);
    p.rect_stroke(rr, cr(12.0), Stroke::new(1.0 + 1.5 * s, lerp_color(with_alpha(t.stroke, 0.8), t.accent, s.max(h * 0.5))), egui::StrokeKind::Inside);
    resp
}

/// This year, for the copyright line (from the clock, so it never goes stale).
fn current_year() -> i64 {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64 / 86_400).unwrap_or(0);
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    yoe + era * 400 + if m <= 2 { 1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn license_text_wraps_and_names_the_fonts() {
        let lines = wrap_lines("one two three four\n\n  indented line here", 10);
        assert_eq!(lines, ["one two", "three four", "", "  indented", "line here"]);
        // a word longer than the line is cut
        assert_eq!(wrap_lines("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert!(license_lines(70).iter().all(|l| l.chars().count() <= 70));
        for name in ["Inter", "Fredoka", "UBUNTU FONT LICENCE", "eframe", "Apache License, Version 2.0"] {
            assert!(THIRD_PARTY.contains(name), "{name}");
        }
    }
}
