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

## Spicy Lyrics port

The app includes a core port of [Spicy Lyrics](https://github.com/Spikerko/spicy-lyrics):
timed line- and syllable-synced lyrics in a floating panel. The upstream
romanization, dynamic backgrounds, settings, and lyrics manager are not ported.
The port is distributed under AGPL-3.0; see [LICENSE](LICENSE).

Before lyrics are requested, the app asks you to review and accept Spicy Lyrics'
Terms and Privacy Policy. After consent, the service receives the Spotify track
ID and access token; the service and its network providers also receive your IP
address. The port uses the online service only with written permission from its
operators. Its availability and lyrics coverage are controlled by that service.
