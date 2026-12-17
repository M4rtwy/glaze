//! Pure dock geometry. All units are device independent pixels.

pub const ICON: f32 = 48.0;
pub const GAP: f32 = 6.0;
pub const PAD: f32 = 8.0;
pub const SEPARATOR: f32 = 12.0;
pub const MAGNIFY: f32 = 1.6;
pub const REACH: f32 = 130.0;
pub const PANEL_HEIGHT: f32 = ICON + PAD * 2.0 + 4.0;
pub const BOTTOM_MARGIN: f32 = 6.0;
pub const WINDOW_HEIGHT: f32 = ICON * MAGNIFY + PAD + BOTTOM_MARGIN + 36.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub x: f32,
    pub size: f32,
}

#[derive(Debug)]
pub struct Dock {
    pub panel_x: f32,
    pub panel_width: f32,
    pub slots: Vec<Slot>,
    pub separator_x: Option<f32>,
}

/// Width of the dock panel when nothing is hovered.
pub fn resting_width(count: usize, separator: bool) -> f32 {
    let icons = count as f32 * ICON + count.saturating_sub(1) as f32 * GAP;
    icons + PAD * 2.0 + if separator { SEPARATOR } else { 0.0 }
}

fn scale_at(distance: f32) -> f32 {
    if distance >= REACH {
        return 1.0;
    }
    let t = (distance / REACH * std::f32::consts::FRAC_PI_2).cos();
    1.0 + (MAGNIFY - 1.0) * t * t
}

/// Lays out `count` icons centred in `width`. `separator_before` is the index
/// of the first icon after the divider. `cursor` is the pointer x position.
pub fn dock(width: f32, count: usize, separator_before: Option<usize>, cursor: Option<f32>) -> Dock {
    let separator = separator_before.is_some_and(|i| i < count);
    let rest_x = (width - resting_width(count, separator)) / 2.0;

    // Sizes depend on the distance to the icon's resting centre, so the
    // layout does not jitter while icons move under the pointer.
    let mut x = rest_x + PAD;
    let mut sizes = Vec::with_capacity(count);
    for i in 0..count {
        if separator && separator_before == Some(i) {
            x += SEPARATOR;
        }
        let scale = cursor.map_or(1.0, |c| scale_at((c - (x + ICON / 2.0)).abs()));
        sizes.push(ICON * scale);
        x += ICON + GAP;
    }

    let extra: f32 = sizes.iter().map(|s| s - ICON).sum();
    let panel_width = resting_width(count, separator) + extra;
    let panel_x = (width - panel_width) / 2.0;
    let mut x = panel_x + PAD;
    let mut separator_x = None;
    let slots = sizes
        .into_iter()
        .enumerate()
        .map(|(i, size)| {
            if separator && separator_before == Some(i) {
                separator_x = Some(x + SEPARATOR / 2.0 - GAP / 2.0);
                x += SEPARATOR;
            }
            let slot = Slot { x, size };
            x += size + GAP;
            slot
        })
        .collect();

    Dock { panel_x, panel_width, slots, separator_x }
}

impl Dock {
    pub fn hit(&self, x: f32) -> Option<usize> {
        self.slots.iter().position(|s| x >= s.x - GAP / 2.0 && x < s.x + s.size + GAP / 2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resting_dock_is_centred() {
        let d = dock(1000.0, 4, None, None);
        assert_eq!(d.panel_width, resting_width(4, false));
        assert!((d.panel_x * 2.0 + d.panel_width - 1000.0).abs() < 0.01);
        assert!(d.slots.iter().all(|s| s.size == ICON));
    }

    #[test]
    fn hovered_icon_grows_the_most() {
        let rest = dock(1000.0, 5, None, None);
        let centre = rest.slots[2].x + ICON / 2.0;
        let d = dock(1000.0, 5, None, Some(centre));
        assert!((d.slots[2].size - ICON * MAGNIFY).abs() < 0.01);
        assert!(d.slots[1].size > ICON && d.slots[1].size < d.slots[2].size);
        assert!(d.panel_width > rest.panel_width);
    }

    #[test]
    fn separator_adds_space_and_hit_test_skips_it() {
        let d = dock(1000.0, 3, Some(2), None);
        let sep = d.separator_x.unwrap();
        assert!(sep > d.slots[1].x + ICON && sep < d.slots[2].x);
        assert_eq!(d.hit(d.slots[2].x + 1.0), Some(2));
        assert_eq!(d.hit(0.0), None);
    }

    #[test]
    fn empty_dock_does_not_panic() {
        assert!(dock(800.0, 0, Some(0), Some(10.0)).slots.is_empty());
    }
}
