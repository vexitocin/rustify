(() => {
  if (window.top !== window) return;
  if (window.__spotifyRsSpicyLyrics) return;
  window.__spotifyRsSpicyLyrics = true;

  const VERSION = "6.6.10";
  const CONSENT_KEY = "spotifyRsSpicyLyricsConsent";
  const CONSENT_VERSION = "2026-11-29";
  const API = "https://api.spicylyrics.org";
  const PANE_URL = "https://clienttest.pane.spicylyrics.org/";
  const PANE_ORIGIN = new URL(PANE_URL).origin;
  const PANE_TAG = 0x534c;
  const PASS_KEY = "SpicyLyrics_cv_pass";
  const state = {
    open: false,
    trackId: "",
    requestId: 0,
    session: "",
    sessionExpires: 0,
    passPromise: null,
    lines: [],
    lineNodes: [],
    cache: new Map()
  };

  const style = document.createElement("style");
  style.textContent = `
    #spotify-rs-lyrics-button {
      position: fixed; right: 24px; bottom: 108px; z-index: 2147483000;
      border: 0; border-radius: 999px; padding: 11px 18px;
      color: #fff; background: #e5484d; font: 600 13px system-ui, sans-serif;
      cursor: pointer; box-shadow: 0 5px 24px #0009;
    }
    #spotify-rs-lyrics-panel {
      position: fixed; right: 24px; bottom: 158px; z-index: 2147482999;
      display: flex; flex-direction: column; width: min(390px, calc(100vw - 32px));
      height: min(590px, calc(100vh - 190px)); min-height: 260px;
      color: #f5f5f5; background: #090909; border: 1px solid #303030;
      border-radius: 16px; box-shadow: 0 14px 54px #000b;
      font: 14px/1.5 system-ui, sans-serif; overflow: hidden;
    }
    #spotify-rs-lyrics-panel[hidden],
    #spotify-rs-lyrics-consent[hidden],
    #spotify-rs-lyrics-verify[hidden] { display: none; }
    #spotify-rs-lyrics-head {
      display: flex; align-items: center; justify-content: space-between;
      padding: 14px 16px; border-bottom: 1px solid #252525;
    }
    #spotify-rs-lyrics-head strong { color: #ff6b6b; }
    #spotify-rs-lyrics-close, #spotify-rs-lyrics-consent button {
      color: #f5f5f5; background: #1b1b1b; border: 1px solid #383838;
      border-radius: 8px; padding: 7px 10px; cursor: pointer;
    }
    #spotify-rs-lyrics-status {
      padding: 8px 16px; color: #aaa; min-height: 22px;
    }
    #spotify-rs-lyrics-meta {
      padding: 0 16px 8px; color: #aaa; overflow: hidden;
      text-overflow: ellipsis; white-space: nowrap;
    }
    #spotify-rs-lyrics-content {
      overflow-y: auto; overscroll-behavior: contain; padding: 12px 20px 26px;
    }
    .spotify-rs-lyric-line {
      padding: 8px 0; color: #888; font-size: 19px; font-weight: 650;
      line-height: 1.38; transition: color 160ms ease, transform 160ms ease;
      cursor: pointer;
    }
    .spotify-rs-lyric-line.active {
      color: #fff; transform: scale(1.025); transform-origin: left center;
    }
    .spotify-rs-lyric-syllable.active { color: #ff6b6b; }
    #spotify-rs-lyrics-consent {
      padding: 14px 16px; overflow-y: auto; border-top: 1px solid #292929;
      color: #ddd; background: #101010;
    }
    #spotify-rs-lyrics-consent p { margin: 0 0 10px; }
    #spotify-rs-lyrics-doc-buttons { display: flex; gap: 8px; margin: 10px 0; }
    #spotify-rs-lyrics-doc {
      max-height: 180px; overflow: auto; white-space: pre-wrap;
      padding: 9px; color: #bbb; background: #050505; border-radius: 6px;
      font: 11px/1.45 ui-monospace, monospace;
    }
    #spotify-rs-lyrics-approval { display: block; margin: 12px 0; }
    #spotify-rs-lyrics-accept:disabled { opacity: .45; cursor: not-allowed; }
    #spotify-rs-lyrics-verify { padding: 10px 16px; border-top: 1px solid #292929; }
    #spotify-rs-lyrics-verify iframe {
      display: block; width: 300px; height: 140px; max-width: 100%;
      border: 0; background: #fff; border-radius: 6px;
    }
    @media (max-width: 600px) {
      #spotify-rs-lyrics-panel { right: 12px; bottom: 154px; }
      #spotify-rs-lyrics-button { right: 12px; }
    }
  `;

  const make = (tag, id, text) => {
    const element = document.createElement(tag);
    if (id) element.id = id;
    if (text) element.textContent = text;
    return element;
  };

  const query = async (queries, headers = {}) => {
    const response = await fetch(`${API}/query`, {
      method: "POST",
      cache: "no-store",
      headers: {
        "X-mode": "2",
        "Content-Type": "application/json",
        "SpicyLyrics-Version": VERSION,
        ...headers
      },
      body: JSON.stringify({ queries, client: { version: VERSION } })
    });
    if (!response.ok) throw new Error(`Lyrics service returned HTTP ${response.status}`);
    const body = await response.json();
    const result = body.queries?.find((item) => item.operationId === "0")?.result
      ?? body.queries?.[0]?.result;
    if (!result) throw new Error("Lyrics service returned an empty response");
    return result;
  };

  const getSpotifyToken = async () => {
    const response = await fetch(
      "/get_access_token?reason=transport&productType=web_player",
      { cache: "no-store", credentials: "same-origin" }
    );
    if (!response.ok) throw new Error("Could not read the Spotify session token");
    const token = (await response.json()).accessToken;
    if (typeof token !== "string" || !token) throw new Error("Spotify did not return an access token");
    return token;
  };

  const ensureSession = async (spotifyToken) => {
    if (state.session && state.sessionExpires > Date.now()) return state.session;
    const result = await query(
      [{ operation: "createSession", variables: {} }],
      { Authorization: spotifyToken }
    );
    if (result.httpStatus !== 200 || typeof result.data?.tk !== "string") {
      throw new Error(`Could not start lyrics session (HTTP ${result.httpStatus})`);
    }
    state.session = result.data.tk;
    state.sessionExpires = Date.now() + 50 * 60 * 1000;
    return state.session;
  };

  const readPass = () => {
    try {
      const pass = JSON.parse(localStorage.getItem(PASS_KEY) || "null");
      return pass?.v && pass.until > Date.now() ? pass : null;
    } catch (error) {
      console.warn("spotify-rs: could not read lyrics verification pass", error);
      return null;
    }
  };

  const hasConsent = () => {
    try {
      return localStorage.getItem(CONSENT_KEY) === CONSENT_VERSION;
    } catch (error) {
      console.error("spotify-rs: could not read lyrics consent", error);
      return false;
    }
  };

  const saveConsent = () => {
    try {
      localStorage.setItem(CONSENT_KEY, CONSENT_VERSION);
      return true;
    } catch (error) {
      console.error("spotify-rs: could not save lyrics consent", error);
      setStatus("Consent could not be saved in this browser profile.");
      return false;
    }
  };

  const submitChallenge = async (token, session) => {
    const init = await fetch(`${API}/bp/init?_=${Date.now()}`, {
      cache: "no-store",
      headers: { "SpicyLyrics-Version": VERSION }
    });
    if (!init.ok) throw new Error(`Lyrics verification setup failed (HTTP ${init.status})`);
    const initBody = await init.json();
    if (typeof initBody.token !== "string") throw new Error("Lyrics verification setup was invalid");

    const response = await fetch(`${API}/bp/processors/intake`, {
      method: "POST",
      cache: "no-store",
      headers: {
        "SpicyLyrics-Version": VERSION,
        "Content-Type": "application/json"
      },
      body: JSON.stringify({ t: token, s: session })
    });
    const body = response.ok ? await response.json() : null;
    if (typeof body?.v !== "string") {
      throw new Error(`Lyrics verification was refused (HTTP ${response.status})`);
    }
    const payload = body.v.split(".")[1];
    if (!payload) throw new Error("Lyrics verification returned an invalid pass");
    const claims = JSON.parse(atob(payload.replace(/-/g, "+").replace(/_/g, "/")));
    const pass = { v: body.v, until: claims.exp * 1000, at: Date.now() };
    if (!(pass.until > Date.now())) throw new Error("Lyrics verification pass is expired");
    localStorage.setItem(PASS_KEY, JSON.stringify(pass));
    return pass;
  };

  const verifyClient = (session) => {
    const saved = readPass();
    if (saved) return Promise.resolve(saved);
    if (state.passPromise) return state.passPromise;
    state.passPromise = new Promise((resolve, reject) => {
      const verify = document.getElementById("spotify-rs-lyrics-verify");
      const status = document.getElementById("spotify-rs-lyrics-status");
      const frame = make("iframe");
      const run = Date.now();
      frame.title = "Spicy Lyrics verification";
      frame.src = PANE_URL;
      verify.hidden = false;
      verify.replaceChildren(frame);
      status.textContent = "Complete the verification if prompted.";
      let settled = false;
      const finish = (error, pass) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        window.removeEventListener("message", onMessage);
        verify.replaceChildren();
        verify.hidden = true;
        state.passPromise = null;
        if (error) reject(error);
        else resolve(pass);
      };
      const onMessage = async (event) => {
        if (event.source !== frame.contentWindow || event.origin !== PANE_ORIGIN) return;
        const message = event.data;
        if (!Array.isArray(message) || message[0] !== PANE_TAG || message[2] !== run) return;
        if (message[1] === 5) {
          status.textContent = "Please complete the verification below.";
        } else if (message[1] === 3 && typeof message[3] === "string") {
          status.textContent = "Verifying…";
          try {
            finish(null, await submitChallenge(message[3], session));
          } catch (error) {
            finish(error);
          }
        } else if ([4, 7, 8].includes(message[1])) {
          finish(new Error("Lyrics verification could not be completed"));
        }
      };
      const timer = setTimeout(
        () => finish(new Error("Lyrics verification timed out")),
        120000
      );
      window.addEventListener("message", onMessage);
      frame.addEventListener("load", () => {
        frame.contentWindow?.postMessage(
          [PANE_TAG, 2, run, { r: run, a: 1, z: 0 }],
          PANE_ORIGIN
        );
      }, { once: true });
    });
    return state.passPromise;
  };

  const decodePacked = (packed) => {
    if (!Array.isArray(packed) || packed.length !== 2 ||
        !Array.isArray(packed[0]) || !Array.isArray(packed[1]) ||
        packed[0].length > 100000 || packed[1].length > 1000000) {
      throw new Error("Lyrics response has an invalid packed format");
    }
    const values = packed[0];
    const stream = packed[1];
    let cursor = 0;
    const read = () => {
      if (cursor >= stream.length) throw new Error("Lyrics response ended unexpectedly");
      return stream[cursor++];
    };
    const pointer = (value) => {
      if (!Number.isInteger(value) || value < 0 || value >= values.length) {
        throw new Error("Lyrics response contains an invalid value pointer");
      }
      return values[value];
    };
    const key = () => {
      const value = pointer(read());
      if (typeof value !== "string" ||
          ["__proto__", "constructor", "prototype"].includes(value)) {
        throw new Error("Lyrics response contains an invalid object key");
      }
      return value;
    };
    const count = (value, limit) => {
      if (!Number.isInteger(value) || value < 0 || value > limit) {
        throw new Error("Lyrics response contains an invalid collection size");
      }
      return value;
    };
    const decode = (depth = 0) => {
      if (depth > 128) throw new Error("Lyrics response is nested too deeply");
      const opcode = read();
      if (!Number.isInteger(opcode)) throw new Error("Lyrics response has an invalid opcode");
      if (opcode >= 0) return pointer(opcode);
      if (opcode === -1) {
        const size = count(read(), 65536);
        if (cursor + size * 2 > stream.length) throw new Error("Invalid object in lyrics response");
        const keys = Array.from({ length: size }, key);
        const object = Object.create(null);
        keys.forEach((name) => { object[name] = decode(depth + 1); });
        return object;
      }
      if (opcode === -2 || opcode === -3) {
        const size = count(read(), 100000);
        if (opcode === -2) {
          if (cursor + size > stream.length) throw new Error("Invalid array in lyrics response");
          return Array.from({ length: size }, () => decode(depth + 1));
        }
        const keyCount = count(read(), 65536);
        if (size * keyCount > 1000000 ||
            cursor + keyCount + size * keyCount > stream.length) {
          throw new Error("Invalid schema array in lyrics response");
        }
        const keys = Array.from({ length: keyCount }, key);
        return Array.from({ length: size }, () => {
          const object = Object.create(null);
          keys.forEach((name) => { object[name] = decode(depth + 1); });
          return object;
        });
      }
      if (opcode === -4) return [];
      if (opcode === -5) return [decode(depth + 1)];
      if (opcode === -6) return Object.create(null);
      throw new Error("Lyrics response uses an unsupported opcode");
    };
    const result = decode();
    if (cursor !== stream.length) throw new Error("Lyrics response contains trailing data");
    return result;
  };

  const getTrack = () => {
    const bar = document.querySelector('[data-testid="now-playing-bar"]') || document;
    const link = bar.querySelector('a[href*="/track/"]');
    if (!link) return null;
    const match = link.href.match(/\/track\/([A-Za-z0-9]+)/);
    if (!match) return null;
    const widget = bar.querySelector('[data-testid="context-item-info"]');
    const title = link.textContent.trim() || "Now playing";
    const artist = widget?.querySelectorAll('a[href*="/artist/"]')
      ? Array.from(widget.querySelectorAll('a[href*="/artist/"]'))
          .map((item) => item.textContent.trim()).filter(Boolean).join(", ")
      : "";
    return { id: match[1], title, artist };
  };

  const setStatus = (text) => {
    document.getElementById("spotify-rs-lyrics-status").textContent = text;
  };

  const renderLyrics = (lyrics) => {
    const content = document.getElementById("spotify-rs-lyrics-content");
    content.replaceChildren();
    state.lines = [];
    state.lineNodes = [];
    state.activeLine = -1;
    if (lyrics.Type === "Syllable" && Array.isArray(lyrics.Content)) {
      for (const vocal of lyrics.Content) {
        const syllables = vocal?.Lead?.Syllables;
        if (vocal?.Type !== "Vocal" || !Array.isArray(syllables) || !syllables.length) continue;
        const line = {
          start: vocal.Lead.StartTime,
          end: vocal.Lead.EndTime,
          syllables: syllables.map((item) => ({
            text: typeof item.Text === "string" ? item.Text : "",
            start: item.StartTime,
            end: item.EndTime,
            part: item.IsPartOfWord
          }))
        };
        line.text = line.syllables.map((item, index) =>
          item.text + (index < line.syllables.length - 1 && !item.part ? " " : "")
        ).join("");
        state.lines.push(line);
      }
    } else if (lyrics.Type === "Line" && Array.isArray(lyrics.Content)) {
      state.lines = lyrics.Content.filter((line) => line.Type === "Vocal" && line.Text)
        .map((line) => ({ text: line.Text, start: line.StartTime, end: line.EndTime }));
    } else if (lyrics.Type === "Static" && Array.isArray(lyrics.Lines)) {
      state.lines = lyrics.Lines.filter((line) => line.Text)
        .map((line) => ({ text: line.Text }));
    }

    if (!state.lines.length) throw new Error("No renderable lyrics were returned for this track");
    for (const [index, line] of state.lines.entries()) {
      const row = make("div");
      row.className = "spotify-rs-lyric-line";
      if (line.syllables) {
        line.syllables.forEach((syllable, syllableIndex) => {
          const span = make("span");
          span.className = "spotify-rs-lyric-syllable";
          span.textContent = syllable.text;
          if (syllableIndex < line.syllables.length - 1 && !syllable.part) span.append(" ");
          row.appendChild(span);
        });
      } else {
        row.textContent = line.text;
      }
      if (typeof line.start === "number") {
        row.addEventListener("click", () => {
          const media = document.querySelector("audio");
          if (media) media.currentTime = line.start;
        });
      }
      content.appendChild(row);
      state.lineNodes.push(row);
    }
  };

  const loadLyrics = async (track) => {
    const requestId = ++state.requestId;
    if (state.cache.has(track.id)) {
      document.getElementById("spotify-rs-lyrics-meta").textContent = `${track.title}${track.artist ? ` · ${track.artist}` : ""}`;
      renderLyrics(state.cache.get(track.id));
      setStatus("");
      return;
    }
    state.lines = [];
    state.lineNodes = [];
    state.activeLine = -1;
    document.getElementById("spotify-rs-lyrics-content").replaceChildren();
    document.getElementById("spotify-rs-lyrics-meta").textContent = `${track.title}${track.artist ? ` · ${track.artist}` : ""}`;
    setStatus("Loading lyrics…");
    try {
      const spotifyToken = await getSpotifyToken();
      const session = await ensureSession(spotifyToken);
      const pass = await verifyClient(session);
      let result = await query(
        [{
          operation: "lyrics",
          variables: { id: track.id, auth: "SpicyLyrics-WebAuth" }
        }],
        {
          "SpicyLyrics-WebAuth": `Bearer ${spotifyToken}`,
          "SL-ClientValidation": pass.v
        }
      );
      if (result.httpStatus === 401 || result.httpStatus === 403 ||
          result.clientValidationState === 0) {
        localStorage.removeItem(PASS_KEY);
        const renewedPass = await verifyClient(session);
        result = await query(
          [{
            operation: "lyrics",
            variables: { id: track.id, auth: "SpicyLyrics-WebAuth" }
          }],
          {
            "SpicyLyrics-WebAuth": `Bearer ${spotifyToken}`,
            "SL-ClientValidation": renewedPass.v
          }
        );
      }
      if (requestId !== state.requestId || state.trackId !== track.id) return;
      if (result.httpStatus === 503) throw new Error("Lyrics are queued. Try again shortly.");
      if (result.httpStatus === 404) throw new Error("No lyrics are available for this track.");
      if (result.httpStatus !== 200) {
        throw new Error(`Lyrics request failed (HTTP ${result.httpStatus})`);
      }
      const lyrics = decodePacked(result.data);
      state.cache.set(track.id, lyrics);
      while (state.cache.size > 12) state.cache.delete(state.cache.keys().next().value);
      renderLyrics(lyrics);
      setStatus(lyrics.Type === "Static" ? "Unsynced lyrics" : "");
    } catch (error) {
      if (requestId === state.requestId && state.trackId === track.id) {
        console.error("spotify-rs: lyrics load failed", error);
        setStatus(error instanceof Error ? error.message : "Lyrics could not be loaded.");
      }
    }
  };

  const updatePlayback = () => {
    if (!state.open || !state.lines.length) return;
    let position = NaN;
    const player = window.Spicetify?.Player;
    if (typeof player?.getProgress === "function") {
      position = player.getProgress() / 1000;
    }
    if (!Number.isFinite(position)) {
      const media = Array.from(document.querySelectorAll("audio,video"))
        .find((item) => !item.paused && Number.isFinite(item.currentTime));
      if (media) position = media.currentTime;
    }
    if (!Number.isFinite(position)) return;
    let activeLine = -1;
    let activeSyllable = -1;
    state.lines.forEach((line, index) => {
      if (typeof line.start === "number" && typeof line.end === "number" &&
          position >= line.start && position <= line.end) activeLine = index;
      if (line.syllables) {
        line.syllables.forEach((syllable, syllableIndex) => {
          if (typeof syllable.start === "number" && typeof syllable.end === "number" &&
              position >= syllable.start && position <= syllable.end) {
            activeLine = index;
            activeSyllable = syllableIndex;
          }
        });
      }
    });
    state.lineNodes.forEach((node, index) => {
      node.classList.toggle("active", index === activeLine);
      const spans = node.querySelectorAll(".spotify-rs-lyric-syllable");
      spans.forEach((span, syllableIndex) => {
        span.classList.toggle("active", index === activeLine && syllableIndex === activeSyllable);
      });
    });
    if (activeLine >= 0 && activeLine !== state.activeLine) {
      state.lineNodes[activeLine]?.scrollIntoView({ block: "center", behavior: "smooth" });
      state.activeLine = activeLine;
    }
  };

  const openPanel = () => {
    state.open = true;
    const panel = document.getElementById("spotify-rs-lyrics-panel");
    panel.hidden = false;
    const consent = document.getElementById("spotify-rs-lyrics-consent");
    if (!hasConsent()) {
      consent.hidden = false;
      setStatus("Review the Spicy Lyrics terms and privacy policy to continue.");
      return;
    }
    consent.hidden = true;
    const track = getTrack();
    if (!track) {
      setStatus("Play a Spotify track to view its lyrics.");
      return;
    }
    if (state.trackId !== track.id) {
      state.trackId = track.id;
      void loadLyrics(track);
    }
  };

  const boot = () => {
    if (!document.body || document.getElementById("spotify-rs-lyrics-button")) return;
    const button = make("button", "spotify-rs-lyrics-button", "Lyrics");
    button.type = "button";
    const panel = make("section", "spotify-rs-lyrics-panel");
    panel.hidden = true;
    const header = make("header", "spotify-rs-lyrics-head");
    header.append(make("strong", "", "Spicy Lyrics"));
    const close = make("button", "spotify-rs-lyrics-close", "Close");
    close.type = "button";
    close.addEventListener("click", () => {
      state.open = false;
      panel.hidden = true;
    });
    header.appendChild(close);
    const status = make("div", "spotify-rs-lyrics-status", "Play a song and open Lyrics.");
    const meta = make("div", "spotify-rs-lyrics-meta");
    const content = make("div", "spotify-rs-lyrics-content");
    const verify = make("div", "spotify-rs-lyrics-verify");
    verify.hidden = true;
    const consent = make("div", "spotify-rs-lyrics-consent");
    consent.id = "spotify-rs-lyrics-consent";
    consent.hidden = true;
    consent.appendChild(make("p", "", "Spicy Lyrics sends the playing track ID and your Spotify access token to api.spicylyrics.org. The service and its network providers also receive your IP address. Data handling and service terms are described in the documents below."));
    const docButtons = make("div", "spotify-rs-lyrics-doc-buttons");
    const doc = make("pre", "spotify-rs-lyrics-doc");
    doc.hidden = true;
    const docsRead = { terms: false, privacy: false };
    for (const [kind, label, url] of [
      ["terms", "Read Terms", "https://raw.githubusercontent.com/Spikerko/spicy-lyrics/main/docs/terms.md"],
      ["privacy", "Read Privacy Policy", "https://raw.githubusercontent.com/Spikerko/spicy-lyrics/main/docs/privacy.md"]
    ]) {
      const read = make("button", "", label);
      read.type = "button";
      read.addEventListener("click", async () => {
        read.disabled = true;
        try {
          const response = await fetch(url, { credentials: "omit", cache: "no-store" });
          if (!response.ok) throw new Error(`Document request failed (HTTP ${response.status})`);
          doc.textContent = await response.text();
          doc.hidden = false;
          docsRead[kind] = true;
          accept.disabled = !(docsRead.terms && docsRead.privacy && approval.checked);
        } catch (error) {
          setStatus(error instanceof Error ? error.message : "Could not load policy document.");
        } finally {
          read.disabled = false;
        }
      });
      docButtons.appendChild(read);
    }
    const approval = make("input");
    approval.type = "checkbox";
    const approvalLabel = make("label", "spotify-rs-lyrics-approval");
    approvalLabel.append(approval, " I am at least 13, may use Spotify where I live, have read and agree to the Terms, and have read the Privacy Policy.");
    const accept = make("button", "spotify-rs-lyrics-accept", "Agree and continue");
    accept.type = "button";
    accept.disabled = true;
    approval.addEventListener("change", () => {
      accept.disabled = !(docsRead.terms && docsRead.privacy && approval.checked);
    });
    accept.addEventListener("click", () => {
      if (accept.disabled) return;
      if (!saveConsent()) return;
      consent.hidden = true;
      const track = getTrack();
      if (track) {
        state.trackId = track.id;
        void loadLyrics(track);
      } else {
        setStatus("Play a Spotify track to view its lyrics.");
      }
    });
    consent.append(docButtons, doc, approvalLabel, accept);
    const legal = make("footer");
    legal.style.cssText = "padding:8px 16px;color:#888;font-size:11px;border-top:1px solid #252525";
    legal.append("Based on Spicy Lyrics © 2026 Spikerko · modified 2026-12-11 · AGPL-3.0 · No warranty ");
    const license = make("button", "", "View license");
    license.type = "button";
    license.style.cssText = "color:#ff6b6b;background:none;border:0;text-decoration:underline;cursor:pointer";
    license.addEventListener("click", async () => {
      try {
        const response = await fetch(
          "https://raw.githubusercontent.com/Spikerko/spicy-lyrics/main/LICENSE",
          { credentials: "omit", cache: "no-store" }
        );
        if (!response.ok) throw new Error(`License request failed (HTTP ${response.status})`);
        legalText.textContent = await response.text();
        legalText.hidden = false;
      } catch (error) {
        setStatus(error instanceof Error ? error.message : "Could not load license.");
      }
    });
    const legalText = make("pre");
    legalText.hidden = true;
    legalText.style.cssText = "max-height:180px;overflow:auto;white-space:pre-wrap;background:#050505;padding:8px";
    legal.appendChild(license);
    panel.append(header, status, meta, content, verify, consent, legal, legalText);
    button.addEventListener("click", () => {
      if (state.open) {
        state.open = false;
        panel.hidden = true;
      } else {
        openPanel();
      }
    });
    document.head.appendChild(style);
    document.body.append(button, panel);
    setInterval(() => {
      if (!state.open || !hasConsent()) return;
      const track = getTrack();
      if (track && track.id !== state.trackId) {
        state.trackId = track.id;
        void loadLyrics(track);
      } else if (!track && state.trackId) {
        state.trackId = "";
        state.requestId += 1;
        state.lines = [];
        state.lineNodes = [];
        state.activeLine = -1;
        document.getElementById("spotify-rs-lyrics-meta").textContent = "";
        document.getElementById("spotify-rs-lyrics-content").replaceChildren();
        setStatus("Play a Spotify track to view its lyrics.");
      }
      updatePlayback();
    }, 250);
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot, { once: true });
  } else {
    boot();
  }
})(); 
