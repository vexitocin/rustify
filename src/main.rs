#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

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

#[derive(Debug, Clone)]
pub(crate) enum EqMessage {
    Open,
    Request,
    Set(String),
    State(String),
}

fn parse_eq_message(message: &str) -> Option<EqMessage> {
    Some(match message {
        "eq" => EqMessage::Open,
        "eq:request" => EqMessage::Request,
        other => {
            if let Some(setting) = other.strip_prefix("eq:set:") {
                EqMessage::Set(setting.to_string())
            } else if let Some(state) = other.strip_prefix("eq:state:") {
                EqMessage::State(state.to_string())
            } else {
                return None;
            }
        }
    })
}

const EQ_REQUEST_JS: &str = concat!(
    "(()=>{let n=0;",
    "const r=()=>{const e=window.__spotifyRsEqualizer;",
    "if(e){e.requestState();}else if(n++<100){setTimeout(r,100);}};",
    "r();})()"
);

fn eq_setting_script(setting: &str) -> String {
    let setting = js_string(setting);
    format!(
        "(()=>{{let n=0;const r=()=>{{const e=window.__spotifyRsEqualizer;if(e){{e.setSetting({setting});}}else if(n++<100){{setTimeout(r,100);}}}};r();}})()"
    )
}

#[cfg(target_os = "windows")]
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36 Edg/124.0.0.0";
#[cfg(target_os = "macos")]
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
    (KHTML, like Gecko) Version/17.4 Safari/605.1.15";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

fn is_allowed(url: &str) -> bool {
    const ALLOWED: [&str; 6] = [
        "spotify.com",
        "spotifycdn.com",
        "scdn.co",
        "spotify.net",
        "recaptcha.net",
        "google.com",
    ];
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

const DEFAULT_BLOCK: &[&str] = &[
    "spclient.wg.spotify.com/ads/",
    "spclient.wg.spotify.com/ad-logic/",
    "spclient.wg.spotify.com/gabo-receiver-service/",
    "/ads/v1/",
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "pagead2.",
    "adsafeprotected.com",
    "moatads.com",
    "scorecardresearch.com",
];

const DEFAULT_HIDE: &[&str] = &[
    ".main-leaderboardComponent-container",
    "[data-testid=\"leaderboard-ad\"]",
    "[data-testid=\"adslot\"]",
    "[data-testid=\"ad-slot\"]",
    "[data-testid=\"sponsored-banner\"]",
    ".sponsor-container",
    "[data-testid*=\"upsell\"]",
    "[data-testid*=\"upgrade\"]",
    "a[href*=\"/premium\"][data-testid=\"upgrade-button\"]",
    "a[href*=\"/premium\"]",
    "[data-testid=\"upgrade-button\"]",
    "button[title=\"Upgrade to Premium\"]",
    "button[aria-label=\"Upgrade to Premium\"]",
    "a[href=\"/download\"]",
    "[data-testid=\"cookie-policy-banner\"]",
    "#onetrust-consent-sdk",
];

fn parse_filters(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut block, mut hide) = (Vec::new(), Vec::new());
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('!') {
            continue;
        }
        if let Some(sel) = line.strip_prefix("##") {
            if !sel.is_empty() {
                hide.push(sel.to_string());
            }
        } else {
            let pat = line.trim_start_matches("||");
            if !pat.is_empty() {
                block.push(pat.to_string());
            }
        }
    }
    (block, hide)
}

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

fn js_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003c"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if c <= '\u{001f}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

const ADBLOCK_JS: &str = r##"(() => {
  if (window.__spotifyRsAdblock) return;
  window.__spotifyRsAdblock = true;
  const BLOCK = __BLOCK__;
  const HIDE = __HIDE__;

  const isBlocked = (u) => {
    try { u = String((u && u.url) || u); } catch (e) { return false; }
    return BLOCK.some((p) => u.includes(p));
  };

  const origFetch = window.fetch;
  window.fetch = function (input, init) {
    if (isBlocked(input)) return Promise.reject(new TypeError("Failed to fetch"));
    return origFetch.apply(this, arguments);
  };

  const origOpen = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function (method, url) {
    if (isBlocked(url)) {
      arguments[1] = "data:,";
    }
    return origOpen.apply(this, arguments);
  };

  if (navigator.sendBeacon) {
    const origBeacon = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = (url, data) => (isBlocked(url) ? true : origBeacon(url, data));
  }

  const AD_UI = [
    '[data-testid*="ad-"]',
    '[data-testid="ad-companion-card"]',
    '[data-testid="ad-companion-card-tagline"]',
    '[data-testid="ad-banner"]',
    '[data-testid="ad-slot"]',
    '[data-testid="adslot"]',
    '[data-testid="ad-label"]',
    '[data-testid="ad-message"]',
    '[data-testid*="sponsor"]',
    '[data-context-item-type="ad"]',
    '[aria-label*="advertisement" i]',
    '[aria-label*="sponsored" i]'
  ].join(",");
  const hookedStreamers = new WeakSet();
  const findAdStreamer = () => {
    const chunks = window.webpackChunkclient_web;
    if (!chunks || typeof chunks.push !== "function") return null;
    let webpackRequire;
    chunks.push([[`spotify-rs-${Date.now()}-${Math.random()}`], {}, (require) => {
      webpackRequire = require;
    }]);
    if (!webpackRequire?.c) return null;

    const visited = new WeakSet();
    let inspected = 0;
    const find = (value, depth) => {
      if ((!value || (typeof value !== "object" && typeof value !== "function")) ||
          visited.has(value) || depth > 8 || inspected >= 10000) return null;
      visited.add(value);
      inspected += 1;
      try {
        const streamer = value._streamer;
        if (typeof value.nextTrack === "function" &&
            typeof value.pause === "function" &&
            typeof value.resume === "function" &&
            typeof streamer?.on === "function" &&
            typeof streamer?._listPlayer?.next === "function") {
          return streamer;
        }
        for (const key of Object.keys(value).slice(0, 100)) {
          const descriptor = Object.getOwnPropertyDescriptor(value, key);
          if (!descriptor || !Object.hasOwn(descriptor, "value")) continue;
          const result = find(descriptor.value, depth + 1);
          if (result) return result;
        }
      } catch (error) {
        console.warn("rustify: could not inspect a player module", error);
      }
      return null;
    };

    for (const module of Object.values(webpackRequire.c)) {
      const streamer = find(module?.exports, 0);
      if (streamer) return streamer;
      if (inspected >= 10000) break;
    }
    return null;
  };
  const hookAdSkipping = () => {
    const streamer = findAdStreamer();
    if (!streamer || hookedStreamers.has(streamer)) return false;
    streamer.on("track_loaded", (event) => {
      const track = event?.data?.track;
      if (!track || !(
        track.isAd === true ||
        track.contentType === "AD" ||
        track.content_type === "AD" ||
        track.uri?.includes(":ad:")
      )) return;
      try {
        const result = streamer._listPlayer.next("trackdone");
        result?.catch?.((error) => {
          console.error("rustify: could not skip an audio ad", error);
        });
      } catch (error) {
        console.error("rustify: could not skip an audio ad", error);
      }
    });
    hookedStreamers.add(streamer);
    return true;
  };
  if (!hookAdSkipping()) {
    const discovery = setInterval(() => {
      if (hookAdSkipping()) clearInterval(discovery);
    }, 5000);
  }
  const AD_RATES = [16, 8, 4, 2];
  const mediaState = new Map();
  let adActive = false;

  const enforceAdRate = (media) => {
    let rate = AD_RATES[AD_RATES.length - 1];
    for (const candidate of AD_RATES) {
      try {
        media.playbackRate = candidate;
        if (media.playbackRate === candidate) {
          rate = candidate;
          break;
        }
      } catch (e) {}
    }
    try { media.defaultPlaybackRate = rate; } catch (e) {}
  };

  const trackMedia = (media) => {
    let state = mediaState.get(media);
    if (!state) {
      state = {
        muted: media.muted,
        playbackRate: media.playbackRate,
        defaultPlaybackRate: media.defaultPlaybackRate,
        rateHandler: null
      };
      mediaState.set(media, state);
    }
    if (!state.rateHandler) {
      state.rateHandler = () => {
        if (adActive) enforceAdRate(media);
      };
      media.addEventListener("ratechange", state.rateHandler);
    }
  };

  const updateAdPlayback = () => {
    let detected = false;
    try { detected = !!document.querySelector(AD_UI); } catch (e) {}
    if (detected) {
      adActive = true;
      document.querySelectorAll("audio,video").forEach((media) => {
        trackMedia(media);
        media.muted = true;
        enforceAdRate(media);
      });
    } else if (adActive) {
      adActive = false;
      mediaState.forEach((state, media) => {
        media.removeEventListener("ratechange", state.rateHandler);
        if (media.muted) media.muted = state.muted;
        if (AD_RATES.includes(media.playbackRate)) media.playbackRate = state.playbackRate;
        if (AD_RATES.includes(media.defaultPlaybackRate)) {
          media.defaultPlaybackRate = state.defaultPlaybackRate;
        }
      });
      mediaState.clear();
    }
  };

  let updateQueued = false;
  const queueAdUpdate = () => {
    if (updateQueued) return;
    updateQueued = true;
    setTimeout(() => {
      updateQueued = false;
      updateAdPlayback();
    }, 50);
  };
  new MutationObserver(queueAdUpdate).observe(document, {
    attributes: true,
    childList: true,
    subtree: true,
    attributeFilter: ["data-testid", "data-context-item-type", "aria-label"]
  });
  document.addEventListener("play", (event) => {
    if (adActive && event.target instanceof HTMLMediaElement) {
      trackMedia(event.target);
      event.target.muted = true;
      enforceAdRate(event.target);
    } else {
      queueAdUpdate();
    }
  }, true);
  setInterval(updateAdPlayback, 100);

  const css = HIDE.map((s) => s + "{display:none !important}").join("\n");
  const inject = () => {
    const parent = document.head || document.documentElement;
    if (!parent) return false;
    const st = document.createElement("style");
    st.id = "spotify-rs-adblock";
    st.textContent = css;
    parent.appendChild(st);
    return true;
  };
  if (!inject()) {
    const mo = new MutationObserver(() => { if (inject()) mo.disconnect(); });
    mo.observe(document, { childList: true, subtree: true });
  }
})();"##;

const EQUALIZER_JS: &str = include_str!("../assets/equalizer.js");
const EQUALIZER_HTML: &str = include_str!("../assets/equalizer.html");
fn adblock_script(dir: &Path) -> String {
    let path = dir.join("filters.txt");
    if !path.exists() {
        let _ = std::fs::write(&path, "");
    }
    let (user_block, user_hide) =
        parse_filters(&std::fs::read_to_string(&path).unwrap_or_default());

    let block = DEFAULT_BLOCK.iter().map(|s| s.to_string()).chain(user_block);
    let hide = DEFAULT_HIDE.iter().map(|s| s.to_string()).chain(user_hide);

    let block = js_array(block);
    let hide = js_array(hide);
    let (prefix, rest) = ADBLOCK_JS.split_once("__BLOCK__").unwrap();
    let (middle, suffix) = rest.split_once("__HIDE__").unwrap();
    format!("{prefix}{block}{middle}{hide}{suffix}")
}

const THEME_JS: &str = r##"(() => {
  if (window.__spotifyRsTheme) return;
  window.__spotifyRsTheme = true;
  const THEME = __THEME__;

  const injectTheme = () => {
    if (!THEME || document.getElementById("spotify-rs-theme")) return true;
    const parent = document.head || document.documentElement;
    if (!parent) return false;
    const style = document.createElement("style");
    style.id = "spotify-rs-theme";
    style.textContent = THEME;
    parent.appendChild(style);
    return true;
  };
  if (!injectTheme()) {
    const observer = new MutationObserver(() => {
      if (injectTheme()) observer.disconnect();
    });
    observer.observe(document, { childList: true, subtree: true });
  }
})();"##;

const PLUGIN_JS: &str = r##"(() => {
  const run = () => {
    try {
__SOURCE__
    } catch (error) {
      console.error("rustify: failed to load plugin", __NAME__, error);
    }
  };
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", run, { once: true });
  } else {
    setTimeout(run, 0);
  }
})();"##;

fn customization_scripts(dir: &Path) -> Vec<String> {
    let mut scripts = Vec::new();
    let theme_path = dir.join("theme.css");
    let theme = match std::fs::read_to_string(&theme_path) {
        Ok(theme) => theme,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            eprintln!("failed to read {}: {error}", theme_path.display());
            String::new()
        }
    };
    if !theme.is_empty() {
        let (prefix, suffix) = THEME_JS.split_once("__THEME__").unwrap();
        scripts.push(format!("{prefix}{}{suffix}", js_string(&theme)));
    }

    let plugin_dir = dir.join("plugins");
    let mut paths = Vec::new();
    match std::fs::read_dir(&plugin_dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        eprintln!("failed to read an entry in {}: {error}", plugin_dir.display());
                        continue;
                    }
                };
                let path = entry.path();
                let is_file = match entry.file_type() {
                    Ok(kind) => kind.is_file(),
                    Err(error) => {
                        eprintln!("failed to inspect {}: {error}", path.display());
                        continue;
                    }
                };
                let is_js_file = is_file
                    && path
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("js"));
                if is_js_file {
                    paths.push(path);
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => eprintln!("failed to read {}: {error}", plugin_dir.display()),
    }
    paths.sort();

    for path in paths {
        let source = match std::fs::read_to_string(&path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("failed to read {}: {error}", path.display());
                continue;
            }
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default();
        let (prefix, rest) = PLUGIN_JS.split_once("__SOURCE__").unwrap();
        let (middle, suffix) = rest.split_once("__NAME__").unwrap();
        let name = js_string(&name);
        scripts.push(format!("{prefix}{source}{middle}{name}{suffix}"));
    }
    scripts
}

fn startup_scripts(dir: &Path) -> Vec<String> {
    let mut scripts = vec![adblock_script(dir)];
    let show_page_button = if cfg!(windows) { "false" } else { "true" };
    scripts.push(EQUALIZER_JS.replace("__SHOW_PAGE_BUTTON__", show_page_button));
    scripts.extend(customization_scripts(dir));
    scripts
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

    #[test]
    fn escapes_js_string() {
        assert_eq!(
            js_string("line one\n</script>"),
            "\"line one\\n\\u003c/script>\""
        );
    }

    #[test]
    fn parses_filters() {
        let (b, h) = parse_filters("! c\n||ads.example.com\n##.banner\n\n/pixel\n");
        assert_eq!(b, vec!["ads.example.com", "/pixel"]);
        assert_eq!(h, vec![".banner"]);
    }

    #[test]
    fn parses_equalizer_messages() {
        assert!(matches!(parse_eq_message("eq"), Some(EqMessage::Open)));
        assert!(matches!(
            parse_eq_message("eq:request"),
            Some(EqMessage::Request)
        ));
        assert!(matches!(
            parse_eq_message("eq:set:band:0:4"),
            Some(EqMessage::Set(setting)) if setting == "band:0:4"
        ));
        assert!(matches!(
            parse_eq_message("eq:state:{\"enabled\":true}"),
            Some(EqMessage::State(state)) if state == "{\"enabled\":true}"
        ));
        assert!(parse_eq_message("eq:unknown").is_none());
    }

    #[test]
    fn loads_theme_and_plugins_in_stable_order() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "spotify-rs-customization-test-{}-{nonce}",
            std::process::id()
        ));
        let plugin_dir = dir.join("plugins");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(dir.join("theme.css"), ".custom { color: red; }").unwrap();
        std::fs::write(plugin_dir.join("zeta.js"), "window.zeta = true;").unwrap();
        std::fs::write(plugin_dir.join("alpha.js"), "window.alpha = true;").unwrap();
        std::fs::write(plugin_dir.join("ignored.txt"), "not a plugin").unwrap();

        let scripts = customization_scripts(&dir);
        let script = scripts.join("\n");
        let alpha = script.find("\"alpha.js\"").unwrap();
        let zeta = script.find("\"zeta.js\"").unwrap();
        assert_eq!(scripts.len(), 3);
        assert!(script.contains(".custom { color: red; }"));
        assert!(alpha < zeta);
        assert!(!script.contains("ignored.txt"));
        assert!(script.contains("window.alpha = true;"));
        assert!(script.contains("window.zeta = true;"));

        std::fs::remove_dir_all(dir).unwrap();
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

#[cfg(not(windows))]
fn run_other() -> wry::Result<()> {
    let event_loop = EventLoopBuilder::<EqMessage>::with_user_event().build();

    let window = WindowBuilder::new()
        .with_title("")
        .with_window_icon(Some(app_icon()))
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_min_inner_size(LogicalSize::new(800.0, 500.0))
        .build(&event_loop)
        .expect("failed to create window");

    let data = data_dir();
    let mut web_context = wry::WebContext::new(Some(data.clone()));
    let scripts = startup_scripts(&data);
    let proxy = event_loop.create_proxy();
    let ipc = move |req: wry::http::Request<String>| {
        if let Some(message) = parse_eq_message(req.body()) {
            let _ = proxy.send_event(message);
        }
    };

    let builder = WebViewBuilder::with_web_context(&mut web_context)
        .with_url(SPOTIFY_URL)
        .with_user_agent(USER_AGENT)
        .with_autoplay(true)
        .with_ipc_handler(ipc.clone());
    let builder = scripts
        .iter()
        .fold(builder, |builder, script| builder.with_initialization_script(script))
        .with_navigation_handler(|url| {
            let ok = is_allowed(&url);
            if !ok {
                eprintln!("blocked navigation: {url}");
            }
            ok
        })
        .with_new_window_req_handler(|_url| false);

    #[cfg(target_os = "macos")]
    let spotify = builder.build(&window)?;

    #[cfg(not(target_os = "macos"))]
    let spotify = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().expect("no gtk vbox");
        builder.build_gtk(vbox)?
    };

    let eq_window = WindowBuilder::new()
        .with_title("Rustify Equalizer")
        .with_window_icon(Some(app_icon()))
        .with_inner_size(LogicalSize::new(480.0, 720.0))
        .with_min_inner_size(LogicalSize::new(390.0, 560.0))
        .with_visible(false)
        .build(&event_loop)
        .expect("failed to create equalizer window");
    let eq_builder = WebViewBuilder::with_web_context(&mut web_context)
        .with_html(EQUALIZER_HTML)
        .with_ipc_handler(ipc);

    #[cfg(target_os = "macos")]
    let eq_webview = eq_builder.build(&eq_window)?;

    #[cfg(not(target_os = "macos"))]
    let eq_webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = eq_window.default_vbox().expect("no equalizer gtk vbox");
        eq_builder.build_gtk(vbox)?
    };

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { window_id, event: WindowEvent::CloseRequested, .. }
                if window_id == eq_window.id() =>
            {
                eq_window.set_visible(false);
            }
            Event::WindowEvent { window_id, event: WindowEvent::CloseRequested, .. }
                if window_id == window.id() =>
            {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(message) => match message {
                EqMessage::Open => {
                    eq_window.set_visible(true);
                    let _ = eq_window.set_focus();
                    let _ = eq_webview.evaluate_script("window.__eqWindow?.requestState()");
                }
                EqMessage::Request => {
                    let _ = spotify.evaluate_script(EQ_REQUEST_JS);
                }
                EqMessage::Set(setting) => {
                    let _ = spotify.evaluate_script(&eq_setting_script(&setting));
                }
                EqMessage::State(state) => {
                    let state = js_string(&state);
                    let _ = eq_webview.evaluate_script(&format!(
                        "window.__eqWindow?.setState(JSON.parse({state}))"
                    ));
                }
            },
            _ => {}
        }
    });
}

#[cfg(windows)]
const HEADER_HTML: &str = include_str!("../assets/header.html");
#[cfg(windows)]
const HEADER_H: f64 = 36.0;

#[cfg(windows)]
const APP_JS: &str = r##"(() => {
  if (window.__spotifyRsApp) return;
  window.__spotifyRsApp = true;
  const post = (m) => { try { window.ipc.postMessage(m); } catch (e) {} };

  let last = null;
  setInterval(() => {
    let playing = false;
    const control = document.querySelector('[data-testid="control-button-playpause"]');
    const label = control ?
      (control.getAttribute("aria-label") || control.getAttribute("title") || "").toLowerCase() : "";
    if (/\bpause\b/.test(label)) {
      playing = true;
    } else if (/\bplay\b/.test(label)) {
      playing = false;
    } else {
      document.querySelectorAll("audio,video").forEach((media) => {
        if (!media.paused && !media.ended) playing = true;
      });
    }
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
        .with_title("Rustify")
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

    let scripts = startup_scripts(&data);
    let mut spotify_builder = WebViewBuilder::with_web_context(&mut web_context)
        .with_url(SPOTIFY_URL)
        .with_user_agent(USER_AGENT)
        .with_autoplay(true)
        .with_background_color((18, 18, 18, 255));
    for script in &scripts {
        spotify_builder = spotify_builder.with_initialization_script(script);
    }
    let spotify = spotify_builder
        .with_initialization_script(APP_JS)
        .with_ipc_handler(ipc.clone())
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

    let eq_window = WindowBuilder::new()
        .with_title("Rustify Equalizer")
        .with_window_icon(Some(app_icon()))
        .with_inner_size(LogicalSize::new(480.0, 720.0))
        .with_min_inner_size(LogicalSize::new(390.0, 560.0))
        .with_visible(false)
        .build(&event_loop)
        .expect("failed to create equalizer window");
    let eq_webview = WebViewBuilder::with_web_context(&mut web_context)
        .with_html(EQUALIZER_HTML)
        .with_ipc_handler(ipc)
        .build_as_child(&eq_window)?;

    layout(&window, &header, &spotify);
    let eq_layout = |window: &Window, webview: &WebView| {
        let size = window.inner_size();
        let _ = webview.set_bounds(Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(size.width, size.height).into(),
        });
    };
    eq_layout(&eq_window, &eq_webview);
    let _ = spotify.focus();

    win::install_subclass(window.hwnd());
    let mut thumb = ThumbBar::new(window.hwnd());
    let mut playing = false;
    let mut attempts = 0u32;
    let mut current_title = String::from("Rustify");

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let mut exit = false;

        match event {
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
            Event::WindowEvent { window_id, event: wev, .. } => match wev {
                WindowEvent::CloseRequested if window_id == eq_window.id() => {
                    eq_window.set_visible(false)
                }
                WindowEvent::CloseRequested if window_id == window.id() => exit = true,
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    if window_id == eq_window.id() {
                        eq_layout(&eq_window, &eq_webview);
                    } else if window_id == window.id() {
                        layout(&window, &header, &spotify);
                    }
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
                UserEvent::Equalizer(message) => match message {
                    EqMessage::Open => {
                        eq_window.set_visible(true);
                        let _ = eq_window.set_focus();
                        let _ = eq_webview.evaluate_script(
                            "window.__eqWindow?.requestState()",
                        );
                    }
                    EqMessage::Request => {
                        let _ = spotify.evaluate_script(EQ_REQUEST_JS);
                    }
                    EqMessage::Set(setting) => {
                        let _ = spotify.evaluate_script(&eq_setting_script(&setting));
                    }
                    EqMessage::State(state) => {
                        let state = js_string(&state);
                        let _ = eq_webview.evaluate_script(&format!(
                            "window.__eqWindow?.setState(JSON.parse({state}))"
                        ));
                    }
                },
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
