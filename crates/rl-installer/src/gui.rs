//! The installer window: the game's picture on top, one big button, a progress bar.

use crate::{download, install, paths::Layout, system::System};
use eframe::egui::{self, Color32, RichText, vec2};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
};

enum Msg {
    Progress(String, f32),
    Finished(Result<(), String>),
}

enum Screen {
    Ready,
    Working { stage: String, frac: f32 },
    Done,
    Failed(String),
    ConfirmUninstall,
    Uninstalled,
}

pub struct App {
    layout: Layout,
    sys: Arc<System>,
    zip: Option<PathBuf>,
    screen: Screen,
    rx: Option<Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    banner: Option<egui::TextureHandle>,
    banner_rx: Receiver<Option<egui::ColorImage>>,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        layout: Layout,
        zip: Option<PathBuf>,
        uninstall: bool,
        sys: System,
    ) -> Self {
        let sys = Arc::new(sys);
        let url = sys.image_url.clone();
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        // The picture comes from the web while the window is already up.
        let (tx, banner_rx) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        thread::spawn(move || {
            let img = download::fetch_image(&url).ok().and_then(|b| image::load_from_memory(&b).ok()).map(|i| {
                let i = i.to_rgba8();
                egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i.as_raw())
            });
            let _ = tx.send(img);
            ctx.request_repaint();
        });
        let screen = if uninstall { Screen::ConfirmUninstall } else { Screen::Ready };
        App { layout, sys, zip, screen, rx: None, cancel: Arc::new(AtomicBool::new(false)), banner: None, banner_rx }
    }

    fn start(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.screen = Screen::Working { stage: "Starting...".into(), frac: 0.0 };
        let (layout, zip, cancel, ctx) = (self.layout.clone(), self.zip.clone(), self.cancel.clone(), ctx.clone());
        let sys = self.sys.clone();
        thread::spawn(move || {
            let report = |stage: &str, frac: f32| {
                let _ = tx.send(Msg::Progress(stage.to_string(), frac));
                ctx.request_repaint();
            };
            let job = install::Job { layout: &layout, sys: &sys, cancel: &cancel, report: &report, zip };
            let r = install::install(&job).map_err(|e| e.to_string());
            let _ = tx.send(Msg::Finished(r));
            ctx.request_repaint();
        });
    }

    fn poll_progress(&mut self) {
        let Some(rx) = &self.rx else { return };
        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Progress(stage, frac) => self.screen = Screen::Working { stage, frac },
                Msg::Finished(Ok(())) => self.screen = Screen::Done,
                Msg::Finished(Err(e)) if e == "cancelled" => self.screen = Screen::Ready,
                Msg::Finished(Err(e)) => self.screen = Screen::Failed(e),
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        if let Ok(Some(img)) = self.banner_rx.try_recv() {
            self.banner = Some(ctx.load_texture("banner", img, egui::TextureOptions::LINEAR));
        }
        self.poll_progress();
        let installed = self.layout.is_installed();
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(18, 16, 14))).show(root, |ui| {
            let w = ui.available_width();
            match &self.banner {
                Some(t) => {
                    ui.add(egui::Image::new(t).fit_to_exact_size(vec2(w, 330.0)).maintain_aspect_ratio(true));
                }
                None => {
                    ui.add_space(120.0);
                }
            }
            ui.add_space(14.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Rising Lands").size(30.0).strong().color(Color32::from_rgb(232, 196, 120)));
                ui.label(RichText::new("Microïds, 1998").color(Color32::GRAY));
                ui.add_space(10.0);
                let mut next = None;
                match &self.screen {
                    Screen::Ready => {
                        ui.label(format!(
                            "Downloads the game disc (about 450 MB) and sets it up in\n{}",
                            self.layout.base.display()
                        ));
                        ui.add_space(12.0);
                        if installed {
                            if big(ui, "Play") {
                                next = Some(Action::Play);
                            }
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.add_space((w - 250.0) / 2.0);
                                if ui.button("Reinstall").clicked() {
                                    next = Some(Action::Install);
                                }
                                if ui.button("Uninstall").clicked() {
                                    next = Some(Action::AskUninstall);
                                }
                            });
                        } else if big(ui, "Install and play") {
                            next = Some(Action::Install);
                        }
                    }
                    Screen::Working { stage, frac } => {
                        ui.label(stage);
                        ui.add_space(8.0);
                        ui.add(egui::ProgressBar::new(*frac).desired_width(w * 0.8).show_percentage());
                        ui.add_space(10.0);
                        if ui.button("Cancel").clicked() {
                            self.cancel.store(true, Ordering::Relaxed);
                        }
                    }
                    Screen::Done => {
                        ui.label("Installed. Rising Lands is in your start menu from now on.");
                        ui.add_space(12.0);
                        if big(ui, "Play") {
                            next = Some(Action::Play);
                        }
                    }
                    Screen::Failed(e) => {
                        ui.colored_label(Color32::LIGHT_RED, "The install did not finish:");
                        ui.add(egui::Label::new(e.as_str()).wrap());
                        ui.add_space(8.0);
                        ui.label("Run it again to continue where it stopped.");
                        ui.add_space(8.0);
                        if big(ui, "Try again") {
                            next = Some(Action::Install);
                        }
                    }
                    Screen::ConfirmUninstall => {
                        ui.label(
                            "Remove the game, its files and the start-menu shortcuts?\nYour saved games are kept.",
                        );
                        ui.add_space(12.0);
                        if big(ui, "Uninstall") {
                            next = Some(Action::Uninstall);
                        }
                        if ui.button("Cancel").clicked() {
                            next = Some(Action::Close);
                        }
                    }
                    Screen::Uninstalled => {
                        ui.label("Rising Lands has been removed.");
                        if ui.button("Close").clicked() {
                            next = Some(Action::Close);
                        }
                    }
                }
                match next {
                    Some(Action::Install) => self.start(ctx),
                    Some(Action::Play) => {
                        crate::launch(&self.layout);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Some(Action::AskUninstall) => self.screen = Screen::ConfirmUninstall,
                    Some(Action::Uninstall) => {
                        crate::shortcuts::remove(&self.sys);
                        install::uninstall(&self.layout);
                        self.screen = Screen::Uninstalled;
                    }
                    Some(Action::Close) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    None => {}
                }
            });
        });
    }
}

enum Action {
    Install,
    Play,
    AskUninstall,
    Uninstall,
    Close,
}

fn big(ui: &mut egui::Ui, text: &str) -> bool {
    ui.add_sized(
        [260.0, 44.0],
        egui::Button::new(RichText::new(text).size(20.0).strong()).fill(Color32::from_rgb(150, 98, 28)),
    )
    .clicked()
}

pub fn run(layout: Layout, zip: Option<PathBuf>, uninstall: bool, sys: System) -> Result<(), String> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rising Lands")
            .with_inner_size([640.0, 640.0])
            .with_resizable(false),
        ..Default::default()
    };
    eframe::run_native(
        "Rising Lands",
        opts,
        Box::new(move |cc| Ok(Box::new(App::new(cc, layout, zip, uninstall, sys)))),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "gui_tests.rs"]
mod tests;
