//! Positions are in output pixels. Scale and the notice's wrapping width
//! go to the same layout that measured the picture.

use larp_overlay::Notice;

// Keep the smallest HUD body text
// at 11 pixels when possible, including at reduced user zoom.
const HUD_SCALE: f32 = 0.64;
const MIN_TEXT_SCALE: f32 = 11.0 / 13.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fit {
    pub x: u32,
    pub y: u32,
    pub scale: f32,
    pub most: f32,
}

pub(super) fn notice((width, height): (u32, u32), view: &Notice) -> Option<Fit> {
    let unit = height as f32 / 720.0;
    let pad = (13.0 * unit).round().max(1.0) as u32;
    let right = width.checked_sub(pad)?;
    let bottom = height.checked_sub(pad / 2)?;
    if pad >= right || pad >= bottom {
        return None;
    }
    let available = (right - pad) as f32;
    let mut scale = (HUD_SCALE * unit).max(MIN_TEXT_SCALE).min(available / 320.0);
    while scale >= 0.5 {
        let most = available / scale;
        let size = view.size(most);
        let w = (size.width * scale).round() as u32;
        let h = (size.height * scale).round() as u32;
        if w <= right - pad && h <= bottom - pad {
            let x = ((width - w) / 2).clamp(pad, right - w);
            return Some(Fit { x, y: pad, scale, most });
        }
        if scale == 0.5 {
            break;
        }
        let limit = (available / size.width).min((bottom - pad) as f32 / size.height);
        scale = limit.min(scale - 0.001).max(0.5);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_sizes_at_common_outputs() {
        let progress = Notice::Progress {
            headline: "Preparing shaders".into(), detail: None, done: Some((1, 2)), warning: None,
        };
        for (output, banner) in [((1920, 1080), (384, 86)), ((2560, 1440), (512, 115)), ((3840, 2160), (768, 173))] {
            let fit = notice(output, &progress).unwrap();
            let size = progress.size(fit.most);
            assert_eq!(((size.width * fit.scale).round() as u32, (size.height * fit.scale).round() as u32), banner);
        }
    }

    #[test]
    fn empty_and_extreme_outputs_stay_bounded() {
        let view = Notice::Progress {
            headline: "Checking shaders".into(), detail: None, done: None, warning: None,
        };
        for output in [(0, 0), (0, 720), (1280, 0), (1, 16384), (16384, 1)] {
            assert!(notice(output, &view).is_none());
        }
    }
}
