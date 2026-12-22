use super::*;
use crate::kit::{self, Tmp, ZIP_TYPE, reply, serve, system_in};
use eframe::{App as _, egui::Shape};
use std::{fs, time::Duration};

/// The window without a window: an egui context that is fed input by hand.
struct Window {
    app: App,
    ctx: egui::Context,
    /// Text on screen in the last frame, with its rectangle.
    texts: Vec<(String, egui::Rect)>,
    closed: bool,
}

fn collect(s: &Shape, out: &mut Vec<(String, egui::Rect)>) {
    match s {
        Shape::Text(t) => out.push((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()))),
        Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
        _ => {}
    }
}

impl Window {
    fn open(layout: Layout, sys: System, zip: Option<PathBuf>, uninstall: bool) -> Self {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let app = App::new(&cc, layout, zip, uninstall, sys);
        let mut w = Window { app, ctx, texts: Vec::new(), closed: false };
        w.settle();
        w
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(640.0, 640.0))),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui, &mut eframe::Frame::_new_kittest()));
        out.textures_delta.clear(); // nothing uploads them to a GPU here
        self.texts.clear();
        for s in &out.shapes {
            collect(&s.shape, &mut self.texts);
        }
        self.closed |= out.viewport_output.values().any(|v| v.commands.contains(&egui::ViewportCommand::Close));
    }

    /// Two frames: egui sizes new widgets in the first.
    fn settle(&mut self) {
        self.frame(Vec::new());
        self.frame(Vec::new());
    }

    fn find(&self, text: &str) -> Option<egui::Rect> {
        self.texts.iter().find(|t| t.0 == text).map(|t| t.1)
    }

    fn shows(&self, part: &str) -> bool {
        self.texts.iter().any(|t| t.0.contains(part))
    }

    fn click(&mut self, label: &str) {
        let pos = self.find(label).unwrap_or_else(|| panic!("no {label:?} in {:?}", self.texts)).center();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.settle();
    }

    /// Frames until `done`, while the threads behind the window work.
    fn wait(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..2000 {
            self.frame(Vec::new());
            if done(self) {
                self.settle();
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("never {what}: {:?}", self.texts);
    }
}

fn installed(t: &Tmp) -> Layout {
    let l = Layout::new(t.join("base"));
    fs::create_dir_all(l.install_dir()).unwrap();
    fs::create_dir_all(l.bin_dir()).unwrap();
    fs::write(l.install_dir().join("RISING.EXE"), b"x").unwrap();
    fs::write(l.game_exe(), b"x").unwrap();
    l
}

#[test]
fn the_banner_is_fetched_while_the_window_is_up() {
    let url = serve(|_, _, s| reply(s, "200 OK", "", &kit::png()));
    let t = Tmp::new();
    let mut sys = system_in(&t);
    sys.image_url = url;
    let mut w = Window::open(Layout::new(t.join("base")), sys, None, false);
    w.wait("showed the banner", |w| w.app.banner.is_some());
    assert_eq!(w.app.banner.as_ref().unwrap().resolution(), [8, 6]);
    assert!(w.find("Rising Lands").unwrap().top() > 100.0, "the title is under the picture");
}

#[test]
fn a_new_folder_offers_one_button_which_installs() {
    let t = Tmp::new();
    fs::write(t.join("z.zip"), kit::good_zip()).unwrap();
    let l = Layout::new(t.join("base"));
    let mut w = Window::open(l.clone(), system_in(&t), Some(t.join("z.zip")), false);
    assert!(w.shows(&format!("sets it up in\n{}", l.base.display())), "{:?}", w.texts);
    assert!(w.find("Play").is_none() && w.find("Uninstall").is_none());
    w.click("Install and play");
    w.wait("finished", |w| matches!(w.app.screen, Screen::Done));
    assert!(w.shows("Installed. Rising Lands is in your start menu"));
    assert!(l.is_installed());
    assert!(!w.closed);
}

#[test]
fn an_installed_game_offers_play_which_closes_the_window() {
    let t = Tmp::new();
    let mut w = Window::open(installed(&t), system_in(&t), None, false);
    assert!(w.find("Install and play").is_none());
    assert!(w.find("Reinstall").is_some() && w.find("Uninstall").is_some());
    w.click("Play");
    assert!(w.closed);
}

#[test]
fn play_after_an_install_also_closes_the_window() {
    let t = Tmp::new();
    let mut w = Window::open(installed(&t), system_in(&t), None, false);
    w.app.screen = Screen::Done;
    w.settle();
    w.click("Play");
    assert!(w.closed);
}

#[test]
fn a_failed_install_shows_why_and_can_be_tried_again() {
    let t = Tmp::new();
    let zip = t.join("z.zip");
    let l = installed(&t);
    let mut w = Window::open(l, system_in(&t), Some(zip.clone()), false);
    w.click("Reinstall");
    w.wait("failed", |w| matches!(w.app.screen, Screen::Failed(_)));
    assert!(w.shows("The install did not finish:") && w.shows("file error"), "{:?}", w.texts);
    // Now the zip is there.
    fs::write(&zip, kit::good_zip()).unwrap();
    w.click("Try again");
    w.wait("finished", |w| matches!(w.app.screen, Screen::Done));
}

#[test]
fn cancel_during_the_download_goes_back_to_the_start() {
    let (release, held) = mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    let url = serve(move |path, _, s| {
        use std::io::Write;
        if path != "/zip" {
            return reply(s, "404 Not Found", "", b"");
        }
        // A quarter of a MiB (the step at which the download reports), then wait for the test.
        let _ = write!(s, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n{ZIP_TYPE}\r\n", 1 << 20);
        let _ = s.write_all(&[0; 256 * 1024]);
        let _ = held.lock().unwrap().recv();
        let _ = s.write_all(b"b");
    });
    let t = Tmp::new();
    let mut sys = system_in(&t);
    sys.download_url = format!("{url}/zip");
    let mut w = Window::open(Layout::new(t.join("base")), sys, None, false);
    w.click("Install and play");
    w.wait("reported the download", |w| w.shows("Downloading the game disc... 0 of 1 MB"));
    assert!(w.shows("15%"), "a quarter of the download's 60%: {:?}", w.texts);
    w.click("Cancel");
    assert!(w.app.cancel.load(Ordering::Relaxed));
    release.send(()).unwrap();
    w.wait("came back", |w| matches!(w.app.screen, Screen::Ready));
    assert!(w.find("Install and play").is_some());
}

#[test]
fn uninstall_asks_first_and_then_removes() {
    let t = Tmp::new();
    let sys = system_in(&t);
    let l = installed(&t);
    crate::shortcuts::create_linux(&l, &t.join("data")).unwrap();
    let mut w = Window::open(l.clone(), sys, None, false);
    w.click("Uninstall");
    assert!(w.shows("Your saved games are kept."));
    assert!(l.is_installed(), "nothing removed yet");
    w.click("Uninstall");
    assert!(w.shows("Rising Lands has been removed."), "{:?}", w.texts);
    assert!(!l.disc().exists() && !l.bin_dir().exists());
    assert!(!t.join("data/applications/rising-lands.desktop").exists());
    assert!(!w.closed);
    w.click("Close");
    assert!(w.closed);
}

#[test]
fn the_uninstall_option_opens_at_the_question_and_cancel_closes() {
    let t = Tmp::new();
    let l = installed(&t);
    let mut w = Window::open(l.clone(), system_in(&t), None, true);
    assert!(w.shows("Remove the game, its files and the start-menu shortcuts?"));
    w.click("Cancel");
    assert!(w.closed);
    assert!(l.is_installed());
}
