//! Where the floating assistant window was left. Only a rectangle is stored, nothing else.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Physical pixels, as the window system reports them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

pub const MIN_WIDTH: u32 = 320;
pub const MIN_HEIGHT: u32 = 280;
/// How much of the window must stay on a screen for the title bar to be reachable.
const REACHABLE: (i64, i64) = (96, 48);

impl Geometry {
    fn right(&self) -> i64 {
        i64::from(self.x) + i64::from(self.width)
    }

    fn bottom(&self) -> i64 {
        i64::from(self.y) + i64::from(self.height)
    }

    /// The part of this rectangle that lies on `screen`.
    fn overlap(&self, screen: &Self) -> (i64, i64) {
        let width = self.right().min(screen.right()) - i64::from(self.x).max(i64::from(screen.x));
        let height =
            self.bottom().min(screen.bottom()) - i64::from(self.y).max(i64::from(screen.y));
        (width, height)
    }
}

/// The saved rectangle, adjusted to the screens that exist now, or None when it can not be
/// reached any more (a monitor was unplugged) and the window should open in its default place.
pub fn usable(saved: Geometry, screens: &[Geometry]) -> Option<Geometry> {
    let largest = screens
        .iter()
        .max_by_key(|screen| u64::from(screen.width) * u64::from(screen.height))?;
    let fitted = Geometry {
        width: saved.width.clamp(MIN_WIDTH, largest.width.max(MIN_WIDTH)),
        height: saved
            .height
            .clamp(MIN_HEIGHT, largest.height.max(MIN_HEIGHT)),
        ..saved
    };
    screens
        .iter()
        .any(|screen| {
            let (width, height) = fitted.overlap(screen);
            width >= REACHABLE.0 && height >= REACHABLE.1
        })
        .then_some(fitted)
}

/// The window centred on `screen`, as large as it was but never larger than the screen.
pub fn centered_on(screen: Geometry, width: u32, height: u32) -> Geometry {
    let width = width.clamp(MIN_WIDTH, screen.width.max(MIN_WIDTH));
    let height = height.clamp(MIN_HEIGHT, screen.height.max(MIN_HEIGHT));
    Geometry {
        x: screen.x + (i64::from(screen.width) - i64::from(width)) as i32 / 2,
        y: screen.y + (i64::from(screen.height) - i64::from(height)) as i32 / 2,
        width,
        height,
    }
}

pub fn load(file: &Path) -> Option<Geometry> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

pub fn save(file: &Path, geometry: Geometry) {
    // A window position is not worth an error: the next open simply uses the default place.
    if let Ok(bytes) = serde_json::to_vec(&geometry) {
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(file, bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Geometry = Geometry {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    const SECOND: Geometry = Geometry {
        x: 1920,
        y: 0,
        width: 1280,
        height: 1024,
    };

    fn at(x: i32, y: i32, width: u32, height: u32) -> Geometry {
        Geometry {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_window_on_a_screen_is_restored_as_it_was() {
        assert_eq!(
            usable(at(100, 120, 480, 510), &[SCREEN]),
            Some(at(100, 120, 480, 510))
        );
        assert_eq!(
            usable(at(2000, 40, 480, 510), &[SCREEN, SECOND]),
            Some(at(2000, 40, 480, 510))
        );
    }

    #[test]
    fn a_window_sent_to_a_monitor_is_centred_on_it_and_fits_it() {
        assert_eq!(centered_on(SECOND, 480, 560), at(2320, 232, 480, 560));
        // Too large for the screen: reduced to it. Too small: raised to the minimum.
        assert_eq!(centered_on(SECOND, 5000, 5000), at(1920, 0, 1280, 1024));
        assert_eq!(
            centered_on(SCREEN, 10, 10),
            at(800, 400, MIN_WIDTH, MIN_HEIGHT)
        );
        assert!(usable(centered_on(SECOND, 480, 560), &[SCREEN, SECOND]).is_some());
    }

    #[test]
    fn a_window_on_a_monitor_that_is_gone_is_not_restored() {
        assert_eq!(usable(at(2000, 40, 480, 510), &[SCREEN]), None);
        assert_eq!(usable(at(-32000, -32000, 480, 510), &[SCREEN]), None);
        assert_eq!(usable(at(100, 100, 480, 510), &[]), None);
    }

    #[test]
    fn a_window_barely_on_screen_is_not_restored_but_one_with_a_reachable_edge_is() {
        assert_eq!(
            usable(at(1900, 40, 480, 510), &[SCREEN]),
            None,
            "only 20 px visible"
        );
        assert!(usable(at(1800, 40, 480, 510), &[SCREEN]).is_some());
        assert_eq!(usable(at(100, 1070, 480, 510), &[SCREEN]), None);
    }

    #[test]
    fn sizes_are_kept_between_the_minimum_and_the_largest_screen() {
        let tiny = usable(at(10, 10, 5, 5), &[SCREEN]).unwrap();
        assert_eq!((tiny.width, tiny.height), (MIN_WIDTH, MIN_HEIGHT));
        let huge = usable(at(0, 0, 9000, 9000), &[SCREEN]).unwrap();
        assert_eq!((huge.width, huge.height), (1920, 1080));
    }

    #[test]
    fn the_file_round_trips_and_garbage_is_ignored() {
        let folder = std::env::temp_dir().join(format!("vozvi-floating-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("floating-window.json");
        assert_eq!(load(&file), None);
        save(&file, at(5, 6, 700, 800));
        assert_eq!(load(&file), Some(at(5, 6, 700, 800)));
        std::fs::write(&file, b"not json").unwrap();
        assert_eq!(load(&file), None);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
