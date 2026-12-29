//! A page drawn without a window, for tests: what it shows and what the mouse does there.

use eframe::egui::{self, vec2, Pos2, Rect, Ui};

use crate::ui_prefs::{UiFont, UiPrefs};

pub struct Screen {
    ctx: egui::Context,
    rect: Rect,
    /// The texts of the last frame, and where each one can be seen.
    texts: Vec<(String, Rect, Rect)>,
    /// Keys held, and the mouse button: the left one unless said otherwise.
    pub held: egui::Modifiers,
    pub button: egui::PointerButton,
}

impl Screen {
    /// `text_scale`: the text size of the settings, 1.0 to 1.5. The font is the widest one.
    pub fn new(width: f32, height: f32, text_scale: f32) -> Self {
        let ctx = egui::Context::default();
        let prefs = UiPrefs {
            font: UiFont::Montserrat,
            text_scale,
            ..Default::default()
        };
        crate::fonts::setup_custom_fonts(&ctx, &prefs);
        Self {
            ctx,
            rect: Rect::from_min_size(Pos2::ZERO, vec2(width, height)),
            texts: Vec::new(),
            held: egui::Modifiers::NONE,
            button: egui::PointerButton::Primary,
        }
    }

    fn frames(&mut self, events: Vec<egui::Event>, mut page: impl FnMut(&mut Ui)) {
        // The second frame shows what the first one changed.
        for events in [events, Vec::new()] {
            let input = egui::RawInput {
                screen_rect: Some(self.rect),
                events,
                ..Default::default()
            };
            let mut output = self.ctx.run_ui(input, &mut page);
            output.textures_delta.clear();
            let text = |shape: &egui::epaint::ClippedShape| match &shape.shape {
                egui::Shape::Text(t) if !t.galley.text().is_empty() => {
                    let text = t.galley.text().to_string();
                    Some((text, t.visual_bounding_rect(), shape.clip_rect))
                }
                _ => None,
            };
            self.texts = output.shapes.iter().filter_map(text).collect();
        }
    }

    pub fn draw(&mut self, page: impl FnMut(&mut Ui)) {
        self.frames(Vec::new(), page);
    }

    /// Moves the mouse here; `pressed`: its button goes down or up there.
    pub fn mouse(&mut self, at: Pos2, pressed: Option<bool>, page: impl FnMut(&mut Ui)) {
        let mut events = vec![egui::Event::ModifiersChanged(self.held), egui::Event::PointerMoved(at)];
        events.extend(pressed.map(|pressed| egui::Event::PointerButton {
            pos: at,
            button: self.button,
            pressed,
            modifiers: self.held,
        }));
        self.frames(events, page);
    }

    pub fn click(&mut self, at: Pos2, mut page: impl FnMut(&mut Ui)) {
        self.mouse(at, Some(true), &mut page);
        self.mouse(at, Some(false), page);
    }

    pub fn key(&mut self, key: egui::Key, page: impl FnMut(&mut Ui)) {
        let event = egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        self.frames(vec![event], page);
    }

    /// Types into the field that has the cursor.
    pub fn write(&mut self, text: &str, page: impl FnMut(&mut Ui)) {
        self.frames(vec![egui::Event::Text(text.into())], page);
    }

    /// Where the text that begins like this is.
    pub fn text(&self, start: &str) -> Rect {
        let found = self.texts.iter().find(|(text, ..)| text.starts_with(start));
        let all = || self.texts.iter().map(|(text, ..)| text.as_str()).collect::<Vec<_>>();
        found.unwrap_or_else(|| panic!("no {start:?} in {:?}", all())).1
    }

    /// Like `text`, the one drawn last: on top.
    pub fn last_text(&self, start: &str) -> Rect {
        let found = self.texts.iter().rev().find(|(text, ..)| text.starts_with(start));
        found.unwrap_or_else(|| panic!("no {start:?}")).1
    }

    pub fn shows(&self, start: &str) -> bool {
        self.texts.iter().any(|(text, ..)| text.starts_with(start))
    }

    /// Texts that can't be read: they run over the side of what holds them, or over another one.
    pub fn unreadable(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut seen: Vec<(&str, Rect)> = Vec::new();
        for (text, rect, clip) in &self.texts {
            let clip = clip.intersect(self.rect);
            let sides = clip.x_range().expand(1.0);
            // Scrolled away: not there at all.
            let shown = rect.intersect(clip).shrink(1.0);
            if !clip.y_range().intersects(rect.y_range()) || shown.height() <= 0.0 {
                continue;
            }
            if !(sides.contains(rect.left()) && sides.contains(rect.right())) {
                found.push(format!("{text:?} is cut off"));
            }
            let under = seen.iter().filter(|(_, other)| other.intersects(shown));
            found.extend(under.map(|(other, _)| format!("{text:?} is over {other:?}")));
            seen.push((text, shown));
        }
        found
    }
}
