(() => {
  const SHOW_PAGE_BUTTON = __SHOW_PAGE_BUTTON__;
  if (window.top !== window) return;
  if (window.__spotifyRsEqualizer) return;

  const STORAGE_KEY = "spotifyRsEqualizer";
  const FREQUENCIES = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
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
    preset: "Flat",
    message: "Equalizer off"
  };
  const outputEdges = new Set();
  const edgesBySource = new WeakMap();
  const internalNodes = new WeakSet();
  const graphsByContext = new WeakMap();
  const graphs = new Set();
  const mediaGraphsByElement = new WeakMap();
  const mediaGraphs = new Set();
  const AudioNodePrototype = window.AudioNode?.prototype;
  const originalConnect = AudioNodePrototype?.connect;
  const originalDisconnect = AudioNodePrototype?.disconnect;
  let fallbackContext = null;

  const clamp = (value) => Math.min(12, Math.max(-12, value));
  const loadSettings = () => {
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
      console.error("rustify: could not read equalizer settings", error);
    }
  };
  const getState = () => ({
    enabled: state.enabled,
    preamp: state.preamp,
    bands: [...state.bands],
    preset: state.preset,
    message: state.message
  });
  const sendState = () => {
    try {
      window.ipc?.postMessage(`eq:state:${JSON.stringify(getState())}`);
    } catch (error) {
      console.error("rustify: could not report equalizer state", error);
    }
  };
  const setStatus = (message) => {
    state.message = message;
    sendState();
  };
  const saveSettings = () => {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify({
        preamp: state.preamp,
        bands: state.bands,
        preset: state.preset
      }));
      return true;
    } catch (error) {
      console.error("rustify: could not save equalizer settings", error);
      setStatus("Settings could not be saved.");
      return false;
    }
  };
  const updateGraph = (graph) => {
    graph.preamp.gain.value = state.enabled ? Math.pow(10, state.preamp / 20) : 1;
    graph.filters.forEach((filter, index) => {
      filter.gain.value = state.enabled ? state.bands[index] : 0;
    });
  };
  const updateGraphs = () => {
    graphs.forEach(updateGraph);
  };
  const graphForContext = (context) => {
    let graph = graphsByContext.get(context);
    if (graph) return graph;
    const preamp = context.createGain();
    const filters = FREQUENCIES.map((frequency, index) => {
      const filter = context.createBiquadFilter();
      filter.type = index === 0 ? "lowshelf" :
        index === FREQUENCIES.length - 1 ? "highshelf" : "peaking";
      filter.frequency.value = frequency;
      filter.Q.value = 1.4;
      return filter;
    });
    internalNodes.add(preamp);
    filters.forEach((filter) => internalNodes.add(filter));
    let output = preamp;
    for (const filter of filters) {
      originalConnect.call(output, filter);
      output = filter;
    }
    originalConnect.call(output, context.destination);
    graph = { context, input: preamp, preamp, filters };
    graphsByContext.set(context, graph);
    graphs.add(graph);
    updateGraph(graph);
    return graph;
  };
  const addEdge = (source, destination, args) => {
    let edges = edgesBySource.get(source);
    if (!edges) {
      edges = [];
      edgesBySource.set(source, edges);
    }
    const output = args.length > 1 ? args[1] : undefined;
    const input = args.length > 2 ? args[2] : undefined;
    let edge = edges.find((item) =>
      item.destination === destination && item.output === output && item.input === input
    );
    if (edge) return edge;
    edge = { source, destination, context: source.context, output, input, graph: null };
    edges.push(edge);
    outputEdges.add(edge);
    return edge;
  };
  const nativeConnect = (source, destination, output, input, useOutput, useInput) => {
    if (!useOutput && !useInput) return originalConnect.call(source, destination);
    if (useInput) return originalConnect.call(
      source, destination, useOutput ? output : 0, input
    );
    return originalConnect.call(source, destination, output);
  };
  const connectToGraph = (edge) => {
    if (edge.graph) return;
    const graph = graphForContext(edge.context);
    nativeConnect(
      edge.source,
      graph.input,
      edge.output,
      0,
      edge.output !== undefined,
      true
    );
    edge.graph = graph;
  };
  const removeEdges = (source, removed) => {
    const edges = edgesBySource.get(source);
    if (!edges) return;
    for (const edge of removed) {
      outputEdges.delete(edge);
      const index = edges.indexOf(edge);
      if (index >= 0) edges.splice(index, 1);
    }
    if (!edges.length) edgesBySource.delete(source);
  };
  const syncConnections = () => {
    const sources = new Map();
    for (const edge of outputEdges) {
      const needsRoute = state.enabled ? !edge.graph : !!edge.graph;
      if (!needsRoute) continue;
      const edges = sources.get(edge.source) || [];
      edges.push(edge);
      sources.set(edge.source, edges);
    }
    for (const [source, edges] of sources) {
      if (state.enabled) {
        originalDisconnect.call(source, edges[0].destination);
        for (const edge of edges) connectToGraph(edge);
      } else {
        const graph = edges[0].graph;
        originalDisconnect.call(source, graph.input);
        for (const edge of edges) {
          nativeConnect(
            source, edge.destination, edge.output, edge.input,
            edge.output !== undefined, edge.input !== undefined
          );
          edge.graph = null;
        }
      }
    }
    updateGraphs();
  };

  if (AudioNodePrototype && originalConnect && originalDisconnect &&
      !window.__spotifyRsEqAudioHook) {
    window.__spotifyRsEqAudioHook = true;
    AudioNodePrototype.connect = function (destination) {
      const args = Array.from(arguments);
      if (this.context && destination === this.context.destination &&
          !internalNodes.has(this)) {
        const edge = addEdge(this, destination, args);
        if (state.enabled) {
          try {
            connectToGraph(edge);
          } catch (error) {
            console.error("rustify: could not route equalizer audio", error);
            state.enabled = false;
            syncConnections();
            setStatus("Audio routing failed; equalizer is off.");
            return originalConnect.apply(this, args);
          }
          return destination;
        }
      }
      return originalConnect.apply(this, args);
    };
    AudioNodePrototype.disconnect = function (destination) {
      const edges = edgesBySource.get(this);
      if (!edges || arguments.length === 0) {
        if (edges) removeEdges(this, [...edges]);
        return originalDisconnect.apply(this, arguments);
      }
      const args = Array.from(arguments);
      const removed = edges.filter((edge) =>
        edge.destination === destination &&
        (args.length < 2 || edge.output === args[1]) &&
        (args.length < 3 || edge.input === args[2])
      );
      if (!removed.length) return originalDisconnect.apply(this, args);

      const routed = new Set();
      for (const edge of removed) {
        if (edge.graph) routed.add(edge.graph);
      }
      for (const graph of routed) {
        const output = args.length > 1 ? args[1] : undefined;
        if (output === undefined) originalDisconnect.call(this, graph.input);
        else originalDisconnect.call(this, graph.input, output);
        for (const edge of edges) {
          if (edge.graph !== graph || removed.includes(edge)) continue;
          nativeConnect(
            this, graph.input, edge.output, 0, edge.output !== undefined, true
          );
        }
      }
      if (removed.some((edge) => !edge.graph)) {
        const result = originalDisconnect.apply(this, args);
        removeEdges(this, removed);
        return result;
      }
      removeEdges(this, removed);
      return undefined;
    };
  }

  const activeMedia = () => Array.from(document.querySelectorAll("audio,video"))
    .filter((media) => !media.paused && !media.ended);
  const attachMedia = (media) => {
    const existing = mediaGraphsByElement.get(media);
    if (existing) {
      mediaGraphs.add(existing);
      return true;
    }
    if (!media.currentSrc && !media.src) return false;
    const mediaUrl = new URL(media.currentSrc || media.src, window.location.href);
    if (mediaUrl.origin !== window.location.origin && !media.crossOrigin) {
      throw new Error("Spotify's audio element does not allow equalizer processing.");
    }
    const AudioContextConstructor = window.AudioContext || window.webkitAudioContext;
    if (!AudioContextConstructor) throw new Error("Web Audio is not available in this browser.");
    if (!originalConnect || !originalDisconnect) {
      throw new Error("Web Audio node routing is not available in this browser.");
    }
    if (!fallbackContext) fallbackContext = new AudioContextConstructor();
    const source = fallbackContext.createMediaElementSource(media);
    let graph;
    try {
      graph = graphForContext(fallbackContext);
      originalConnect.call(source, graph.input);
    } catch (error) {
      try {
        source.disconnect();
        originalConnect.call(source, fallbackContext.destination);
      } catch (fallbackError) {
        console.error("rustify: could not restore direct media output", fallbackError);
      }
      throw error;
    }
    const entry = { media, source, graph };
    mediaGraphsByElement.set(media, entry);
    mediaGraphs.add(entry);
    return true;
  };
  const activateFallback = async (mediaList) => {
    if (!state.enabled || outputEdges.size) return false;
    const AudioContextConstructor = window.AudioContext || window.webkitAudioContext;
    if (!AudioContextConstructor) throw new Error("Web Audio is not available in this browser.");
    if (!fallbackContext) fallbackContext = new AudioContextConstructor();
    if (fallbackContext.state === "suspended") {
      try {
        await fallbackContext.resume();
      } catch (error) {
        console.warn("rustify: audio processing needs a Spotify-page gesture", error);
        setStatus("Click Spotify's player to activate audio processing.");
        return false;
      }
    }
    if (fallbackContext.state !== "running") {
      setStatus("Click Spotify's player to activate audio processing.");
      return false;
    }
    let attached = false;
    let failure = "";
    for (const media of mediaList) {
      try {
        attached = attachMedia(media) || attached;
      } catch (error) {
        console.error("rustify: could not attach equalizer to media", error);
        failure = error instanceof Error ? error.message : "Audio processing failed.";
      }
    }
    if (failure) {
      setStatus(attached ?
        `Equalizer is on, but a media source could not be processed: ${failure}` : failure);
    } else {
      setStatus(attached ? "Equalizer is on." : "Equalizer is on; waiting for Spotify audio.");
    }
    return attached;
  };
  const activate = async () => {
    syncConnections();
    if (outputEdges.size) {
      setStatus("Equalizer is on.");
      return;
    }
    const media = activeMedia();
    if (!media.length) {
      setStatus("Equalizer is on; waiting for Spotify audio.");
      return;
    }
    await activateFallback(media);
  };
  const setSetting = async (command) => {
    const [field, first, second] = String(command).split(":");
    if (field === "enabled") {
      state.enabled = first === "1";
      if (!state.enabled) {
        syncConnections();
        setStatus("Equalizer off");
        return;
      }
      try {
        await activate();
      } catch (error) {
        console.error("rustify: could not enable equalizer", error);
        state.enabled = false;
        syncConnections();
        setStatus(error instanceof Error ? error.message : "Equalizer could not be enabled.");
      }
      return;
    }
    if (field === "preamp") {
      const value = Number(first);
      if (!Number.isFinite(value)) return;
      state.preamp = clamp(value);
    } else if (field === "band") {
      const index = Number(first);
      const value = Number(second);
      if (!Number.isInteger(index) || index < 0 || index >= FREQUENCIES.length ||
          !Number.isFinite(value)) return;
      state.bands[index] = clamp(value);
      state.preset = "Custom";
    } else if (field === "preset") {
      if (first === "Custom") {
        state.preset = "Custom";
      } else if (Object.hasOwn(PRESETS, first)) {
        state.preset = first;
        state.bands = [...PRESETS[first]];
      } else {
        return;
      }
    } else {
      return;
    }
    updateGraphs();
    saveSettings();
    sendState();
  };
  loadSettings();
  window.__spotifyRsEqualizer = {
    getState,
    requestState: sendState,
    setSetting
  };
  document.addEventListener("play", (event) => {
    if (!state.enabled || !(event.target instanceof HTMLMediaElement)) return;
    if (outputEdges.size) return;
    setTimeout(() => {
      if (!state.enabled || outputEdges.size) return;
      activateFallback([...new Set([...activeMedia(), event.target])]).catch((error) => {
        console.error("rustify: could not process Spotify audio", error);
        setStatus(error instanceof Error ? error.message : "Audio processing failed.");
      });
    }, 100);
  }, true);
  const activateOnGesture = () => {
    if (!state.enabled || outputEdges.size) return;
    activateFallback(Array.from(document.querySelectorAll("audio,video"))).catch((error) => {
      console.error("rustify: could not resume equalizer audio", error);
      setStatus(error instanceof Error ? error.message : "Audio processing failed.");
    });
  };
  document.addEventListener("pointerdown", activateOnGesture, true);
  document.addEventListener("keydown", activateOnGesture, true);
  setInterval(() => {
    for (const entry of mediaGraphs) {
      if (!entry.media.isConnected) mediaGraphs.delete(entry);
    }
  }, 10000);

  if (SHOW_PAGE_BUTTON) {
    const installButton = () => {
      if (!document.body || document.getElementById("spotify-rs-eq-launcher")) return;
      const style = document.createElement("style");
      style.textContent = `
        #spotify-rs-eq-launcher {
          position:fixed;right:24px;bottom:108px;z-index:2147483000;
          border:0;border-radius:999px;padding:10px 16px;color:#fff;
          background:#e5484d;font:600 13px system-ui,sans-serif;
          cursor:pointer;box-shadow:0 5px 24px #0009;
        }
      `;
      const button = document.createElement("button");
      button.id = "spotify-rs-eq-launcher";
      button.type = "button";
      button.textContent = "EQ";
      button.setAttribute("aria-label", "Open Equalizer");
      button.addEventListener("click", () => window.ipc?.postMessage("eq"));
      (document.head || document.documentElement).appendChild(style);
      document.body.appendChild(button);
    };
    if (document.readyState === "loading") {
      document.addEventListener("DOMContentLoaded", installButton, { once: true });
    } else {
      installButton();
    }
  }
})();
