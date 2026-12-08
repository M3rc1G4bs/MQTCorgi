#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use mqttcorgi::core::mqtt_actor::MqttRuntime;
use mqttcorgi::theme::corgi_dark::CorgiDarkTheme;
use mqttcorgi::theme::Theme;
use mqttcorgi::ui::MqtCorgiApp;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let rt_handle = rt.handle().clone();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1320.0, 820.0])
            .with_min_inner_size([960.0, 620.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "MQTCorgi",
        native_options,
        Box::new(move |cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            let theme = CorgiDarkTheme;
            theme.apply(&cc.egui_ctx);
            let runtime = MqttRuntime::start(&rt_handle, cc.egui_ctx.clone());
            Ok(Box::new(MqtCorgiApp::new(runtime, theme.palette())))
        }),
    )?;

    drop(rt);
    Ok(())
}
