use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontId, TextStyle};
use std::sync::Arc;

use crate::ui_prefs::UiPrefs;

/// The fonts for the preferences. `windows_font`: a font of the system by its file name
/// (`C:\Windows\Fonts` on Windows, the font folders elsewhere).
fn font_definitions(prefs: &UiPrefs, windows_font: &dyn Fn(&str) -> Option<Vec<u8>>) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();

    // Primary interface font (with Cyrillic). A bundled font goes first; the Windows font then
    // fills in letters it lacks.
    let mut primary: Vec<(&str, FontData)> = Vec::new();
    // A font chosen on another system that this one lacks: the bundled default instead,
    // not egui's own font.
    let font = prefs.font.in_use();
    if let Some(bytes) = font.bundled() {
        primary.push(("BundledPrimaryFont", FontData::from_static(bytes)));
    }
    if let Some(bytes) = font.files().iter().find_map(|f| windows_font(f)) {
        primary.push(("SystemPrimaryFont", FontData::from_owned(bytes)));
    }
    for (i, (name, data)) in primary.into_iter().enumerate() {
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(i, name.to_owned());
    }

    // Monospace (log excerpts, package IDs): Consolas is designed for screens.
    let mono = [
        "consola.ttf",
        "DejaVuSansMono.ttf",
        "NotoSansMono-Regular.ttf",
        "LiberationMono-Regular.ttf",
        "Menlo.ttc",
    ];
    // A fallback goes to the end of both families: names of mods are in logs too.
    let add_fallback = |fonts: &mut FontDefinitions, name: &str, bytes: Vec<u8>| {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_owned(bytes)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.to_owned());
        }
    };
    if let Some(bytes) = mono.iter().find_map(|f| windows_font(f)) {
        fonts
            .font_data
            .insert("SystemMono".to_owned(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "SystemMono".to_owned());
    }

    // CJK (Chinese, Japanese, Korean) fallback — loaded after the primary font. Each
    // script has the Windows font first, then the usual Linux ones; a file already loaded
    // for another script (Noto CJK covers all three) isn't loaded twice.
    let mut loaded: Vec<&str> = Vec::new();
    for (name, files) in [
        (
            "CJK_Chinese",
            &[
                "msyh.ttc",
                "NotoSansCJK-Regular.ttc",
                "NotoSansCJKsc-Regular.otf",
                "wqy-microhei.ttc",
                "wqy-zenhei.ttc",
                "DroidSansFallbackFull.ttf",
                "PingFang.ttc",
                "Hiragino Sans GB.ttc",
            ][..],
        ),
        (
            "CJK_Japanese",
            &[
                "meiryo.ttc",
                "NotoSansCJK-Regular.ttc",
                "NotoSansCJKjp-Regular.otf",
                "ヒラギノ角ゴシック W3.ttc",
            ][..],
        ),
        (
            "CJK_Korean",
            &[
                "malgun.ttf",
                "NotoSansCJK-Regular.ttc",
                "NotoSansCJKkr-Regular.otf",
                "AppleSDGothicNeo.ttc",
            ][..],
        ),
    ] {
        let mut found = None;
        for file in files {
            if loaded.contains(file) {
                break;
            }
            if let Some(bytes) = windows_font(file) {
                found = Some((*file, bytes));
                break;
            }
        }
        let Some((file, bytes)) = found else { continue };
        loaded.push(file);
        add_fallback(&mut fonts, name, bytes);
    }

    // Emoji / symbols fallback
    for file in ["seguiemj.ttf", "seguisym.ttf"] {
        if let Some(bytes) = windows_font(file) {
            add_fallback(&mut fonts, "SystemEmojiFont", bytes);
            break;
        }
    }

    // The text size goes for every font, egui's own ones too (which have a scale already): a
    // line never mixes letters of two sizes. Glyphs are still rasterized at the final pixel
    // size, so this stays sharp.
    for data in fonts.font_data.values_mut() {
        Arc::make_mut(data).tweak.scale *= prefs.text_scale;
    }
    fonts
}

/// Loads the interface font chosen in the preferences and sets the base text sizes.
/// Call again after the preferences change.
pub fn setup_custom_fonts(ctx: &egui::Context, prefs: &UiPrefs) {
    ctx.set_fonts(font_definitions(prefs, &crate::platform::system_font));

    // Base sizes for widgets that don't set their own (labels, buttons, inputs).
    ctx.global_style_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Heading, FontId::proportional(18.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const CJK: [&str; 3] = ["CJK_Chinese", "CJK_Japanese", "CJK_Korean"];

    fn with_fonts(files: &[&str], text_scale: f32) -> FontDefinitions {
        let prefs = UiPrefs {
            text_scale,
            ..Default::default()
        };
        font_definitions(&prefs, &|file| files.contains(&file).then(|| file.as_bytes().to_vec()))
    }

    const WINDOWS: [&str; 5] = ["consola.ttf", "msyh.ttc", "meiryo.ttc", "malgun.ttf", "seguiemj.ttf"];

    #[test]
    fn the_text_size_goes_for_every_font() {
        let own = FontDefinitions::default();
        let fonts = with_fonts(&WINDOWS, 1.5);
        for name in CJK.into_iter().chain(["SystemMono", "SystemEmojiFont"]) {
            assert!(fonts.font_data.contains_key(name), "{name}");
        }
        for (name, data) in &fonts.font_data {
            let usual = own.font_data.get(name).map_or(1.0, |d| d.tweak.scale);
            assert!((data.tweak.scale - usual * 1.5).abs() < 1e-4, "{name}");
        }
        // The size doesn't add up from one change to the next.
        for data in with_fonts(&WINDOWS, 1.0).font_data.values() {
            assert!(data.tweak.scale <= 1.0 + 1e-4);
        }
    }

    #[test]
    fn logs_show_chinese_japanese_and_korean() {
        let fonts = with_fonts(&WINDOWS, 1.0);
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            let names = &fonts.families[&family];
            for name in CJK.into_iter().chain(["SystemEmojiFont"]) {
                assert_eq!(names.iter().filter(|n| *n == name).count(), 1, "{family:?} {name}");
            }
        }
        // A fallback only: the letters all fonts have come from the monospace one.
        let mono = &fonts.families[&FontFamily::Monospace];
        assert_eq!(mono[0], "SystemMono");
        assert!(fonts
            .families
            .values()
            .flatten()
            .all(|n| fonts.font_data.contains_key(n)));

        // Linux: one file for all three scripts, loaded once.
        let fonts = with_fonts(&["DejaVuSansMono.ttf", "NotoSansCJK-Regular.ttc"], 1.0);
        let loaded: Vec<&str> = CJK.into_iter().filter(|n| fonts.font_data.contains_key(*n)).collect();
        assert_eq!(loaded, ["CJK_Chinese"]);
        assert!(fonts.families[&FontFamily::Monospace]
            .iter()
            .any(|n| n == "CJK_Chinese"));
        // Nothing installed: egui's own fonts are there.
        assert!(!with_fonts(&[], 1.0).families[&FontFamily::Monospace].is_empty());
    }
}
