#![windows_subsystem = "windows"]

use eframe::egui;
use rimworld_mod_manager::app::App;
use rimworld_mod_manager::fonts::setup_custom_fonts;
use rimworld_mod_manager::steam::helper::{helper_main, HELPER_ARG};
use rimworld_mod_manager::ui::theme::{apply_theme, set_theme};

fn load_app_icon() -> Option<egui::IconData> {
    let icon_bytes = include_bytes!("../assets/icon.png");
    if let Ok(img) = image::load_from_memory_with_format(icon_bytes, image::ImageFormat::Png) {
        let rgba = img.to_rgba8();
        let (width, height) = rgba.dimensions();
        Some(egui::IconData {
            rgba: rgba.into_raw(),
            width,
            height,
        })
    } else {
        None
    }
}

fn main() {
    // Panics are logged to %LOCALAPPDATA%\RimWorldModManager\crash_log.txt (appended),
    // not to whatever the current directory happens to be.
    let crash_log = rimworld_mod_manager::game_install::manager_data_dir().join("crash_log.txt");
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let msg = format!(
            "[unix {}] PANIC in thread '{}': {}\n",
            secs,
            thread.name().unwrap_or("?"),
            info
        );
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&crash_log) {
            let _ = std::io::Write::write_all(&mut f, msg.as_bytes());
        }
        eprintln!("{}", msg);
    }));

    // Work with Steam, in a process that Steam may take for the game (see `steam::helper`).
    if std::env::args_os().nth(1).is_some_and(|a| a == HELPER_ARG) {
        helper_main();
        return;
    }

    let mut viewport = egui::ViewportBuilder::default()
        // Wide enough on the first start for the Mods tab to show a mod's details on the
        // right (it needs 1260 px for itself), and still fits a 1366 px laptop screen.
        .with_inner_size([1360.0, 860.0])
        // Small enough for a third of a screen or an old 1280 px monitor; every tab
        // rearranges itself to fit.
        .with_min_inner_size([640.0, 480.0])
        .with_title("RimWorld Mod & Load Order Manager");

    // The screenshot mode (see `promo_screenshot`) draws its picture off screen: no window over
    // the user's work, no focus taken, nothing on the taskbar.
    if std::env::var_os("RWMM_SCREENSHOT").is_some_and(|p| !p.is_empty()) {
        viewport = viewport
            .with_position([-10_000.0, -10_000.0])
            .with_active(false)
            .with_taskbar(false);
    }

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    // VSync on and hardware acceleration where available are eframe's defaults.
    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let result = eframe::run_native(
        "RimWorld Mod & Load Order Manager",
        native_options,
        Box::new(|cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            // Always dark, whatever the Windows theme; styles are set once here (and again
            // when the theme is changed in Settings), not every frame.
            let prefs = rimworld_mod_manager::ui_prefs::UiPrefs::load();
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            set_theme(prefs.theme, prefs.accent);
            rimworld_mod_manager::ui::seasons::set(prefs.season_shown());
            apply_theme(&cc.egui_ctx);
            setup_custom_fonts(&cc.egui_ctx, &prefs);
            Ok(Box::new(App::new(&cc.egui_ctx)))
        }),
    );

    if let Err(e) = result {
        eprintln!("UI error: {:?}", e);
    }
}
