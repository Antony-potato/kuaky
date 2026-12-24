// En Windows, la versión release no abre una consola junto a la ventana.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions_panel;
mod agent_history;
mod agent_status;
mod agent_tasks;
mod agents;
mod app;
mod app_icon;
mod canvas_view;
#[cfg(feature = "screenshot")]
mod capture;
mod chat_view;
mod claude_updates;
mod conflict_view;
mod diff_view;
mod file_tree;
mod file_view;
mod graph_view;
mod home;
mod icons;
mod lines;
mod lsp;
mod memory;
mod motion;
mod project;
mod pr_view;
mod preview_view;
mod palette;
mod poster;
mod quick_open;
mod review_view;
mod search_view;
mod settings;
mod state;
mod style;
mod terminal_view;
mod updater;
mod webview;
mod welcome;
mod theme;

use gpui_kit::component::TitleBar;
use gpui_kit::*;

fn main() {
    // `kuaky mcp`: herramientas para los agentes de los chats (las lanza el
    // agente). Antes que nada más: su salida estándar es el protocolo.
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        if let Err(err) = kuaky_mcp::serve_stdio() {
            eprintln!("kuaky mcp: {err}");
            std::process::exit(1);
        }
        return;
    }
    // Si kuaky se abrió desde una sesión de Claude Code, no heredar sus marcas:
    // los agentes que se abren aquí deben comportarse como en tu terminal.
    // Se hace antes de crear cualquier hilo.
    for (key, _) in std::env::vars_os() {
        let k = key.to_string_lossy();
        if k == "CLAUDECODE" || k.starts_with("CLAUDE_CODE_") {
            // SAFETY: todavía no hay otros hilos leyendo el entorno.
            unsafe { std::env::remove_var(&key) };
        }
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "kuaky=info,kuaky_usage=info".into()),
        )
        .init();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            state::init(cx);
            theme::init(cx);
            app_icon::init(cx);
            app::init(cx);
            project::init(cx);
            chat_view::init(cx);
            file_view::init(cx);

            let mut options = TitleBar::window_options();
            // KUAKY_WINDOW_SIZE=1360x1700 sirve para capturas de desarrollo.
            let (w, h) = std::env::var("KUAKY_WINDOW_SIZE")
                .ok()
                .and_then(|v| {
                    let (w, h) = v.split_once('x')?;
                    Some((w.parse().ok()?, h.parse().ok()?))
                })
                .unwrap_or((1360., 900.));
            options.window_bounds = Some(WindowBounds::centered(None, size(px(w), px(h)), cx));
            // Capturas de desarrollo: ventana fuera de la pantalla y sin robar el
            // foco, para no interrumpir a quien esté usando la Mac.
            let capture = cfg!(feature = "screenshot") && std::env::var_os("KUAKY_SCREENSHOT").is_some();
            if capture {
                options.window_bounds = Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(-30000.), px(-30000.)),
                    size: size(px(w), px(h)),
                }));
                options.focus = false;
                options.show = true;
            }
            options.window_min_size = Some(size(px(960.), px(640.)));
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| app::KuakyApp::new(window, cx)))
                .expect("no se pudo abrir la ventana");
            if !capture {
                cx.activate(true);
            }
        });
}
