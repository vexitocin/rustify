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
        console.warn("spotify-rs: could not inspect a player module", error);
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
          console.error("spotify-rs: could not skip an audio ad", error);
        });
      } catch (error) {
        console.error("spotify-rs: could not skip an audio ad", error);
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

const EQUALIZER_JS: &str = r##"(() => {
  if (window.__spotifyRsEqualizer) return;
  window.__spotifyRsEqualizer = true;

  const STORAGE_KEY = "spotifyRsEqualizer";
  const FREQUENCIES = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
  const LABELS = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
  const PRESETS = {
    Flat: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    Bass: [6, 5, 4, 2, 0, 0, 0, 0, 0, 0],
    Rock: [4, 2, -1, -3, 1, 3, 4, 5, 5, 4],
    Vocal: [-2, -1, 0, 2, 4, 3, 1, 1, 0, -1],
    Treble: [0, 0, 0, 0, 0, 0, 2, 4, 5, 6]
  };
  const state = {
    enabled: false,
    preamp: 0,
    bands: [...PRESETS.Flat],
    preset: "Flat"
  };
  const graphs = new Set();
  const graphsByMedia = new WeakMap();
  let audioContext = null;
  let statusElement = null;
  let enabledControl = null;
  let presetControl = null;

  const clamp = (value) => Math.min(12, Math.max(-12, value));
  const readSettings = () => {
    try {
      const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) || "null");
      if (!saved || typeof saved !== "object") return;
      state.preamp = clamp(Number.isFinite(saved.preamp) ? saved.preamp : 0);
      if (Array.isArray(saved.bands) && saved.bands.length === FREQUENCIES.length) {
        state.bands = saved.bands.map((value) =>
          clamp(Number.isFinite(value) ? value : 0)
        );
      }
      if (Object.hasOwn(PRESETS, saved.preset) || saved.preset === "Custom") {
        state.preset = saved.preset;
      }
    } catch (error) {
      console.error("spotify-rs: could not read equalizer settings", error);
    }
  };
  const saveSettings = () => {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify({
        preamp: state.preamp,
        bands: state.bands,
        preset: state.preset
      }));
    } catch (error) {
      console.error("spotify-rs: could not save equalizer settings", error);
      if (statusElement) statusElement.textContent = "Settings could not be saved.";
    }
  };
  const updateGraph = (graph) => {
    graph.preamp.gain.value = state.enabled ? Math.pow(10, state.preamp / 20) : 1;
    graph.filters.forEach((filter, index) => {
      filter.gain.value = state.enabled ? state.bands[index] : 0;
    });
  };
  const attachMedia = (media) => {
    const existing = graphsByMedia.get(media);
    if (existing) {
      graphs.add(existing);
      updateGraph(existing);
      return true;
    }
    if (!media.currentSrc && !media.src) return false;
    const mediaUrl = new URL(media.currentSrc || media.src, window.location.href);
    if (mediaUrl.origin !== window.location.origin && !media.crossOrigin) {
      throw new Error("Spotify's audio element does not allow equalizer processing.");
    }

    const source = audioContext.createMediaElementSource(media);
    const preamp = audioContext.createGain();
    const filters = FREQUENCIES.map((frequency, index) => {
      const filter = audioContext.createBiquadFilter();
      filter.type = index === 0 ? "lowshelf" :
        index === FREQUENCIES.length - 1 ? "highshelf" : "peaking";
      filter.frequency.value = frequency;
      filter.Q.value = 1.4;
      return filter;
    });
    const graph = { media, source, preamp, filters };
    try {
      source.connect(preamp);
      let output = preamp;
      for (const filter of filters) {
        output.connect(filter);
        output = filter;
      }
      output.connect(audioContext.destination);
    } catch (error) {
      try {
        source.disconnect();
        source.connect(audioContext.destination);
      } catch (fallbackError) {
        console.error("spotify-rs: could not restore direct audio output", fallbackError);
      }
      throw error;
    }
    graphsByMedia.set(media, graph);
    graphs.add(graph);
    updateGraph(graph);
    return true;
  };
  const activate = async () => {
    const AudioContextConstructor = window.AudioContext || window.webkitAudioContext;
    if (!AudioContextConstructor) throw new Error("Web Audio is not available in this browser.");
    if (!audioContext) audioContext = new AudioContextConstructor();
    if (audioContext.state === "suspended") await audioContext.resume();
    let attached = false;
    for (const media of document.querySelectorAll("audio,video")) {
      if (media.paused || media.ended) continue;
      attached = attachMedia(media) || attached;
    }
    statusElement.textContent = attached ?
      "Equalizer is on." : "Equalizer is on; waiting for Spotify audio.";
  };

  const style = document.createElement("style");
  style.textContent = `
    #spotify-rs-eq-button {
      position: fixed; right: 24px; bottom: 108px; z-index: 2147483000;
      border: 0; border-radius: 999px; padding: 10px 16px;
      color: #fff; background: #e5484d; font: 600 13px system-ui, sans-serif;
      cursor: pointer; box-shadow: 0 5px 24px #0009;
    }
    #spotify-rs-eq-panel {
      position: fixed; right: 24px; bottom: 158px; z-index: 2147482999;
      width: min(390px, calc(100vw - 32px)); max-height: min(590px, calc(100vh - 180px));
      overflow-y: auto; padding: 16px; color: #f5f5f5; background: #090909;
      border: 1px solid #303030; border-radius: 14px; box-shadow: 0 14px 54px #000b;
      font: 13px/1.45 system-ui, sans-serif;
    }
    #spotify-rs-eq-panel[hidden] { display: none; }
    #spotify-rs-eq-head { display:flex; align-items:center; justify-content:space-between; margin-bottom:12px; }
    #spotify-rs-eq-head strong { color:#ff6b6b; font-size:15px; }
    #spotify-rs-eq-close, #spotify-rs-eq-preset {
      color:#f5f5f5; background:#1b1b1b; border:1px solid #383838;
      border-radius:7px; padding:6px 9px;
    }
    #spotify-rs-eq-enable { display:flex; align-items:center; gap:8px; margin:4px 0 12px; }
    #spotify-rs-eq-presets, #spotify-rs-eq-preamp-row {
      display:flex; align-items:center; gap:10px; margin-bottom:10px;
    }
    #spotify-rs-eq-bands { display:grid; gap:7px; }
    .spotify-rs-eq-row { display:grid; grid-template-columns:48px 1fr 38px; align-items:center; gap:8px; }
    .spotify-rs-eq-row output { color:#aaa; text-align:right; font-variant-numeric:tabular-nums; }
    .spotify-rs-eq-row input, #spotify-rs-eq-preamp { width:100%; accent-color:#ff6b6b; }
    #spotify-rs-eq-status { min-height:20px; margin-top:10px; color:#aaa; }
    #spotify-rs-eq-note { margin-top:8px; color:#777; font-size:11px; }
    @media (max-width:600px) {
      #spotify-rs-eq-panel { right:12px; bottom:154px; }
      #spotify-rs-eq-button { right:12px; }
    }
  `;

  const make = (tag, id, text) => {
    const element = document.createElement(tag);
    if (id) element.id = id;
    if (text) element.textContent = text;
    return element;
  };
  const setStatus = (text) => {
    if (statusElement) statusElement.textContent = text;
  };
  const buildPanel = () => {
    if (!document.body || document.getElementById("spotify-rs-eq-button")) return;
    const button = make("button", "spotify-rs-eq-button", "EQ");
    button.type = "button";
    button.setAttribute("aria-expanded", "false");
    const panel = make("section", "spotify-rs-eq-panel");
    panel.hidden = true;

    const header = make("header", "spotify-rs-eq-head");
    header.appendChild(make("strong", "", "10-band Equalizer"));
    const close = make("button", "spotify-rs-eq-close", "Close");
    close.type = "button";
    close.addEventListener("click", () => {
      panel.hidden = true;
      button.setAttribute("aria-expanded", "false");
    });
    header.appendChild(close);

    const enableLabel = make("label", "spotify-rs-eq-enable");
    enabledControl = make("input");
    enabledControl.type = "checkbox";
    enabledControl.addEventListener("change", async () => {
      state.enabled = enabledControl.checked;
      if (!state.enabled) {
        graphs.forEach(updateGraph);
        setStatus("Equalizer is off.");
        return;
      }
      try {
        await activate();
      } catch (error) {
        state.enabled = false;
        enabledControl.checked = false;
        graphs.forEach(updateGraph);
        console.error("spotify-rs: could not enable equalizer", error);
        setStatus(error instanceof Error ? error.message : "Equalizer could not be enabled.");
      }
    });
    enableLabel.append(enabledControl, " Enable equalizer");

    const presets = make("label", "spotify-rs-eq-presets", "Preset");
    presetControl = make("select", "spotify-rs-eq-preset");
    for (const name of [...Object.keys(PRESETS), "Custom"]) {
      const option = make("option", "", name);
      option.value = name;
      presetControl.appendChild(option);
    }
    presetControl.addEventListener("change", () => {
      state.preset = presetControl.value;
      if (state.preset === "Custom") {
        saveSettings();
        return;
      }
      state.bands = [...PRESETS[state.preset]];
      document.querySelectorAll(".spotify-rs-eq-band").forEach((input, index) => {
        input.value = String(state.bands[index]);
        input.nextElementSibling.textContent = `${state.bands[index]} dB`;
      });
      graphs.forEach(updateGraph);
      saveSettings();
    });
    presets.appendChild(presetControl);

    const preampRow = make("label", "spotify-rs-eq-preamp-row", "Preamp");
    const preamp = make("input", "spotify-rs-eq-preamp");
    preamp.type = "range";
    preamp.min = "-12";
    preamp.max = "12";
    preamp.step = "1";
    preamp.value = String(state.preamp);
    const preampValue = make("output", "spotify-rs-eq-preamp-value", `${state.preamp} dB`);
    preamp.addEventListener("input", () => {
      state.preamp = Number(preamp.value);
      preampValue.textContent = `${state.preamp} dB`;
      graphs.forEach(updateGraph);
      saveSettings();
    });
    preampRow.append(preamp, preampValue);

    const bands = make("div", "spotify-rs-eq-bands");
    FREQUENCIES.forEach((frequency, index) => {
      const row = make("label");
      row.className = "spotify-rs-eq-row";
      const input = make("input");
      input.className = "spotify-rs-eq-band";
      input.type = "range";
      input.min = "-12";
      input.max = "12";
      input.step = "1";
      input.value = String(state.bands[index]);
      input.setAttribute("aria-label", `${frequency} Hz`);
      const value = make("output", "", `${state.bands[index]} dB`);
      input.addEventListener("input", () => {
        state.bands[index] = Number(input.value);
        state.preset = "Custom";
        presetControl.value = "Custom";
        value.textContent = `${state.bands[index]} dB`;
        graphs.forEach(updateGraph);
        saveSettings();
      });
      row.append(make("span", "", `${LABELS[index]} Hz`), input, value);
      bands.appendChild(row);
    });
    statusElement = make("div", "spotify-rs-eq-status", "Equalizer is off.");
    const note = make("div", "spotify-rs-eq-note", "Changes are saved on this device. The equalizer starts off after each restart.");
    panel.append(header, enableLabel, presets, preampRow, bands, statusElement, note);
    button.addEventListener("click", () => {
      panel.hidden = !panel.hidden;
      button.setAttribute("aria-expanded", String(!panel.hidden));
    });
    document.head.appendChild(style);
    document.body.append(button, panel);
    presetControl.value = state.preset;
  };

  readSettings();
  document.addEventListener("play", (event) => {
    if (!state.enabled || !(event.target instanceof HTMLMediaElement)) return;
    try {
      if (audioContext?.state === "suspended") {
        audioContext.resume().catch((error) => {
          console.error("spotify-rs: could not resume equalizer audio", error);
        });
      }
      if (audioContext) attachMedia(event.target);
    } catch (error) {
      console.error("spotify-rs: could not process Spotify audio", error);
      setStatus(error instanceof Error ? error.message : "Equalizer could not process audio.");
    }
  }, true);
  setInterval(() => {
    for (const graph of graphs) {
      if (!graph.media.isConnected) graphs.delete(graph);
    }
  }, 10000);
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", buildPanel, { once: true });
  } else {
    buildPanel();
  }
})();"##;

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
      console.error("spotify-rs: failed to load plugin", __NAME__, error);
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
    scripts.push(EQUALIZER_JS.to_string());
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
    let event_loop = EventLoopBuilder::new().build();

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

    let builder = WebViewBuilder::with_web_context(&mut web_context)
        .with_url(SPOTIFY_URL)
        .with_user_agent(USER_AGENT)
        .with_autoplay(true);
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
        .with_title("spotify-rs")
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
    let mut current_title = String::from("spotify-rs");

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
