//! A large picture of what is open: a save's map, a mod's preview. Read and decoded in the
//! background, only the last one asked for.

use std::time::SystemTime;

use super::*;

#[derive(Default)]
pub struct Picture {
    file: Option<(PathBuf, SystemTime)>,
    rx: Option<Receiver<Option<egui::ColorImage>>>,
    texture: Option<egui::TextureHandle>,
}

impl Picture {
    /// Still being read, or there to be shown.
    pub fn expected(&self) -> bool {
        self.rx.is_some() || self.texture.is_some()
    }

    /// Its size in pixels; until it is read, the usual shape.
    pub fn size(&self) -> egui::Vec2 {
        self.texture
            .as_ref()
            .map_or(egui::vec2(16.0, 9.0), |texture| texture.size_vec2())
    }

    /// In the middle of `place`, as large as fits.
    pub fn paint(&self, ui: &egui::Ui, place: egui::Rect) {
        if let Some(texture) = &self.texture {
            let size = self.size();
            let scale = (place.width() / size.x).min(place.height() / size.y);
            let image = egui::Image::new(texture).corner_radius(CornerRadius::same(8));
            image.paint_at(ui, egui::Rect::from_center_size(place.center(), size * scale));
        }
    }
}

impl App {
    /// RimSaves' picture of the open save.
    pub fn load_save_picture(&mut self, ctx: &egui::Context) {
        let file = self.open_save().and_then(|s| s.picture.clone());
        self.load_picture(ctx, file, |app| &mut app.saves.picture);
    }

    /// The preview of the mod in the card's window.
    pub fn load_mod_picture(&mut self, ctx: &egui::Context, preview: Option<PathBuf>) {
        let file = preview.map(|path| (path, SystemTime::UNIX_EPOCH));
        self.load_picture(ctx, file, |app| &mut app.card_picture);
    }

    fn load_picture(
        &mut self,
        ctx: &egui::Context,
        file: Option<(PathBuf, SystemTime)>,
        of: fn(&mut Self) -> &mut Picture,
    ) {
        if of(self).file != file {
            let read = |path: PathBuf| {
                self.spawn_task(move || {
                    let limits = crate::workshop_browse::preview_limits();
                    let image = crate::workshop_browse::decode_preview(&std::fs::read(path).ok()?, 960, limits)?;
                    Some(crate::icon_cache::to_color_image(&image))
                })
            };
            let rx = file.clone().map(|(path, _)| read(path));
            *of(self) = Picture {
                file,
                rx,
                texture: None,
            };
        }
        if let Some(Ok(Some(image))) = take_finished(&mut of(self).rx) {
            of(self).texture = Some(ctx.load_texture("picture", image, egui::TextureOptions::LINEAR));
        }
    }
}
