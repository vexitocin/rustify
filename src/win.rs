//! Windows-only pieces: taskbar thumbnail toolbar (prev / play-pause / next),
//! the window subclass that receives its clicks, and the IPC vocabulary the
//! header and player webviews use to talk to the event loop.

use std::sync::{
    atomic::{AtomicU32, Ordering},
    Mutex,
};

use tao::{event_loop::EventLoopProxy, window::ResizeDirection};
use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, TRUE, WPARAM},
        Graphics::Gdi::{CreateBitmap, DeleteObject},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        },
        UI::{
            Shell::{
                DefSubclassProc, ITaskbarList3, SetWindowSubclass, TaskbarList, THBF_ENABLED,
                THBN_CLICKED, THB_FLAGS, THB_ICON, THB_TOOLTIP, THUMBBUTTON,
            },
            WindowsAndMessaging::{
                CreateIconIndirect, RegisterWindowMessageW, HICON, ICONINFO, WM_COMMAND,
            },
        },
    },
};

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub enum Media {
    Prev,
    PlayPause,
    Next,
}

#[derive(Debug, Clone)]
pub enum UserEvent {
    Drag,
    Minimize,
    ToggleMaximize,
    Close,
    Resize(ResizeDirection),
    Back,
    Forward,
    Reload,
    Playing(bool),
    Media(Media),
    TaskbarButtonCreated,
    Title(String),
}

/// Parse the small text protocol sent through `window.ipc.postMessage`.
pub fn parse_ipc(msg: &str) -> Option<UserEvent> {
    Some(match msg {
        "drag" => UserEvent::Drag,
        "min" => UserEvent::Minimize,
        "max" => UserEvent::ToggleMaximize,
        "close" => UserEvent::Close,
        "back" => UserEvent::Back,
        "fwd" => UserEvent::Forward,
        "reload" => UserEvent::Reload,
        "playing:1" => UserEvent::Playing(true),
        "playing:0" => UserEvent::Playing(false),
        other => {
            let dir = match other.strip_prefix("resize:")? {
                "N" => ResizeDirection::North,
                "S" => ResizeDirection::South,
                "E" => ResizeDirection::East,
                "W" => ResizeDirection::West,
                "NE" => ResizeDirection::NorthEast,
                "NW" => ResizeDirection::NorthWest,
                "SE" => ResizeDirection::SouthEast,
                "SW" => ResizeDirection::SouthWest,
                _ => return None,
            };
            UserEvent::Resize(dir)
        }
    })
}

/// Spotify's web player titles the page "Song • Artist" while a track is
/// loaded; show that as "Song - Artist", otherwise plain "Spotify".
pub fn pretty_title(raw: &str) -> String {
    match raw.trim().split_once(" \u{2022} ") {
        Some((song, artist)) if !song.trim().is_empty() && !artist.trim().is_empty() => {
            format!("{} - {}", song.trim(), artist.trim())
        }
        _ => "Spotify".to_string(),
    }
}

/// JS that performs a media command inside the Spotify page.
pub fn media_js(cmd: Media) -> &'static str {
    match cmd {
        Media::PlayPause => {
            r#"(()=>{const b=document.querySelector('[data-testid="control-button-playpause"]');
if(b){b.click();return;}
document.querySelectorAll('audio,video').forEach(m=>{m.paused?m.play():m.pause()});})()"#
        }
        Media::Next => {
            r#"document.querySelector('[data-testid="control-button-skip-forward"]')?.click()"#
        }
        Media::Prev => {
            r#"document.querySelector('[data-testid="control-button-skip-back"]')?.click()"#
        }
    }
}

// ---------------------------------------------------------------------------
// Window subclass (receives the taskbar button clicks)
// ---------------------------------------------------------------------------

pub static PROXY: Mutex<Option<EventLoopProxy<UserEvent>>> = Mutex::new(None);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

const ID_PREV: u32 = 100;
const ID_PLAY: u32 = 101;
const ID_NEXT: u32 = 102;

fn send(ev: UserEvent) {
    if let Ok(guard) = PROXY.lock() {
        if let Some(p) = guard.as_ref() {
            let _ = p.send_event(ev);
        }
    }
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == TASKBAR_CREATED_MSG.load(Ordering::Relaxed) && msg != 0 {
        send(UserEvent::TaskbarButtonCreated);
    } else if msg == WM_COMMAND && ((wparam.0 >> 16) & 0xFFFF) as u32 == THBN_CLICKED {
        match (wparam.0 & 0xFFFF) as u32 {
            ID_PREV => send(UserEvent::Media(Media::Prev)),
            ID_PLAY => send(UserEvent::Media(Media::PlayPause)),
            ID_NEXT => send(UserEvent::Media(Media::Next)),
            _ => {}
        }
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

pub fn install_subclass(hwnd: isize) {
    unsafe {
        let msg = RegisterWindowMessageW(w!("TaskbarButtonCreated"));
        TASKBAR_CREATED_MSG.store(msg, Ordering::Relaxed);
        let _ = SetWindowSubclass(hwnd_from(hwnd), Some(subclass_proc), 0x5350_4F54, 0);
    }
}

fn hwnd_from(h: isize) -> HWND {
    HWND(h as *mut core::ffi::c_void)
}

// ---------------------------------------------------------------------------
// Thumbnail toolbar
// ---------------------------------------------------------------------------

pub struct ThumbBar {
    list: ITaskbarList3,
    hwnd: HWND,
    prev: HICON,
    play: HICON,
    pause: HICON,
    next: HICON,
    added: bool,
}

impl ThumbBar {
    pub fn new(hwnd: isize) -> Option<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let list: ITaskbarList3 =
                CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok()?;
            list.HrInit().ok()?;
            Some(Self {
                list,
                hwnd: hwnd_from(hwnd),
                prev: glyph_icon(glyph_prev)?,
                play: glyph_icon(glyph_play)?,
                pause: glyph_icon(glyph_pause)?,
                next: glyph_icon(glyph_next)?,
                added: false,
            })
        }
    }

    pub fn is_added(&self) -> bool {
        self.added
    }

    /// Returns true once the buttons are on the taskbar thumbnail.
    pub fn try_add(&mut self) -> bool {
        if self.added {
            return true;
        }
        let buttons = [
            button(ID_PREV, self.prev, "Previous"),
            button(ID_PLAY, self.play, "Play"),
            button(ID_NEXT, self.next, "Next"),
        ];
        self.added = unsafe { self.list.ThumbBarAddButtons(self.hwnd, &buttons).is_ok() };
        self.added
    }

    pub fn set_playing(&self, playing: bool) {
        if !self.added {
            return;
        }
        let (icon, tip) = if playing {
            (self.pause, "Pause")
        } else {
            (self.play, "Play")
        };
        let b = [button(ID_PLAY, icon, tip)];
        unsafe {
            let _ = self.list.ThumbBarUpdateButtons(self.hwnd, &b);
        }
    }
}

fn button(id: u32, icon: HICON, tip: &str) -> THUMBBUTTON {
    let mut b = THUMBBUTTON::default();
    b.dwMask = THB_ICON | THB_TOOLTIP | THB_FLAGS;
    b.iId = id;
    b.hIcon = icon;
    b.dwFlags = THBF_ENABLED;
    for (i, c) in tip.encode_utf16().take(259).enumerate() {
        b.szTip[i] = c;
    }
    b
}

// ---------------------------------------------------------------------------
// Glyph rendering (white shapes on transparent, 4x4 supersampled)
// ---------------------------------------------------------------------------

type Tri = [(f32, f32); 3];

fn in_tri(p: (f32, f32), t: &Tri) -> bool {
    let s = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
        (a.0 - c.0) * (b.1 - c.1) - (b.0 - c.0) * (a.1 - c.1)
    };
    let (d1, d2, d3) = (s(p, t[0], t[1]), s(p, t[1], t[2]), s(p, t[2], t[0]));
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

fn in_rect(p: (f32, f32), x0: f32, y0: f32, x1: f32, y1: f32) -> bool {
    p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1
}

// Shapes are defined on a 24x24 grid.
fn glyph_play(p: (f32, f32)) -> bool {
    in_tri(p, &[(7.0, 4.0), (7.0, 20.0), (20.0, 12.0)])
}
fn glyph_pause(p: (f32, f32)) -> bool {
    in_rect(p, 6.0, 4.5, 10.0, 19.5) || in_rect(p, 14.0, 4.5, 18.0, 19.5)
}
fn glyph_next(p: (f32, f32)) -> bool {
    in_tri(p, &[(4.0, 5.0), (4.0, 19.0), (15.0, 12.0)]) || in_rect(p, 16.0, 5.0, 19.5, 19.0)
}
fn glyph_prev(p: (f32, f32)) -> bool {
    in_tri(p, &[(20.0, 5.0), (20.0, 19.0), (9.0, 12.0)]) || in_rect(p, 4.5, 5.0, 8.0, 19.0)
}

fn glyph_icon(shape: fn((f32, f32)) -> bool) -> Option<HICON> {
    const N: usize = 32;
    const SS: usize = 4;
    let mut bgra = vec![0u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let mut hit = 0;
            for sy in 0..SS {
                for sx in 0..SS {
                    let gx = (x as f32 + (sx as f32 + 0.5) / SS as f32) * 24.0 / N as f32;
                    let gy = (y as f32 + (sy as f32 + 0.5) / SS as f32) * 24.0 / N as f32;
                    if shape((gx, gy)) {
                        hit += 1;
                    }
                }
            }
            let a = (hit * 255 / (SS * SS)) as u8;
            let i = (y * N + x) * 4;
            bgra[i] = 255;
            bgra[i + 1] = 255;
            bgra[i + 2] = 255;
            bgra[i + 3] = a;
        }
    }
    unsafe {
        let color = CreateBitmap(N as i32, N as i32, 1, 32, Some(bgra.as_ptr() as *const _));
        let mask = CreateBitmap(N as i32, N as i32, 1, 1, None);
        let info = ICONINFO {
            fIcon: TRUE,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(color);
        let _ = DeleteObject(mask);
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::pretty_title;

    #[test]
    fn titles() {
        assert_eq!(pretty_title("Blinding Lights \u{2022} The Weeknd"), "Blinding Lights - The Weeknd");
        assert_eq!(pretty_title("Spotify \u{2013} Web Player"), "Spotify");
        assert_eq!(pretty_title(""), "Spotify");
    }
}
