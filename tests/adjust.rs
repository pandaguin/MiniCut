use minicut::{media, model::Effects};
use std::process::Command;

/// A 64×36 mid-gray frame through the clip's picture filter, as RGB.
fn render(effects: &Effects) -> Vec<u8> {
    let out = Command::new(media::tool("ffmpeg"))
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x808080:s=64x36:d=1,format=yuv420p",
        ])
        .args(["-vf", &effects.video_filter(), "-frames:v", "1"])
        .args(["-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
fn level(rgb: &[u8], x: usize, y: usize) -> f32 {
    let i = (y * 64 + x) * 3;
    (rgb[i] as f32 + rgb[i + 1] as f32 + rgb[i + 2] as f32) / 3.0
}

/// Exposure, vignette, sharpen and noise reduction change the picture as their names say.
#[test]
fn new_picture_adjustments_render() {
    let plain = render(&Effects::default());
    let center = level(&plain, 32, 18);
    let brighter = render(&Effects {
        exposure: 1.0,
        ..Default::default()
    });
    let darker = render(&Effects {
        exposure: -1.0,
        ..Default::default()
    });
    assert!(
        level(&brighter, 32, 18) > center + 40.0,
        "{center} -> {}",
        level(&brighter, 32, 18)
    );
    assert!(level(&darker, 32, 18) < center - 30.0);
    let vignette = render(&Effects {
        vignette: 1.0,
        ..Default::default()
    });
    assert!(level(&vignette, 1, 1) < level(&vignette, 32, 18) - 30.0);
    assert!((level(&vignette, 32, 18) - center).abs() < 12.0);
    // Sharpening and noise reduction leave a flat gray flat.
    let cleaned = render(&Effects {
        sharpen: 1.0,
        denoise: 1.0,
        ..Default::default()
    });
    assert!((level(&cleaned, 32, 18) - center).abs() < 3.0);
}
