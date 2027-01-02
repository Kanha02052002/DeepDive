//! The running interface: windows, input, timers and frames. Window procedures only put what happened into a list; it is
//! handled one at a time outside them, so nothing is ever entered twice.

use crate::access;
use crate::companion::Companion;
use crate::spring::Spring;
use crate::pick::Hit;
use crate::edit;
use crate::mark::Kind;
use crate::paint::{Canvas, R};
use crate::scene::{self, Env, What};
use crate::settings::Settings;
use crate::stage::{Stage, FIELD_PAD};
use crate::story::*;
use crate::text::{Font, Text};
use crate::tray::Tray;
use crate::win::*;
use crate::{Services, Shared};
use deepdive_types::{config::Config, Command, Event, Mode, State};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Power::*;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub use deepdive_types::OWN_INPUT;

pub static FRAMES: AtomicU64 = AtomicU64::new(0);
pub static FRAME_US: AtomicU64 = AtomicU64::new(0);

pub const WM_WAKE: u32 = WM_APP + 1;
pub const WM_TRAY: u32 = WM_APP + 2;
const WM_BAR: u32 = WM_APP + 3;
pub const WM_TYPE: u32 = WM_APP + 4;
/// While a test types into the box, the keyboard stays with the person and the shortcut with the installed DeepDive.
pub static HANDS_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const TRAY_KEY: u32 = NIN_SELECT | NINF_KEY;
const T_HOLD: usize = 1;
const T_ARM: usize = 2;
const T_HIDE: usize = 3;
const T_MODAL: usize = 5;
const T_NEAR: usize = 6;
const T_REST: usize = 7;
/// The mark on a control that was used goes away, and the pointer that waits stays beside the person's own.
const T_USED: usize = 8;
const T_BESIDE: usize = 9;
/// How long a used control stays marked. Pages take longer than this to change.
const USED_MS: u32 = 260;
/// Between two frames of the mark at rest, in thousandths of a second.
const REST_MS: u32 = 100;
/// A shorter press is a tap.
const TAP: Duration = Duration::from_millis(250);

/// Which search is wanted; an older one stops as soon as it notices.
static SEARCH: AtomicU64 = AtomicU64::new(0);
/// What was found, and for which words.
static HITS: Mutex<Option<(String, Vec<Hit>)>> = Mutex::new(None);

#[derive(Debug)]
pub enum In {
    /// A test types: the words so far, or Enter.
    TypeFor(bool),
    Wake,
    Hotkey,
    Timer(usize),
    /// The screen is on.
    Screen(bool),
    Locked(bool),
    Tray(u32),
    Menu(u32),
    Front(isize),
    /// Windows' settings, screens or taskbar changed.
    Changed,
    TaskbarBack,
    FullScreen(bool),
    Move(f32, f32),
    Leave,
    Down(f32, f32),
    Up(f32, f32),
    Right,
    Wheel(f32),
    Key(u16),
    /// Enter, Esc or Tab pressed in a text field; the flag is Shift.
    EditKey(isize, u16, bool),
    EditLeft(isize),
    /// The text of the request has changed.
    Typed,
    Active(isize, bool, isize),
    Set(crate::settings::Msg),
}

thread_local! {
    static INBOX: RefCell<VecDeque<In>> = RefCell::default();
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn push(i: In) {
    INBOX.with_borrow_mut(|b| b.push_back(i));
}

/// Something that must happen while the app is not borrowed, because Windows calls back into it.
/// Never quite nothing: a window that cannot be seen at all takes no keys on some computers.
fn box_alpha(at: f32) -> u8 {
    1 + (at.clamp(0.0, 1.0) * 254.0).round() as u8
}

/// What has become of the control that is pointed at.
#[derive(Clone, Copy, PartialEq)]
enum Used {
    No,
    Now,
    Was,
    Gone,
}

enum Later {
    Menu,
    Quit,
}

/// Handles everything waiting, unless that is already being done further up.
pub fn pump() {
    loop {
        let Some(i) = INBOX.with_borrow_mut(|b| b.pop_front()) else { return };
        let mut i = Some(i);
        let later = APP.with(|a| {
            let mut a = a.try_borrow_mut().ok()?;
            let a = a.as_mut()?;
            Some(a.handle(i.take().unwrap()))
        });
        let Some(later) = later else {
            // Busy further up: that loop will take it from here.
            if let Some(i) = i {
                INBOX.with_borrow_mut(|b| b.push_front(i));
            }
            return;
        };
        match later {
            Some(Later::Menu) => {
                let Some((window, mode)) = APP.with_borrow(|a| a.as_ref().map(|a| (a.island.hwnd, a.story.mode))) else { return };
                unsafe { SetTimer(window, T_MODAL, 15, None) };
                let picked = crate::tray::menu(window, mode);
                unsafe {
                    let _ = KillTimer(window, T_MODAL);
                }
                if picked > 0 {
                    push(In::Menu(picked));
                }
            }
            Some(Later::Quit) => unsafe { PostQuitMessage(0) },
            None => {}
        }
    }
}

pub struct App {
    pub story: Story,
    stage: Stage,
    pub text: Text,
    pub prefs: Prefs,
    island: Surface,
    /// The shadows, below the island in a window that clicks go through.
    shade: Surface,
    shade_drawn: Vec<(R, bool, f32)>,
    monitor: Monitor,
    /// Where the island hangs from.
    anchor: (f32, f32),
    scroll: f32,
    /// The pointer is on the island, and has been for long enough to mean it.
    inside: bool,
    near: bool,
    companion: Companion,
    companion_win: Surface,
    used: Used,
    /// Where the person's pointer was when the waiting one was put beside it.
    beside: (i32, i32),
    /// How far the real text box has faded in over its place in the picture.
    boxed: Spring,
    ring: Vec<Surface>,
    ring_drawn: (Option<R>, f32),
    host: HWND,
    edit: HWND,
    edit_font: Font,
    edit_at: Option<R>,
    tray: Tray,
    pub config: Config,
    pub send: Arc<dyn Fn(Command) + Send + Sync>,
    pub services: Arc<Services>,
    shared: Arc<Shared>,
    /// Who had the keyboard before the person opened the island.
    before: HWND,
    held: Option<Instant>,
    /// What was pressed; it has to be the same when the button is let go.
    down: Option<Act>,
    talking: bool,
    key: (u32, u16),
    settings: Option<Settings>,
    moving: bool,
    last: Option<Instant>,
    start: Instant,
    full_screen: bool,
    /// Nobody can see it: the screen is off, or locked.
    dark: bool,
    locked: bool,
    power: Option<HPOWERNOTIFY>,
    /// The mark's timer runs. What it has drawn is kept until anything else changes, so a round is drawn only once.
    turning: bool,
    round: Vec<Vec<u8>>,
    hook: HWINEVENTHOOK,
    announced: Option<View>,
}

fn point(l: LPARAM) -> (f32, f32) {
    ((l.0 & 0xFFFF) as i16 as f32, (l.0 >> 16 & 0xFFFF) as i16 as f32)
}

pub fn own_input() -> bool {
    unsafe { GetMessageExtraInfo().0 as usize == OWN_INPUT }
}

extern "system" fn island_proc(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    let back = taskbar_message();
    let to_screen = |l: LPARAM| {
        let (x, y) = point(l);
        let mut p = POINT { x: x as i32, y: y as i32 };
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(h, &mut p);
        }
        (p.x as f32, p.y as f32)
    };
    let i = match m {
        WM_GETOBJECT => {
            if let Some(r) = access::object(h, wp, l) {
                return r;
            }
            return unsafe { DefWindowProcW(h, m, wp, l) };
        }
        WM_WAKE | WM_NULL => In::Wake,
        WM_HOTKEY => In::Hotkey,
        WM_TYPE => In::TypeFor(wp.0 != 0),
        WM_COMMAND => In::Menu(wp.0 as u32),
        WM_TIMER => In::Timer(wp.0),
        WM_TRAY => In::Tray(l.0 as u32 & 0xFFFF),
        WM_BAR if wp.0 as u32 == ABN_FULLSCREENAPP => In::FullScreen(l.0 != 0),
        WM_WTSSESSION_CHANGE if matches!(wp.0 as u32, WTS_SESSION_LOCK | WTS_SESSION_UNLOCK) => In::Locked(wp.0 as u32 == WTS_SESSION_LOCK),
        WM_POWERBROADCAST if wp.0 as u32 == PBT_POWERSETTINGCHANGE => In::Screen(unsafe { (*(l.0 as *const POWERBROADCAST_SETTING)).Data[0] } != 0),
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED | WM_THEMECHANGED | WM_SYSCOLORCHANGE => In::Changed,
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
            let (x, y) = to_screen(l);
            In::Move(x, y)
        }
        windows::Win32::UI::Controls::WM_MOUSELEAVE => In::Leave,
        WM_LBUTTONDOWN if !own_input() => {
            let (x, y) = to_screen(l);
            In::Down(x, y)
        }
        WM_LBUTTONUP if !own_input() => {
            let (x, y) = to_screen(l);
            In::Up(x, y)
        }
        WM_RBUTTONUP if !own_input() => In::Right,
        WM_MOUSEWHEEL => In::Wheel((wp.0 >> 16 & 0xFFFF) as i16 as f32 / 120.0),
        WM_KEYDOWN | WM_SYSKEYDOWN if !own_input() => In::Key(wp.0 as u16),
        WM_ACTIVATE => {
            push(In::Active(h.0 as isize, wp.0 & 0xFFFF != 0, l.0));
            pump();
            return unsafe { DefWindowProcW(h, m, wp, l) }; // this is what makes it hear keys at once
        }
        _ if m == back => In::TaskbarBack,
        _ => return unsafe { DefWindowProcW(h, m, wp, l) },
    };
    push(i);
    pump();
    LRESULT(0)
}

fn taskbar_message() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

extern "system" fn passive_proc(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, wp, l) }
}

extern "system" fn host_proc(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_CTLCOLOREDIT => return edit::colours(wp),
        WM_COMMAND if (wp.0 >> 16) as u32 & 0xFFFF == EN_CHANGE => {
            push(In::Typed);
            pump();
        }
        WM_ACTIVATE => {
            push(In::Active(h.0 as isize, wp.0 & 0xFFFF != 0, l.0));
            pump();
        }
        WM_SETFOCUS => unsafe {
            if let Ok(e) = GetWindow(h, GW_CHILD) {
                let _ = SetFocus(e);
            }
            return LRESULT(0);
        },
        _ => {}
    }
    unsafe { DefWindowProcW(h, m, wp, l) }
}

extern "system" fn front_changed(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    push(In::Front(h.0 as isize));
    pump();
}

fn class(name: windows::core::PCWSTR, proc: WNDPROC) {
    unsafe {
        let c = WNDCLASSW { lpfnWndProc: proc, hInstance: instance(), lpszClassName: name, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
        RegisterClassW(&c); // fails harmlessly when it is already there
    }
}

pub fn run(config: Config, send: Arc<dyn Fn(Command) + Send + Sync>, services: Arc<Services>, shared: Arc<Shared>) -> windows::core::Result<()> {
    class(w!("DeepDiveIsland"), Some(island_proc));
    class(w!("DeepDivePassive"), Some(passive_proc));
    class(w!("DeepDiveShade"), Some(passive_proc));
    class(w!("DeepDiveBox"), Some(host_proc));
    crate::settings::register();
    let app = App::new(config, send, services, shared.clone())?;
    let window = app.island.hwnd;
    APP.set(Some(app));
    shared.window.store(window.0 as isize, std::sync::atomic::Ordering::SeqCst);
    push(In::Wake);
    push(In::Front(unsafe { GetForegroundWindow().0 as isize }));
    APP.with_borrow_mut(|a| a.as_mut().unwrap().refresh());
    pump();
    let mut m = MSG::default();
    'all: loop {
        if APP.with_borrow(|a| a.as_ref().is_some_and(|a| a.moving || a.settings.as_ref().is_some_and(|s| s.busy()))) {
            unsafe {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    if m.message == WM_QUIT {
                        break 'all;
                    }
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            APP.with_borrow_mut(|a| {
                let a = a.as_mut().unwrap();
                if a.moving {
                    a.frame();
                }
                a.with_settings(|s, a| if s.busy() { s.tick(a) });
            });
            // Waits for the screen's next refresh. Comes back at once when the screen is off or remote.
            let t = Instant::now();
            let ok = unsafe { DwmFlush() }.is_ok();
            if !ok || t.elapsed() < Duration::from_millis(1) {
                std::thread::sleep(Duration::from_millis(7));
            }
        } else {
            unsafe {
                if GetMessageW(&mut m, None, 0, 0).0 <= 0 {
                    break;
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
    shared.window.store(0, std::sync::atomic::Ordering::SeqCst);
    let app = APP.take();
    drop(app);
    Ok(())
}

impl Drop for App {
    fn drop(&mut self) {
        self.settings = None;
        unsafe {
            let _ = UnhookWinEvent(self.hook);
            let _ = UnregisterHotKey(self.island.hwnd, 1);
            let _ = WTSUnRegisterSessionNotification(self.island.hwnd);
            if let Some(p) = self.power {
                let _ = UnregisterPowerSettingNotification(p);
            }
            let mut bar = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: self.island.hwnd, ..Default::default() };
            SHAppBarMessage(ABM_REMOVE, &mut bar);
            let _ = DestroyWindow(self.host);
        }
        self.tray.remove();
        access::forget(self.island.hwnd);
    }
}

impl App {
    fn new(config: Config, send: Arc<dyn Fn(Command) + Send + Sync>, services: Arc<Services>, shared: Arc<Shared>) -> windows::core::Result<Self> {
        let prefs = prefs();
        let monitor = monitor_of(None).ok_or_else(windows::core::Error::from_win32)?;
        // Windows keeps a window above the one that owns it.
        let shade = Surface::new(w!("DeepDiveShade"), w!("DeepDive shadow"), false, None)?;
        let island = Surface::new(w!("DeepDiveIsland"), w!("DeepDive"), true, Some(shade.hwnd))?;
        let companion_win = Surface::new(w!("DeepDivePassive"), w!("DeepDive pointer"), false, None)?;
        edit::set_theme(&prefs.theme);
        let (host, edit) = unsafe {
            let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
            let host = CreateWindowExW(ex, w!("DeepDiveBox"), w!("DeepDive, type a request"), WS_POPUP | WS_CLIPCHILDREN, 0, 0, 10, 10, island.hwnd, None, instance(), None)?;
            (host, edit::make(host, "Ask, or say what to do", "Request", edit::Kind::Line)?)
        };
        edit::give_arrows(edit);
        let mut story = Story::new(config.mode, &config.shortcut);
        story.send = config.voice.send;
        let tray = Tray::new(island.hwnd, monitor.scale);
        let key = parse_shortcut(&config.shortcut).unwrap_or_default();
        story.shortcut_taken = !HANDS_OFF.load(Relaxed) && !register(island.hwnd, key);
        let hook = unsafe {
            let mut bar = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: island.hwnd, uCallbackMessage: WM_BAR, ..Default::default() };
            SHAppBarMessage(ABM_NEW, &mut bar); // only to be told about full-screen programs; no space is reserved
            SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(front_changed), 0, 0, WINEVENT_OUTOFCONTEXT)
        };
        // To be told when nobody can see the island, so that its mark can stand still.
        let power = unsafe {
            let _ = WTSRegisterSessionNotification(island.hwnd, NOTIFY_FOR_THIS_SESSION);
            RegisterPowerSettingNotification(HANDLE(island.hwnd.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE).ok()
        };
        let mut app = Self {
            story, stage: Stage::new(), text: Text::new(), prefs, island, shade, shade_drawn: Vec::new(), monitor, anchor: (0.0, 0.0), scroll: 0.0, inside: false, near: false, companion: Companion::new(),
            companion_win, used: Used::No, beside: (0, 0), boxed: Spring::new(0.0), ring: Vec::new(), ring_drawn: (None, 0.0), host, edit, edit_font: Font::default(), edit_at: None, tray, config,
            send, services, shared, before: HWND::default(), held: None, down: None, talking: false, key, settings: None, moving: false, last: None,
            start: Instant::now(), full_screen: false, dark: false, locked: false, power, turning: false, round: Vec::new(), hook, announced: None,
        };
        if app.story.shortcut_taken {
            let text = format!("{} is used by another program, so the shortcut is off. Choose another one in Settings", app.story.shortcut);
            let e = app.story.apply(Event::Note { job: 0, text, problem: true }, 0);
            app.effects(e);
        }
        app.settle_on(app.monitor);
        Ok(app)
    }

    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn motion(&self) -> bool {
        self.config.look.motion && self.prefs.motion
    }

    fn place(&self) -> f32 {
        match self.config.look.place.as_str() {
            "left" => 0.0,
            "right" => 1.0,
            _ => 0.5,
        }
    }

    fn settle_on(&mut self, m: Monitor) {
        self.monitor = m;
        let (p, edge) = (self.place(), (scene::SIDE * m.scale).round());
        self.anchor = ((m.free.x + edge + (m.free.w - 2.0 * edge) * p).round(), m.free.y + (scene::TOP * m.scale).round());
    }

    fn follow(&mut self, window: Option<HWND>) {
        let to = if self.config.look.follow_screen { monitor_of(window) } else { monitor_of(None) };
        if let Some(m) = to.filter(|m| *m != self.monitor) {
            self.settle_on(m);
            self.stage = Stage::new(); // appears there; flying across screens would only distract
            let now = self.now();
            self.story.moved(now);
            self.refresh();
        }
    }

    // ---- what happened

    fn handle(&mut self, i: In) -> Option<Later> {
        match i {
            In::Wake => {
                let news = std::mem::take(&mut *self.shared.queue.lock().unwrap());
                for e in news {
                    self.event(e);
                }
                let hits = HITS.lock().unwrap().take();
                if let Some((typed, hits)) = hits {
                    let (now, was) = (self.now(), self.story.chosen(u64::MAX));
                    self.story.found(&typed, hits, now);
                    self.refresh();
                    if self.story.chosen(u64::MAX) != was {
                        self.tell_row();
                    }
                }
                self.with_settings(|s, a| s.news(a));
                for p in access::take_presses() {
                    if p.window == self.island.hwnd.0 as isize {
                        if p.focus {
                            self.take_keyboard(self.island.hwnd);
                            self.stage.touch.focus = Some(p.key);
                            self.refresh();
                        } else if let Some(a) = self.stage.item(p.key).filter(|i| !i.off).and_then(|i| i.act.clone()) {
                            return self.act(a);
                        }
                    } else {
                        self.with_settings(|s, a| s.press(p.key, p.focus, a));
                    }
                }
            }
            In::Hotkey => {
                if self.held.is_none() {
                    self.held = Some(Instant::now());
                    self.timer(T_HOLD, 15);
                }
            }
            In::Timer(T_HOLD) => self.holding(),
            In::Timer(T_ARM) => {
                self.stop_timer(T_ARM);
                self.refresh();
            }
            In::Timer(T_HIDE) => {
                self.stop_timer(T_HIDE);
                if self.inside || self.stage.touch.hover.is_some() || self.stage.touch.focus.is_some() {
                    self.timer(T_HIDE, 2000);
                } else if matches!(self.story.view(), View::Done(_) | View::Reply(_) | View::Problem(_)) {
                    return self.act(Act::Close);
                }
            }
            In::Timer(T_NEAR) => {
                self.stop_timer(T_NEAR);
                // A button the pointer has come for stays where it is.
                let aimed = self.inside && self.stage.touch.hover.is_some_and(|k| k.0 == "stop" || k.0 == "close");
                if self.near != self.inside && !aimed {
                    self.near = self.inside;
                    self.refresh();
                }
            }
            In::Timer(T_MODAL) => {
                if self.moving {
                    self.frame();
                }
            }
            In::Timer(T_REST) => self.turn(),
            In::Timer(T_USED) => {
                self.stop_timer(T_USED);
                self.used = Used::Gone;
                self.refresh();
            }
            In::Timer(T_BESIDE) => self.stay_beside(),
            In::Timer(_) => {}
            In::Screen(on) => {
                self.dark = !on;
                self.keep_turning();
            }
            In::Locked(on) => {
                self.locked = on;
                self.keep_turning();
            }
            In::Tray(m) => match m {
                // A click, or Enter or Space on the icon.
                NIN_SELECT | TRAY_KEY => return self.summon(),
                WM_CONTEXTMENU => return Some(Later::Menu),
                _ => {}
            },
            In::TypeFor(enter) => {
                if enter {
                    return self.act(Act::Submit);
                }
                if !self.story.typing {
                    self.act(Act::Open);
                }
                let text = self.shared.typed.lock().unwrap().clone();
                edit::set(self.edit, &text);
                push(In::Typed);
            }
            In::Right => return Some(Later::Menu),
            In::Menu(id) => {
                let a = match id {
                    1 => return self.summon(),
                    2 => Act::Mode(Mode::Preview),
                    3 => Act::Mode(Mode::Guide),
                    4 => Act::Mode(Mode::Live),
                    5 => Act::Settings,
                    6 => Act::Undo(1),
                    _ => Act::Quit,
                };
                return self.act(a);
            }
            In::Front(h) => {
                let h = HWND(h as _);
                if !h.is_invalid() && !ours(h) && !shell_window(h) {
                    self.story.target = Some(h.0 as isize);
                    self.follow(Some(h));
                }
            }
            In::Changed | In::TaskbarBack => {
                if matches!(i, In::TaskbarBack) {
                    self.tray.add();
                }
                self.prefs = prefs();
                edit::set_theme(&self.prefs.theme);
                let near = self.story.target.map(|h| HWND(h as _)).filter(|h| unsafe { IsWindow(*h) }.as_bool());
                let m = if self.config.look.follow_screen { monitor_of(near) } else { monitor_of(None) };
                self.text.forget_fonts();
                self.settle_on(m.unwrap_or(self.monitor));
                self.companion.leave();
                self.companion.finish();
                self.refresh();
                self.with_settings(|s, a| s.look_changed(a));
            }
            In::FullScreen(on) => {
                self.full_screen = on;
                self.refresh();
            }
            In::Move(x, y) => {
                self.inside(true);
                let hover = self.stage.hit(x - self.anchor.0, y - self.anchor.1).map(|i| i.key);
                if hover != self.stage.touch.hover {
                    self.stage.touch.hover = hover;
                    self.wake_frames();
                    if !self.near {
                        self.timer(T_NEAR, 120);
                    }
                }
            }
            In::Leave => {
                self.inside(false);
                (self.stage.touch.hover, self.stage.touch.down) = (None, None);
                self.wake_frames();
            }
            In::Down(x, y) => {
                self.stage.touch.down = self.stage.hit(x - self.anchor.0, y - self.anchor.1).filter(|i| !i.off).map(|i| i.key);
                // A line that has only just moved under the pointer was not the one aimed at.
                if self.stage.touch.down.is_some_and(|k| k.0 == "row") && self.story.typing && !self.story.settled(self.now()) {
                    self.stage.touch.down = None;
                }
                self.down = self.stage.touch.down.and_then(|k| self.stage.item(k)).and_then(|i| i.act.clone());
                self.wake_frames();
            }
            In::Up(x, y) => {
                let down = self.stage.touch.down.take();
                self.wake_frames();
                let hit = self.stage.hit(x - self.anchor.0, y - self.anchor.1).filter(|i| Some(i.key) == down && !i.off && i.act == self.down);
                if let Some(a) = hit.and_then(|i| i.act.clone()) {
                    return self.act(a);
                }
            }
            In::Wheel(n) => {
                let most = self.stage.scene.scroll_max;
                if most > 0.0 {
                    self.scroll = (self.scroll - n * 54.0 * self.monitor.scale).clamp(0.0, most);
                    self.refresh();
                }
            }
            In::Key(k) => return self.key(k),
            In::EditKey(h, k, shift) if h == self.edit.0 as isize => match VIRTUAL_KEY(k) {
                VK_RETURN => return self.act(Act::Submit),
                VK_ESCAPE => return self.act(Act::Close),
                VK_UP | VK_DOWN => {
                    let n = self.rows();
                    if self.story.step_pick(if VIRTUAL_KEY(k) == VK_DOWN { 1 } else { -1 }, n) {
                        self.refresh();
                        self.tell_row();
                    }
                }
                VK_TAB => {
                    let stops = self.stage.stops();
                    let to = if shift { stops.last() } else { stops.first() };
                    self.stage.touch.focus = to.copied();
                    unsafe {
                        let _ = SetForegroundWindow(self.island.hwnd);
                        let _ = SetFocus(self.island.hwnd);
                    }
                    self.refresh();
                }
                _ => {}
            },
            In::EditKey(h, k, shift) => self.with_settings(|s, a| s.edit_key(h, k, shift, a)),
            In::Typed => {
                if self.story.typing {
                    self.story.type_in(&edit::text(self.edit));
                    self.search();
                    self.refresh();
                }
            }
            In::EditLeft(h) => self.with_settings(|s, a| s.edit_left(h, a)),
            In::Active(h, on, other) => self.active(h, on, other),
            In::Set(m) => {
                if self.settings.is_some() {
                    self.with_settings(|s, a| s.handle(m, a));
                    if self.settings.as_ref().is_some_and(|s| s.closed) {
                        self.settings = None;
                    }
                }
            }
        }
        None
    }

    /// Lets the settings window use the rest of the app while it is taken out of it.
    fn with_settings(&mut self, f: impl FnOnce(&mut Settings, &mut App)) {
        if let Some(mut s) = self.settings.take() {
            f(&mut s, self);
            self.settings = Some(s);
        }
    }

    fn event(&mut self, e: Event) {
        let now = self.now();
        if let Event::Loudness { level } = e {
            let over = self.story.hear(level);
            self.stage.level = level;
            self.wake_frames();
            if over {
                self.act(Act::Talk(false));
            }
            return;
        }
        if let Event::NameHeard { text, ok } = &e {
            return self.with_settings(|s, a| s.heard(text, *ok, a));
        }
        let acted = matches!(e, Event::State { state: State::Acting });
        let moved_on = matches!(e, Event::State { state: State::Waiting | State::Thinking }) && self.used == Used::Now;
        let window = if let Event::Following { window: Some(w) } = &e { Some(w.id) } else { None };
        let fx = self.story.apply(e, now);
        if let Some(w) = window {
            self.follow(Some(HWND(w as _)));
        }
        if acted {
            self.companion.act();
            self.used = Used::Now;
        }
        // It marks what is used, not what comes in its place.
        if moved_on {
            self.used = Used::Was;
            self.timer(T_USED, USED_MS);
        }
        self.effects(fx);
        self.refresh();
    }

    fn act(&mut self, a: Act) -> Option<Later> {
        let now = self.now();
        let a = match a {
            Act::Submit => {
                let words = edit::text(self.edit);
                let row = self.story.chosen(now).filter(|_| self.story.pick.is_some_and(|p| p < self.rows()));
                match row {
                    Some(a) => a,
                    None if words.trim().is_empty() => return None,
                    None => Act::Run(words),
                }
            }
            a => a,
        };
        let a = match a {
            Act::Run(words) if crate::story::leaves(&words, self.story.busy()) => Act::Quit,
            a => a,
        };
        let opened = matches!(a, Act::Open | Act::Again(_));
        if let (Act::Open, View::Asking(_)) = (&a, self.story.view()) {
            // The shortcut or the tray while a question is up: answer it with the keyboard.
            self.take_keyboard(self.island.hwnd);
            self.stage.touch.focus = self.stage.scene.first;
            self.refresh();
            return None;
        }
        let quit = a == Act::Quit;
        let was = self.story.view();
        if self.story.typing && matches!(a, Act::Run(_) | Act::File { .. } | Act::App(_)) {
            edit::set(self.edit, "");
        }
        let fx = self.story.act(a, now);
        if !self.story.typing {
            SEARCH.fetch_add(1, Relaxed); // nobody is waiting for it any more
        }
        self.effects(fx);
        self.refresh();
        if opened {
            self.take_keyboard(self.host);
            if !HANDS_OFF.load(Relaxed) {
                unsafe {
                    let _ = SetFocus(self.edit);
                }
            }
            push(In::Typed); // what was left in the box last time is still there
        } else if self.story.view() != was && self.story.view() != View::Typing {
            self.give_back();
        }
        quit.then_some(Later::Quit)
    }

    /// The shortcut or the icon near the clock. A question or a list is answered with the keyboard; otherwise the box opens.
    fn summon(&mut self) -> Option<Later> {
        let list = matches!(self.story.view(), View::Reply(id) if self.story.choices(id).is_some());
        if list && unsafe { GetForegroundWindow() } != self.island.hwnd {
            self.take_keyboard(self.island.hwnd);
            self.stage.touch.focus = self.stage.scene.first;
            self.refresh();
            return None;
        }
        self.act(Act::Open)
    }

    /// Passing over the island on the way somewhere else changes nothing; staying does.
    fn inside(&mut self, on: bool) {
        if self.inside != on {
            self.inside = on;
            self.timer(T_NEAR, if on { 120 } else { 250 });
        }
    }

    /// Says which line Enter takes, for someone who cannot see it. The keyboard itself stays in the text box.
    fn tell_row(&self) {
        let row = self.story.pick.and_then(|p| self.stage.item(("row", p as u32)));
        if let Some(What::Chip { name, place, end, .. }) = row.map(|i| &i.what) {
            access::tell(self.island.hwnd, &format!("{name}, {place}, {end}"), true);
        }
    }

    /// How many lines of the list are on show.
    fn rows(&self) -> usize {
        self.stage.scene.items.iter().filter(|i| i.key.0 == "row").count()
    }

    /// Looks for apps and files on a thread of its own, once the person pauses for a moment. With nothing typed yet it only
    /// gets the list of apps ready.
    fn search(&self) {
        let mine = SEARCH.fetch_add(1, Relaxed) + 1;
        let typed = self.story.typed.clone();
        if typed.trim().chars().count() == 1 {
            return;
        }
        let (services, window) = (self.services.clone(), self.island.hwnd.0 as isize);
        std::thread::spawn(move || {
            let wanted = || SEARCH.load(Relaxed) == mine;
            std::thread::sleep(Duration::from_millis(120));
            if wanted() {
                (services.suggest)(typed.trim(), &wanted, &mut |hits| {
                    if wanted() {
                        *HITS.lock().unwrap() = Some((typed.clone(), hits));
                        unsafe {
                            let _ = PostMessageW(HWND(window as _), WM_NULL, WPARAM(0), LPARAM(0));
                        }
                    }
                });
            }
        });
    }

    fn effects(&mut self, fx: Vec<Effect>) {
        for e in fx {
            match e {
                Effect::Send(c) => (self.send)(c),
                Effect::Tell { text, now } => access::tell(self.island.hwnd, &text, now),
                Effect::Fill(s) => edit::set(self.edit, &s),
                Effect::Settings => self.open_settings(),
                Effect::Point { rect, label } => {
                    if !self.config.look.companion {
                        continue;
                    }
                    let to = R::new(rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32);
                    let Some(m) = monitor_at(to.x + to.w / 2.0, to.y + to.h / 2.0) else { continue };
                    self.used = Used::No;
                    self.stop_timer(T_USED);
                    self.companion.scale = m.scale;
                    let label = if label.trim().is_empty() { String::new() } else { quoted(&label) };
                    self.companion.say(&label, &self.text, self.prefs.zoom);
                    self.companion.go(to, m.whole, self.home());
                    self.wake_frames();
                }
            }
        }
    }

    fn home(&self) -> (f32, f32) {
        (self.anchor.0 + self.stage.shape().x + self.stage.shape().w / 2.0, self.anchor.1 + self.stage.shape().h / 2.0)
    }

    fn holding(&mut self) {
        let down = |k: u16| unsafe { GetAsyncKeyState(k as i32) } < 0;
        let (mods, key) = self.key;
        let mods_down = [(1, VK_MENU.0), (2, VK_CONTROL.0), (4, VK_SHIFT.0)].iter().all(|(b, k)| mods & b == 0 || down(*k)) && (mods & 8 == 0 || down(VK_LWIN.0) || down(VK_RWIN.0));
        let since = self.held.map(|h| h.elapsed()).unwrap_or_default();
        let still = down(key) && mods_down && since < Duration::from_secs(60);
        let now = self.now();
        if still && !self.talking && since >= TAP {
            self.talking = true;
            let fx = self.story.act(Act::Talk(true), now);
            self.effects(fx);
            self.refresh();
        }
        if !still {
            self.stop_timer(T_HOLD);
            self.held = None;
            if self.talking {
                self.talking = false;
                let fx = self.story.act(Act::Talk(false), now);
                self.effects(fx);
                self.refresh();
            } else if self.story.ear == Ear::On {
                self.act(Act::Talk(false)); // a tap ends what the microphone button began
            } else if self.story.typing && unsafe { GetForegroundWindow() } == self.host {
                self.act(Act::Close);
            } else {
                self.summon();
            }
        }
    }

    fn key(&mut self, k: u16) -> Option<Later> {
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        let focus = self.stage.touch.focus;
        match VIRTUAL_KEY(k) {
            VK_ESCAPE => {
                self.stage.touch.focus = None;
                if self.story.typing {
                    return self.act(Act::Close);
                }
                self.give_back();
                self.refresh();
            }
            VK_TAB | VK_LEFT | VK_RIGHT => {
                let stops = self.stage.stops();
                let back = VIRTUAL_KEY(k) == VK_LEFT || VIRTUAL_KEY(k) == VK_TAB && shift;
                let i = stops.iter().position(|s| Some(*s) == focus);
                let n = stops.len();
                let to = i.map_or(0, |i| if back { i + n - 1 } else { i + 1 });
                if self.story.typing && VIRTUAL_KEY(k) == VK_TAB && to >= n && !back {
                    self.stage.touch.focus = None;
                    unsafe {
                        let _ = SetForegroundWindow(self.host);
                        let _ = SetFocus(self.edit);
                    }
                } else if n > 0 {
                    self.stage.touch.focus = Some(stops[to % n]);
                }
                self.refresh();
            }
            VK_RETURN | VK_SPACE => {
                if unsafe { GetKeyState(k as i32) } < 0 {
                    let i = focus.and_then(|f| self.stage.item(f)).filter(|i| !i.off);
                    if let Some(a) = i.and_then(|i| i.act.clone()) {
                        return self.act(a);
                    }
                }
            }
            VK_DOWN | VK_UP if self.rows() > 0 && !self.story.typing => {
                let rows: Vec<_> = self.stage.stops().into_iter().filter(|s| s.0 == "row").collect();
                let i = rows.iter().position(|s| Some(*s) == focus);
                let n = rows.len();
                self.stage.touch.focus = Some(rows[match i {
                    None => 0,
                    Some(i) if VIRTUAL_KEY(k) == VK_UP => (i + n - 1) % n,
                    Some(i) => (i + 1) % n,
                }]);
                self.refresh();
            }
            VK_DOWN => self.wheel(-1.0),
            VK_UP => self.wheel(1.0),
            _ => {
                // The rows of a list to choose from are numbered.
                let n = [0x31, 0x61].into_iter().filter_map(|one| k.checked_sub(one)).find(|n| *n < 9);
                if let (Some(n), View::Reply(_)) = (n, self.story.view()) {
                    if let Some(a) = self.stage.item(("row", n as u32)).and_then(|i| i.act.clone()) {
                        return self.act(a);
                    }
                }
            }
        }
        None
    }

    fn wheel(&mut self, n: f32) {
        self.handle(In::Wheel(n));
    }

    fn active(&mut self, h: isize, on: bool, other: isize) {
        let mine = |h: isize| h == self.island.hwnd.0 as isize || h == self.host.0 as isize;
        if !mine(h) || on || mine(other) {
            return;
        }
        // The person went somewhere else: do not pull them back, and tidy up an empty box.
        self.before = HWND::default();
        self.stage.touch.focus = None;
        if self.story.typing && edit::text(self.edit).trim().is_empty() {
            let now = self.now();
            self.story.act(Act::Close, now);
        }
        self.refresh();
    }

    // ---- the keyboard: only when the person asks for it, and given back afterwards

    fn take_keyboard(&mut self, h: HWND) {
        if HANDS_OFF.load(Relaxed) {
            return;
        }
        unsafe {
            let front = GetForegroundWindow();
            if !front.is_invalid() && !ours(front) {
                self.before = front;
            }
            if !SetForegroundWindow(h).as_bool() || GetForegroundWindow() != h {
                // Windows refuses when another program got input in between; sharing its queue for a moment helps.
                let (me, them) = (GetCurrentThreadId(), GetWindowThreadProcessId(front, None));
                if them != 0 && them != me && AttachThreadInput(me, them, true).as_bool() {
                    let _ = SetForegroundWindow(h);
                    let _ = AttachThreadInput(me, them, false);
                }
            }
        }
    }

    fn give_back(&mut self) {
        let to = std::mem::take(&mut self.before);
        unsafe {
            if !to.is_invalid() && ours(GetForegroundWindow()) && IsWindow(to).as_bool() {
                let _ = SetForegroundWindow(to);
            }
        }
        self.stage.touch.focus = None;
    }

    // ---- what is on screen

    fn timer(&self, id: usize, ms: u32) {
        unsafe { SetTimer(self.island.hwnd, id, ms, None) };
    }

    fn stop_timer(&self, id: usize) {
        unsafe {
            let _ = KillTimer(self.island.hwnd, id);
        }
    }

    pub fn wake_frames(&mut self) {
        self.moving = true;
    }

    /// Works out the island again after anything has changed.
    pub fn refresh(&mut self) {
        let view = self.story.view();
        let now = self.now();
        if self.announced != Some(view) {
            self.scroll = 0.0;
            self.stop_timer(T_HIDE);
            match view {
                View::Done(id) => {
                    let guide = self.story.job(id).is_some_and(|j| j.mode == Some(Mode::Guide));
                    self.timer(T_HIDE, if guide { 15000 } else { 6000 });
                }
                View::Reply(id) => {
                    let n = self.story.job(id).map_or(0, |j| j.reply.len() as u32);
                    self.timer(T_HIDE, 8000 + 60 * n);
                }
                // Nothing went wrong that has to be read, or the person wants the screen to be empty again.
                View::Problem(0) => self.timer(T_HIDE, 10_000),
                View::Problem(_) if self.config.look.hide => self.timer(T_HIDE, 30_000),
                _ => {}
            }
            if self.stage.touch.focus.is_some() && view != View::Typing {
                self.stage.touch.focus = None;
            }
            self.announced = Some(view);
        }
        if let View::Reply(id) = view {
            let j = self.story.job(id).unwrap();
            if j.replying {
                self.scroll = f32::MAX; // keeps the newest words in view
                self.timer(T_HIDE, 8000 + 60 * j.reply.len() as u32);
            }
        }
        if matches!(view, View::Asking(_)) && !self.story.armed(now) {
            self.timer(T_ARM, GUARD_MS as u32 + 10);
        }
        let near = self.near || unsafe { GetForegroundWindow() } == self.island.hwnd;
        // A full-screen film or game is left alone unless there is something to say.
        let hide = self.full_screen || self.config.look.hide && self.story.behind_count() == 0;
        let env = Env { near, hide, room: (self.monitor.free.w, self.monitor.free.h), scale: self.monitor.scale, text: self.prefs.zoom, place: self.place(), scroll: self.scroll, now };
        let s = scene::layout(&self.story, &env, &self.text);
        self.scroll = self.scroll.min(s.scroll_max);
        if self.stage.touch.focus.is_none() && unsafe { GetForegroundWindow() } == self.island.hwnd {
            self.stage.touch.focus = s.first;
        }
        let (motion, kind) = (self.motion(), Kind::of(&self.config.look.mark));
        (self.stage.mark.kind, self.companion.kind) = (kind, kind);
        self.stage.show(s, env.place, env.scale, motion);
        self.guide_companion(view);
        self.place_box(false);
        self.tray.show(self.story.mode, view, self.story.behind_count(), kind);
        self.describe();
        self.wake_frames();
    }

    fn describe(&self) {
        let nodes = access::describe(&self.stage.scene.items, self.anchor.0, self.anchor.1, self.stage.touch.focus);
        access::update(self.island.hwnd, nodes);
    }

    fn guide_companion(&mut self, view: View) {
        self.place_companion(view);
        // Beside the person's pointer means beside it, also when that moves.
        if self.companion.ring.is_none() && self.companion.alpha.to > 0.0 {
            self.timer(T_BESIDE, 60);
        } else {
            self.stop_timer(T_BESIDE);
        }
    }

    fn stay_beside(&mut self) {
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_err() || (p.x, p.y) == self.beside || self.companion.ring.is_some() || self.companion.gone() {
            return;
        }
        let Some(m) = monitor_at(p.x as f32, p.y as f32) else { return };
        self.beside = (p.x, p.y);
        self.companion.wait_at(p.x as f32, p.y as f32, m.whole, self.home());
        self.wake_frames();
    }

    fn place_companion(&mut self, view: View) {
        if !self.config.look.companion {
            self.companion.leave();
            return;
        }
        let ring = self.companion.ring.is_some() && !self.companion.gone() && self.used != Used::Gone;
        let guiding = matches!(view, View::Done(id) if self.story.job(id).is_some_and(|j| j.mode == Some(Mode::Guide)));
        let words = match view {
            View::Listening if self.story.ear == Ear::On => "Listening",
            View::Working(_) if ring => "",
            View::Listening | View::Thinking | View::Working(_) => "Thinking",
            View::Asking(_) if ring => "",
            View::Done(_) if ring && guiding => "",
            _ => {
                self.companion.leave();
                return;
            }
        };
        let changed = self.companion.waits != words || self.companion.gone();
        self.companion.waits = words;
        if changed && !words.is_empty() {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
            }
            let Some(m) = monitor_at(p.x as f32, p.y as f32) else { return };
            self.companion.scale = m.scale;
            self.companion.say(words, &self.text, self.prefs.zoom);
            if self.companion.gone() || self.companion.ring.is_some() {
                self.beside = (p.x, p.y);
                self.companion.wait_at(p.x as f32, p.y as f32, m.whole, self.home());
            }
        }
    }

    /// Puts the real text box where the scene has its field, once the island has stopped growing.
    fn place_box(&mut self, settled: bool) {
        edit::set_motion(self.motion());
        let field = self.stage.scene.items.iter().find_map(|i| if let What::Field { font, boxed, .. } = i.what { Some((i.at, font, boxed)) } else { None });
        let Some((f, font, boxed)) = field else {
            if self.edit_at.take().is_some() {
                unsafe {
                    let _ = ShowWindow(self.host, SW_HIDE);
                }
            }
            return;
        };
        let k = self.monitor.scale;
        if font != self.edit_font {
            edit::set_font(self.edit, font);
            self.edit_font = font;
        }
        let line = self.text.line(font);
        let pad = if boxed { (FIELD_PAD * k).round() } else { 0.0 };
        let at = R::new(self.anchor.0 + f.x + pad, self.anchor.1 + f.y + ((f.h - line) / 2.0).round(), f.w - 2.0 * pad, line);
        let fresh = self.edit_at != Some(at);
        // A new width alone, as when the mode has a longer name, is no reason to go away and come back.
        let stays = self.edit_at.is_some_and(|was| (was.x, was.y, was.h) == (at.x, at.y, at.h));
        if settled {
            self.boxed.jump(1.0);
        } else if fresh && !stays {
            self.boxed.jump(0.0);
        }
        if !fresh && !settled {
            return;
        }
        unsafe {
            if fresh {
                let _ = SetLayeredWindowAttributes(self.host, COLORREF(0), box_alpha(self.boxed.at), LWA_ALPHA);
                let _ = SetWindowPos(self.host, HWND_TOPMOST, at.x as i32, at.y as i32, at.w as i32, at.h as i32, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                let _ = MoveWindow(self.edit, 0, 0, at.w as i32, at.h as i32, true);
                self.edit_at = Some(at);
            } else {
                let _ = SetLayeredWindowAttributes(self.host, COLORREF(0), 255, LWA_ALPHA);
            }
        }
    }

    fn frame(&mut self) {
        let t = Instant::now();
        let dt = self.last.map_or(1.0 / 120.0, |l| (t - l).as_secs_f32()).clamp(0.001, 0.034);
        self.last = Some(t);
        let motion = self.motion();
        let mut more = self.stage.tick(dt);
        let theme = self.prefs.theme;
        if self.stage.gone() {
            self.island.hide();
        } else {
            let b = self.stage.bounds();
            let at = R::new(self.anchor.0 + b.x, self.anchor.1 + b.y, b.w, b.h);
            let (stage, text) = (&self.stage, &self.text);
            self.island.show(at, !more, |c| {
                (c.ox, c.oy) = (-b.x, -b.y);
                stage.draw(c, &theme, text);
            });
        }
        // The text box can be used as soon as the island has arrived, whatever else still moves.
        if self.edit_at.is_some() && self.boxed.at < 1.0 && motion && self.stage.arrived() {
            self.boxed.to = 1.0;
            self.boxed.step(dt, 34.0);
            unsafe {
                let _ = SetLayeredWindowAttributes(self.host, COLORREF(0), box_alpha(self.boxed.at), LWA_ALPHA);
            }
            more |= !self.boxed.still();
        }
        self.shade_frame(!more);
        more |= self.companion_frame(dt, motion);
        FRAMES.fetch_add(1, Relaxed);
        FRAME_US.fetch_add(t.elapsed().as_micros() as u64, Relaxed);
        self.moving = more;
        if !more {
            self.last = None;
            self.place_box(true);
            self.text.forget_lines();
        }
        self.round.clear();
        self.keep_turning();
    }

    fn turns(&self) -> bool {
        self.stage.turns(!self.dark && !self.locked)
    }

    /// Starts or stops the timer of the mark. Without it nothing is drawn at rest.
    fn keep_turning(&mut self) {
        let on = self.turns();
        if on != self.turning {
            self.turning = on;
            if on {
                self.timer(T_REST, REST_MS);
            } else {
                self.stop_timer(T_REST);
                if self.stage.mark.rests() && !self.stage.gone() {
                    self.stage.mark.finish();
                    self.wake_frames(); // once more, as it stands
                }
            }
        }
    }

    /// The next frame of the mark at rest.
    fn turn(&mut self) {
        if !self.turns() {
            return self.keep_turning();
        }
        self.stage.mark.turn(!self.moving);
        if self.moving {
            return; // drawn along with everything else
        }
        let t = Instant::now();
        let (Some(at), b) = (self.stage.mark_at(), self.stage.bounds()) else { return };
        let n = self.stage.mark.frame();
        self.round.resize(crate::mark::ROUND, Vec::new());
        if self.round[n].is_empty() {
            let mut px = vec![0u8; (at.w * at.h * 4.0) as usize];
            if let Some(mut c) = Canvas::new(&mut px, at.w as u32, at.h as u32, -at.x, -at.y) {
                self.stage.draw(&mut c, &self.prefs.theme, &self.text);
            }
            self.round[n] = px;
        }
        self.island.patch((at.x - b.x) as i32, (at.y - b.y) as i32, at.w as i32, &self.round[n]);
        FRAMES.fetch_add(1, Relaxed);
        FRAME_US.fetch_add(t.elapsed().as_micros() as u64, Relaxed);
    }

    /// Draws the shadows again when what throws them has moved.
    fn shade_frame(&mut self, exact: bool) {
        let theme = self.prefs.theme;
        let throws = if theme.high_contrast { Vec::new() } else { self.stage.throws() };
        if throws.is_empty() {
            self.shade.hide();
        } else if throws != self.shade_drawn || !self.shade.shown {
            // Not onto the next screen, nor above the top edge.
            let (b, m) = (self.stage.shade_bounds(), self.monitor.whole);
            let (x, y) = ((self.anchor.0 + b.x).max(m.x), (self.anchor.1 + b.y).max(m.y));
            let at = R::new(x, y, (self.anchor.0 + b.right()).min(m.right()) - x, (self.anchor.1 + b.bottom()).min(m.bottom()) - y);
            let (stage, anchor) = (&self.stage, self.anchor);
            self.shade.show(at, exact, |c| {
                (c.ox, c.oy) = (anchor.0 - at.x, anchor.1 - at.y);
                stage.shade(c, &theme);
            });
        }
        self.shade_drawn = throws;
    }

    fn companion_frame(&mut self, dt: f32, motion: bool) -> bool {
        if self.companion.gone() && !self.companion_win.shown {
            return false;
        }
        let mut more = self.companion.tick(dt);
        if !motion {
            self.companion.finish();
            more = false;
        }
        let theme = self.prefs.theme;
        if self.companion.gone() {
            self.companion_win.hide();
            self.ring.clear();
            self.companion.ring = None;
            self.ring_drawn = (None, 0.0);
            return false;
        }
        let (c, text) = (&self.companion, &self.text);
        let b = c.bounds();
        self.companion_win.show(R::new(c.x.at.round() + b.x, c.y.at.round() + b.y, b.w, b.h), !more, |k| {
            (k.ox, k.oy) = (-b.x, -b.y);
            c.draw(k, &theme, text);
        });
        let ring = (c.ring, c.ring_alpha.at + c.pressed());
        if ring != self.ring_drawn {
            self.ring_drawn = ring;
            match c.strips().filter(|_| ring.1 > 0.0) {
                None => self.ring.iter_mut().for_each(|s| s.hide()),
                Some(strips) => {
                    while self.ring.len() < 4 {
                        match Surface::new(w!("DeepDivePassive"), w!("DeepDive ring"), false, None) {
                            Ok(s) => self.ring.push(s),
                            Err(_) => return more,
                        }
                    }
                    let none = R::default();
                    for (s, r) in self.ring.iter_mut().zip(strips.into_iter().chain(std::iter::repeat(none))) {
                        if r.w < 1.0 || r.h < 1.0 {
                            s.hide();
                            continue;
                        }
                        s.show(r, !more, |k| {
                            (k.ox, k.oy) = (-r.x, -r.y);
                            c.draw_ring(k, &theme);
                        });
                    }
                }
            }
        }
        more
    }

    // ---- settings

    fn open_settings(&mut self) {
        match &self.settings {
            Some(s) => s.front(),
            None => self.settings = Settings::open(self).ok(),
        }
    }

    /// Changes one thing in the settings file and starts using it. Anything else in the file, including what was changed by
    /// hand, stays as it is.
    pub fn change(&mut self, f: impl FnOnce(&mut Config)) -> Result<(), String> {
        let mut c = Config::load().map_err(|e| format!("The settings file has a mistake in it, so nothing was changed. {e}"))?;
        f(&mut c);
        c.save().map_err(|e| format!("The settings could not be saved. {e}"))?;
        let old = std::mem::replace(&mut self.config, c);
        self.story.send = self.config.voice.send;
        if old.look.place != self.config.look.place || old.look.follow_screen != self.config.look.follow_screen {
            let near = self.story.target.map(|h| HWND(h as _));
            let m = monitor_of(near.filter(|_| self.config.look.follow_screen)).unwrap_or(self.monitor);
            self.settle_on(m);
            self.stage = Stage::new();
        }
        (self.send)(Command::Reload);
        self.refresh();
        Ok(())
    }

    /// Tries a new shortcut and keeps the old one if Windows refuses it.
    pub fn use_shortcut(&mut self, s: &str) -> Result<(), String> {
        let key = parse_shortcut(s).ok_or("Use Ctrl, Alt or the Windows key together with another key")?;
        unsafe {
            let _ = UnregisterHotKey(self.island.hwnd, 1);
        }
        if !register(self.island.hwnd, key) {
            self.story.shortcut_taken = !register(self.island.hwnd, self.key);
            return Err(format!("{} is used by another program", shortcut_words(s)));
        }
        self.key = key;
        self.story.shortcut_taken = false;
        self.story.shortcut = shortcut_words(s);
        self.change(|c| c.shortcut = s.to_string())
    }

    pub fn send(&self, c: Command) {
        (self.send)(c);
    }

    pub fn window(&self) -> HWND {
        self.island.hwnd
    }
}

fn register(h: HWND, (mods, key): (u32, u16)) -> bool {
    key != 0 && unsafe { RegisterHotKey(h, 1, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, key as u32) }.is_ok()
}

/// The desktop, the taskbar and the task switcher are not places to work in.
fn shell_window(h: HWND) -> bool {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    let name = String::from_utf16_lossy(&b[..n]);
    matches!(name.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "XamlExplorerHostIslandWindow" | "TopLevelWindowForOverflowXamlIsland")
}
