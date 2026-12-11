#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

use std::path::PathBuf;

use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::WebViewBuilder;

#[cfg(windows)]
mod win;

const SPOTIFY_URL: &str = "https://open.spotify.com";

// Spotify's player refuses some embedded/unknown browsers, so present as a modern desktop browser.
#[cfg(target_os = "windows")]
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36 Edg/124.0.0.0";
#[cfg(target_os = "macos")]
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
    (KHTML, like Gecko) Version/17.4 Safari/605.1.15";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

/// Hosts the app is allowed to navigate to inside the window.
/// Everything else (e.g. external links) is blocked.
fn is_allowed(url: &str) -> bool {
    const ALLOWED: [&str; 6] = [
        "spotify.com",
        "spotifycdn.com",
        "scdn.co",
        "spotify.net",
        "recaptcha.net",
        "google.com", // login captcha / Google sign-in
    ];
    // Restrict in-app navigation to HTTPS and compare the hostname itself.
    // This rejects user-info tricks and lookalike domains.
    let rest = match url.strip_prefix("https://") {
        Some(rest) => rest,
        None => return false,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = authority
        .rsplit_once(':')
        .map(|(host, _port)| host)
        .unwrap_or(authority)
        .to_ascii_lowercase();
    ALLOWED
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// Persistent profile dir so you stay logged in between launches.
fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("spotify-rs");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Render strings as a JS array literal, safely escaped.
fn js_array<I: IntoIterator<Item = String>>(items: I) -> String {
    let mut out = String::from("[");
    for (i, it) in items.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        for c in it.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' | '\r' => out.push(' '),
                '<' => out.push_str("\\u003c"),
                c => out.push(c),
            }
        }
        out.push('"');
    }
    out.push(']');
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_requires_an_allowed_https_host() {
        assert!(is_allowed("https://open.spotify.com/"));
        assert!(is_allowed("https://accounts.google.com/"));
        assert!(is_allowed("https://spotify.com:443/"));
        assert!(!is_allowed("http://spotify.com/"));
        assert!(!is_allowed("https://spotify.com.evil.example/"));
        assert!(!is_allowed("https://spotify.com@evil.example/"));
    }

    #[test]
    fn escapes_js() {
        assert_eq!(js_array(["a\"b</script>".to_string()]), "[\"a\\\"b\\u003c/script>\"]");
    }
}

const APP_ICON_RGBA: &[u8] = include_bytes!("../assets/icon_128.rgba");

fn app_icon() -> tao::window::Icon {
    tao::window::Icon::from_rgba(APP_ICON_RGBA.to_vec(), 128, 128).expect("bad icon data")
}

fn main() -> wry::Result<()> {
    #[cfg(windows)]
    {
        run_windows()
    }
    #[cfg(not(windows))]
    {
        run_other()
    }
}

// ---------------------------------------------------------------------------
// Linux / macOS: native window decorations, single webview.
// ---------------------------------------------------------------------------
#[cfg(not(windows))]
fn run_other() -> wry::Result<()> {
    let event_loop = EventLoopBuilder::new().build();

    let window = WindowBuilder::new()
        .with_title("Spotify")
        .with_window_icon(Some(app_icon()))
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_min_inner_size(LogicalSize::new(800.0, 500.0))
        .build(&event_loop)
        .expect("failed to create window");

    let data = data_dir();
    let mut web_context = wry::WebContext::new(Some(data));

    let builder = WebViewBuilder::with_web_context(&mut web_context)
        .with_url(SPOTIFY_URL)
        .with_user_agent(USER_AGENT)
        .with_autoplay(true)
        .with_navigation_handler(|url| {
            let ok = is_allowed(&url);
            if !ok {
                eprintln!("blocked navigation: {url}");
            }
            ok
        })
        .with_new_window_req_handler(|_url| false);

    #[cfg(target_os = "macos")]
    let _webview = builder.build(&window)?;

    #[cfg(not(target_os = "macos"))]
    let _webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().expect("no gtk vbox");
        builder.build_gtk(vbox)?
    };

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
    });
}

// ---------------------------------------------------------------------------
// Windows: frameless window = custom header webview + Spotify webview,
// plus taskbar thumbnail buttons.
// ---------------------------------------------------------------------------
#[cfg(windows)]
const HEADER_HTML: &str = include_str!("../assets/header.html");
#[cfg(windows)]
const HEADER_H: f64 = 36.0;

/// Runs inside the Spotify page: reports play state to the app and adds
/// invisible edge grips so the frameless window can be resized.
#[cfg(windows)]
const APP_JS: &str = r##"(() => {
  if (window.__spotifyRsApp) return;
  window.__spotifyRsApp = true;
  const post = (m) => { try { window.ipc.postMessage(m); } catch (e) {} };

  let last = null;
  setInterval(() => {
    let playing = false;
    document.querySelectorAll("audio,video").forEach((m) => {
      if (!m.paused && !m.ended) playing = true;
    });
    if (playing !== last) { last = playing; post(playing ? "playing:1" : "playing:0"); }
  }, 500);

  const grip = (css, dir, cur) => {
    const d = document.createElement("div");
    d.style.cssText = "position:fixed;z-index:2147483647;" + css + ";cursor:" + cur;
    d.addEventListener("mousedown", (e) => {
      if (e.button === 0) { e.preventDefault(); post("resize:" + dir); }
    });
    document.documentElement.appendChild(d);
  };
  const addGrips = () => {
    grip("left:0;top:0;bottom:8px;width:3px", "W", "ew-resize");
    grip("right:0;top:0;bottom:8px;width:3px", "E", "ew-resize");
    grip("left:8px;right:8px;bottom:0;height:3px", "S", "ns-resize");
    grip("left:0;bottom:0;width:8px;height:8px", "SW", "nesw-resize");
    grip("right:0;bottom:0;width:8px;height:8px", "SE", "nwse-resize");
  };
  if (document.documentElement) addGrips();
  else document.addEventListener("DOMContentLoaded", addGrips);
})();"##;

#[cfg(windows)]
fn run_windows() -> wry::Result<()> {
    use std::time::{Duration, Instant};
    use tao::{
        event::StartCause,
        platform::windows::{WindowBuilderExtWindows, WindowExtWindows},
        window::Window,
    };
    use win::{ThumbBar, UserEvent};
    use wry::{
        dpi::{PhysicalPosition, PhysicalSize},
        Rect, WebView,
    };

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    *win::PROXY.lock().unwrap() = Some(event_loop.create_proxy());

    let icon = app_icon();
    let window = WindowBuilder::new()
        .with_title("Spotify")
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_window_icon(Some(icon.clone()))
        .with_taskbar_icon(Some(icon))
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_min_inner_size(LogicalSize::new(800.0, 500.0))
        .build(&event_loop)
        .expect("failed to create window");

    let data = data_dir();
    let mut web_context = wry::WebContext::new(Some(data.clone()));

    let layout = |window: &Window, header: &WebView, spotify: &WebView| {
        let size = window.inner_size();
        let h = ((HEADER_H * window.scale_factor()).round() as u32).min(size.height);
        let _ = header.set_bounds(Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(size.width, h).into(),
        });
        let _ = spotify.set_bounds(Rect {
            position: PhysicalPosition::new(0, h as i32).into(),
            size: PhysicalSize::new(size.width, size.height - h).into(),
        });
    };

    let proxy = event_loop.create_proxy();
    let title_proxy = event_loop.create_proxy();
    let ipc = move |req: wry::http::Request<String>| {
        if let Some(ev) = win::parse_ipc(req.body()) {
            let _ = proxy.send_event(ev);
        }
    };

    let header = WebViewBuilder::with_web_context(&mut web_context)
        .with_html(HEADER_HTML)
        .with_background_color((0, 0, 0, 255))
        .with_ipc_handler(ipc.clone())
        .build_as_child(&window)?;

    let spotify = WebViewBuilder::with_web_context(&mut web_context)
        .with_url(SPOTIFY_URL)
        .with_user_agent(USER_AGENT)
        .with_autoplay(true)
        .with_background_color((18, 18, 18, 255))
        .with_initialization_script(APP_JS)
        .with_ipc_handler(ipc)
        .with_document_title_changed_handler(move |t| {
            let _ = title_proxy.send_event(UserEvent::Title(win::pretty_title(&t)));
        })
        .with_navigation_handler(|url| {
            let ok = is_allowed(&url);
            if !ok {
                eprintln!("blocked navigation: {url}");
            }
            ok
        })
        .with_new_window_req_handler(|_url| false)
        .build_as_child(&window)?;

    layout(&window, &header, &spotify);
    let _ = spotify.focus();

    win::install_subclass(window.hwnd());
    let mut thumb = ThumbBar::new(window.hwnd());
    let mut playing = false;
    let mut attempts = 0u32;
    let mut current_title = String::from("Spotify");

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let mut exit = false;

        match event {
            // The taskbar button may not exist yet at startup, so retry briefly.
            Event::NewEvents(StartCause::Init)
            | Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                if let Some(t) = thumb.as_mut() {
                    if t.try_add() {
                        t.set_playing(playing);
                    } else {
                        attempts += 1;
                    }
                }
            }
            Event::WindowEvent { event: wev, .. } => match wev {
                WindowEvent::CloseRequested => exit = true,
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    layout(&window, &header, &spotify)
                }
                _ => {}
            },
            Event::UserEvent(ev) => match ev {
                UserEvent::Drag => {
                    let _ = window.drag_window();
                }
                UserEvent::Resize(dir) => {
                    let _ = window.drag_resize_window(dir);
                }
                UserEvent::Minimize => window.set_minimized(true),
                UserEvent::ToggleMaximize => window.set_maximized(!window.is_maximized()),
                UserEvent::Close => exit = true,
                UserEvent::Back => {
                    let _ = spotify.evaluate_script("history.back()");
                }
                UserEvent::Forward => {
                    let _ = spotify.evaluate_script("history.forward()");
                }
                UserEvent::Reload => {
                    let _ = spotify.evaluate_script("location.reload()");
                }
                UserEvent::Media(cmd) => {
                    let _ = spotify.evaluate_script(win::media_js(cmd));
                }
                UserEvent::Playing(p) => {
                    playing = p;
                    if let Some(t) = thumb.as_ref() {
                        t.set_playing(p);
                    }
                }
                UserEvent::Title(t) => {
                    if t != current_title {
                        window.set_title(&t);
                        let lit = js_array([t.clone()]);
                        let _ = header.evaluate_script(&format!(
                            "document.getElementById('title').textContent={}[0]",
                            lit
                        ));
                        current_title = t;
                    }
                }
                UserEvent::TaskbarButtonCreated => {
                    if let Some(t) = thumb.as_mut() {
                        if t.try_add() {
                            t.set_playing(playing);
                        }
                    }
                }
            },
            _ => {}
        }

        if exit {
            *control_flow = ControlFlow::Exit;
        } else if let Some(t) = thumb.as_ref() {
            if !t.is_added() && attempts < 80 {
                *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(250));
            }
        }
    });
}
