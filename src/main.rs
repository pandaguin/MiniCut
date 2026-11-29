mod app;
mod controls;
mod dialogs;
mod display;
mod styles;
mod theme;
fn app_icon() -> eframe::egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../resources/MiniCut-runtime.png"))
        .expect("The bundled MiniCut icon must be a valid PNG")
}
fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("MiniCut")
            // MiniCut draws its own black title bar (with the project name) under the
            // window buttons.
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
            .with_icon(app_icon())
            .with_inner_size([1320.0, 850.0])
            .with_min_inner_size([1000.0, 700.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "MiniCut",
        options,
        Box::new(|cc| Ok(Box::new(app::MiniCut::new(cc)))),
    )
}

#[cfg(test)]
mod icon_tests {
    #[test]
    fn runtime_icon_matches_the_packaged_mac_icon() {
        let icon = super::app_icon();
        assert_eq!((icon.width, icon.height), (512, 512));
        assert_eq!(icon.rgba.len(), 512 * 512 * 4);
        let icns = include_bytes!("../resources/MiniCut.icns");
        assert_eq!(&icns[..4], b"icns");
        let mut offset = 8;
        let mut found = false;
        while offset + 8 <= icns.len() {
            let length =
                u32::from_be_bytes(icns[offset + 4..offset + 8].try_into().unwrap()) as usize;
            assert!(length >= 8 && offset + length <= icns.len());
            if &icns[offset..offset + 4] == b"ic14" {
                assert_eq!(
                    &icns[offset + 8..offset + length],
                    include_bytes!("../resources/MiniCut-runtime.png")
                );
                found = true;
            }
            offset += length;
        }
        assert!(found);
    }
}
