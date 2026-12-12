# spotify-rs
A Rust client for Spotify.

## Themes and plugins

The app loads customizations at startup from its data directory:

- Put a CSS theme in `theme.css`.
- Put standalone JavaScript plugins in `plugins/` as `.js` files. They load in
  filename order after the page DOM is ready.

An example theme is available at [`examples/rs.css`](examples/rs.css), containing the main accent color of this project :)
Copy it to the app data directory as `theme.css` to use it.

On Linux and macOS, the default directory is `~/.local/share/spotify-rs` (or
`$XDG_DATA_HOME/spotify-rs` when `XDG_DATA_HOME` is set). On Windows, it is
`%APPDATA%/spotify-rs` when no earlier data-directory environment variable is
available. Restart the app after adding or editing files.

Plugins execute as JavaScript in the Spotify page. Only use scripts you trust.
These are standalone scripts.

The built-in EQ control provides ten frequency bands, presets, and a preamp.
Custom settings are saved locally; the EQ starts disabled each time the app
opens.

On Windows, the taskbar play/pause button follows Spotify's current playback
state.

Audio-ad handling also attempts to skip tracks that Spotify's player identifies
as ads. This relies on Spotify's internal player and may stop working if
Spotify changes it.
