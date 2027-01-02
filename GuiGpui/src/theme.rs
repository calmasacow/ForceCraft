//! The colours of the window, each for the dark and the light theme, and the
//! choice between them. The choice is one word in an owner-only file.

use crate::history;
use gpui::{App, Rgba, WindowAppearance};
use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// A colour: on dark, on light.
#[derive(Clone, Copy)]
pub struct Tone(u32, u32);

pub const BACKGROUND: Tone = Tone(0x14171c, 0xffffff);
pub const PANEL: Tone = Tone(0x1b1f26, 0xf0f2f5);
pub const STRIPE: Tone = Tone(0x181c22, 0xf7f8fa);
pub const HOVER: Tone = Tone(0x262c36, 0xe4e8ee);
pub const BORDER: Tone = Tone(0x2e3540, 0xb9c1cc);
pub const TEXT: Tone = Tone(0xe4e8ee, 0x1b2027);
pub const MUTED: Tone = Tone(0x9aa5b4, 0x505b69);
pub const ACCENT: Tone = Tone(0x7cc4ff, 0x0b559c);
pub const ADDED: Tone = Tone(0x8fdc9a, 0x17622d);
pub const ERROR: Tone = Tone(0xff9b8f, 0xa8231b);
pub const SELECTION: Tone = Tone(0x2f5578, 0xc4def7);

/// Of the whole program, as it has one window.
static LIGHT: AtomicBool = AtomicBool::new(false);

/// The colour in the present theme.
pub fn rgb(tone: Tone) -> Rgba {
    gpui::rgb(match LIGHT.load(Ordering::Relaxed) {
        true => tone.1,
        false => tone.0,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
}

impl Theme {
    pub fn word(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::System => "system",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::System,
            Self::System => Self::Dark,
        }
    }

    fn is_light(self, system: WindowAppearance) -> bool {
        let bright = matches!(
            system,
            WindowAppearance::Light | WindowAppearance::VibrantLight
        );
        self == Self::Light || (self == Self::System && bright)
    }

    /// Draws everything in this theme from now on.
    pub fn apply(self, system: WindowAppearance, cx: &mut App) {
        let light = self.is_light(system);
        if LIGHT.swap(light, Ordering::Relaxed) != light {
            cx.refresh_windows();
        }
    }

    /// The choice of the last time. Anything that cannot be read is the usual one.
    pub fn load(path: &Path) -> Self {
        let all = [Self::Dark, Self::Light, Self::System];
        // Opening a pipe could block.
        let small = std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() < 64);
        let text = small.then(|| std::fs::read_to_string(path).unwrap_or_default());
        all.into_iter()
            .find(|theme| text.as_deref().map(str::trim) == Some(theme.word()))
            .unwrap_or_default()
    }

    /// Keeps the choice. Blocks on the disk, for one word.
    pub fn save(self, path: &Path) -> Result<(), String> {
        if !path.is_absolute() {
            return Err("No home directory to keep the theme in".into());
        }
        match std::fs::symlink_metadata(path) {
            Ok(meta) if !meta.is_file() => {
                return Err(format!("{} is not a plain file", path.display()))
            }
            Err(e) if e.kind() != ErrorKind::NotFound => {
                return Err(format!("Cannot read {}: {e}", path.display()))
            }
            _ => {}
        }
        history::replace(path, self.word().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(color: u32) -> f64 {
        let part = |shift: u32| {
            let c = f64::from(color >> shift & 0xff) / 255.;
            match c <= 0.04045 {
                true => c / 12.92,
                false => ((c + 0.055) / 1.055).powf(2.4),
            }
        };
        0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (light(a) + 0.05, light(b) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_can_be_read_in_both_themes() {
        let under = [BACKGROUND, PANEL, STRIPE, HOVER];
        for (name, text) in [
            ("text", TEXT),
            ("muted", MUTED),
            ("accent", ACCENT),
            ("added", ADDED),
            ("error", ERROR),
        ] {
            for Tone(dark, light) in under {
                assert!(contrast(text.0, dark) >= 4.5, "{name} on {dark:06x}");
                assert!(contrast(text.1, light) >= 4.5, "{name} on {light:06x}");
            }
        }
        // Chosen rows, and the main button.
        for (text, under) in [(TEXT, SELECTION), (BACKGROUND, ACCENT)] {
            assert!(contrast(text.0, under.0) >= 4.5 && contrast(text.1, under.1) >= 4.5);
        }
        // On a chosen row, as large or second-rank text.
        for text in [MUTED, ACCENT, ADDED, ERROR] {
            let (dark, light) = (contrast(text.0, SELECTION.0), contrast(text.1, SELECTION.1));
            assert!(dark >= 3. && light >= 4.5, "{dark} {light}");
        }
    }

    #[test]
    fn only_the_system_theme_follows_the_system() {
        let (dark, light) = (WindowAppearance::Dark, WindowAppearance::Light);
        for (theme, on_dark, on_light) in [
            (Theme::Dark, false, false),
            (Theme::Light, true, true),
            (Theme::System, false, true),
        ] {
            assert_eq!(theme.is_light(dark), on_dark);
            assert_eq!(theme.is_light(light), on_light);
        }
    }

    #[test]
    fn the_choice_is_kept_and_nonsense_is_not_followed() {
        let dir = history::tests::Dir::new("theme");
        let path = dir.file();
        assert_eq!(Theme::load(&path), Theme::Dark);
        for theme in [Theme::Light, Theme::System, Theme::Dark] {
            theme.save(&path).unwrap();
            assert_eq!(Theme::load(&path), theme);
        }
        std::fs::write(&path, "light light").unwrap();
        assert_eq!(Theme::load(&path), Theme::Dark);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(Theme::Light.save(&path).is_err() && path.is_dir());
        assert!(Theme::Light.save(Path::new("")).is_err());
    }
}
